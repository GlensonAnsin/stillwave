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
    }
    Ok(())
}
