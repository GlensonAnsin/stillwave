use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::time::Instant;
use stillwave_core::denoiser::{deepfilter::DeepFilter, passthrough::Passthrough, Denoiser};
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
    },
    /// List audio devices and check for the virtual cable.
    Devices,
    /// Run the live engine: mic -> denoise -> VB-Cable. Ctrl+C to stop.
    Run {
        #[arg(long)]
        mic: Option<String>,
        #[arg(long, default_value_t = 1.0)]
        intensity: f32,
        #[arg(long, default_value_t = 0.0)]
        post_filter: f32,
        #[arg(long, value_enum, default_value = "deepfilter")]
        model: Model,
    },
}

fn make_denoiser(m: &Model, post_filter: f32) -> Result<Box<dyn Denoiser>> {
    let mut d: Box<dyn Denoiser> = match m {
        Model::Deepfilter => Box::new(DeepFilter::new().context("loading DeepFilterNet")?),
        Model::Passthrough => Box::new(Passthrough),
    };
    d.set_post_filter(post_filter);
    Ok(d)
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Denoise { input, output, intensity, post_filter, model } => {
            let x = wav::read_mono_48k(&input).with_context(|| format!("reading {}", input.display()))?;
            let mut d = make_denoiser(&model, post_filter)?;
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
            if outs.iter().any(|n| n.to_lowercase().contains("cable input")) {
                println!("\nVB-Cable found. In Zoom/Meet/Discord choose microphone \"CABLE Output\".");
            } else {
                println!("\nVB-Cable NOT found. Install it from https://vb-audio.com/Cable/ and reboot.");
            }
        }
        Cmd::Run { mic, intensity, post_filter, model } => {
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
            let cfg = EngineConfig {
                mic: mic.map(MicSelection::Named).unwrap_or(MicSelection::Default),
                intensity,
                post_filter,
                ..Default::default()
            };
            let (engine, events) =
                Engine::start(Box::new(CpalFactory::new()), make_denoiser(&model, post_filter)?, cfg)
                    .context("starting engine (is VB-Cable installed? run `stillwave devices`)")?;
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
