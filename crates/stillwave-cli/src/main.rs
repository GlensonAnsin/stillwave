use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::time::Instant;
use stillwave_core::denoiser::deepfilter::{DeepFilter, DeepFilterParams, TUNED};
use stillwave_core::denoiser::{passthrough::Passthrough, Denoiser};
use stillwave_core::frame::SAMPLE_RATE;
use stillwave_core::{offline::denoise_buffer, wav};

#[derive(Parser)]
#[command(name = "stillwave", about = "Real-time noise cancelling")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, ValueEnum)]
enum Model {
    Deepfilter,
    Passthrough,
}

/// Model tuning knobs (DeepFilterNet runtime parameters).
#[derive(clap::Args, Clone)]
struct Tuning {
    /// Maximum noise reduction in dB (100 = unlimited)
    #[arg(long, default_value_t = TUNED.atten_lim_db)]
    atten_lim: f32,
    /// Local SNR (dB) below which a frame is muted
    #[arg(long, default_value_t = TUNED.min_db_thresh, allow_negative_numbers = true)]
    min_db_thresh: f32,
    /// Local SNR (dB) above which a frame is left untouched
    #[arg(long, default_value_t = TUNED.max_db_erb_thresh)]
    max_db_erb_thresh: f32,
    /// Local SNR (dB) above which the deep-filtering stage is skipped
    #[arg(long, default_value_t = TUNED.max_db_df_thresh)]
    max_db_df_thresh: f32,
}

impl Tuning {
    fn params(&self) -> DeepFilterParams {
        DeepFilterParams {
            atten_lim_db: self.atten_lim,
            min_db_thresh: self.min_db_thresh,
            max_db_erb_thresh: self.max_db_erb_thresh,
            max_db_df_thresh: self.max_db_df_thresh,
        }
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Denoise a WAV file offline.
    Denoise {
        input: PathBuf,
        output: PathBuf,
        /// 0.0 = original, 1.0 = fully denoised
        #[arg(long, default_value_t = 1.0)]
        intensity: f32,
        #[arg(long, default_value_t = 0.0)]
        post_filter: f32,
        #[arg(long, value_enum, default_value = "deepfilter")]
        model: Model,
        #[command(flatten)]
        tuning: Tuning,
    },
    /// List audio devices and check for the virtual cable.
    Devices,
    /// Run the live engine: mic -> denoise -> virtual microphone. Ctrl+C to stop.
    Run {
        #[arg(long)]
        mic: Option<String>,
        /// Use a phone on the same Wi-Fi as the microphone: prints a link and QR code to open on the phone.
        #[arg(long, conflicts_with = "mic")]
        phone: bool,
        #[arg(long, default_value_t = 1.0)]
        intensity: f32,
        #[arg(long, default_value_t = 0.0)]
        post_filter: f32,
        #[arg(long, value_enum, default_value = "deepfilter")]
        model: Model,
        #[command(flatten)]
        tuning: Tuning,
    },
}

fn make_denoiser(m: &Model, post_filter: f32, tuning: &Tuning) -> Result<Box<dyn Denoiser>> {
    let mut d: Box<dyn Denoiser> = match m {
        Model::Deepfilter => Box::new(DeepFilter::with_params(tuning.params()).context("loading DeepFilterNet")?),
        Model::Passthrough => Box::new(Passthrough),
    };
    d.set_post_filter(post_filter);
    Ok(d)
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Denoise { input, output, intensity, post_filter, model, tuning } => {
            let x = wav::read_mono_48k(&input).with_context(|| format!("reading {}", input.display()))?;
            let mut d = make_denoiser(&model, post_filter, &tuning)?;
            let t = Instant::now();
            let y = denoise_buffer(d.as_mut(), &x, intensity)?;
            let took = t.elapsed().as_secs_f32();
            let audio = x.len() as f32 / SAMPLE_RATE as f32;
            eprintln!("processed {audio:.2} s audio in {took:.2} s (RTF {:.3})", took / audio.max(1e-6));
            wav::write_mono_48k(&output, &y)?;
        }
        Cmd::Devices => {
            let outs = stillwave_core::cpal_io::list_outputs();
            println!("Microphones:");
            for n in stillwave_core::cpal_io::list_inputs() {
                println!("  {n}");
            }
            println!("Outputs:");
            for n in &outs {
                println!("  {n}");
            }
            let sink = stillwave_core::virtual_mic::sink_match();
            let found = cfg!(target_os = "linux") || outs.iter().any(|n| n.to_lowercase().contains(&sink.to_lowercase()));
            if found {
                println!("\nVirtual microphone ready. In Zoom/Meet/Discord choose microphone \"{}\".", stillwave_core::virtual_mic::label());
            } else {
                println!("\nVirtual microphone NOT found. {}", stillwave_core::virtual_mic::install_hint());
            }
        }
        Cmd::Run { mic, phone, intensity, post_filter, model, tuning } => {
            use std::sync::atomic::{AtomicBool, Ordering};
            use std::sync::Arc;
            use stillwave_core::cpal_io::CpalFactory;
            use stillwave_core::device::MicSelection;
            use stillwave_core::engine::{Engine, EngineConfig};

            let quit = Arc::new(AtomicBool::new(false));
            {
                let q = quit.clone();
                ctrlc::set_handler(move || q.store(true, Ordering::SeqCst))?;
            }
            let hub = stillwave_core::phone::PhoneHub::new();
            let _phone_server = if phone {
                let srv = stillwave_phone::start(hub.clone(), stillwave_phone::ServerConfig::default())
                    .context("starting the phone server")?;
                eprintln!("
On your phone (same Wi-Fi), open:
  {}
", srv.url);
                if let Ok(code) = qrcode::QrCode::new(srv.url.as_bytes()) {
                    eprintln!("{}
", code.render::<qrcode::render::unicode::Dense1x2>().quiet_zone(true).build());
                }
                eprintln!("Accept the certificate warning, then tap Start microphone.");
                Some(srv)
            } else {
                None
            };
            let mic = if phone { Some(stillwave_core::phone::MIC_PREFIX.to_string()) } else { mic };
            let cfg = EngineConfig {
                mic: mic.map(MicSelection::Named).unwrap_or(MicSelection::Default),
                intensity,
                post_filter,
                ..Default::default()
            };
            let (engine, events) =
                Engine::start(Box::new(stillwave_core::phone::WithPhone { inner: CpalFactory::new(), hub }), make_denoiser(&model, post_filter, &tuning)?, cfg)
                    .context("starting engine (is the virtual microphone installed? run `stillwave devices`)")?;
            while !quit.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_secs(1));
                for e in events.try_iter() {
                    eprintln!("event: {e:?}");
                }
                let s = engine.stats();
                eprintln!(
                    "in {:.2} out {:.2} | latency {:.0} ms | cpu {:.0}% | underruns {} | {}",
                    s.input_level,
                    s.output_level,
                    s.latency_ms,
                    s.cpu_percent,
                    s.underruns,
                    if s.passthrough { "PASSTHROUGH" } else { "denoising" }
                );
            }
            engine.stop();
        }
    }
    Ok(())
}
