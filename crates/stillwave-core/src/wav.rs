use crate::frame::SAMPLE_RATE;
use crate::normalize::{NormalizeError, Normalizer};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WavError {
    #[error("wav: {0}")]
    Hound(#[from] hound::Error),
    #[error(transparent)]
    Normalize(#[from] NormalizeError),
}

/// Reads any WAV (8/16/24/32-bit int or 32-bit float, any rate/channels) as mono 48 kHz f32.
pub fn read_mono_48k(path: &Path) -> Result<Vec<f32>, WavError> {
    let mut r = hound::WavReader::open(path)?;
    let spec = r.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.map(|v| v as f32 / max)).collect::<Result<_, _>>()?
        }
    };
    let mut n = Normalizer::new(spec.sample_rate, spec.channels)?;
    let mut out = Vec::with_capacity(samples.len());
    n.push(&samples, &mut out);
    if spec.sample_rate != SAMPLE_RATE {
        // Flush resampler tail so the length is within a chunk of the true duration.
        n.push(&vec![0.0; 2048 * spec.channels as usize], &mut out);
        let want = samples.len() / spec.channels as usize * SAMPLE_RATE as usize / spec.sample_rate as usize;
        out.truncate(want);
    }
    Ok(out)
}

pub fn write_mono_48k(path: &Path, samples: &[f32]) -> Result<(), WavError> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec)?;
    for &s in samples {
        w.write_sample(s)?;
    }
    w.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn write_then_read_roundtrip() {
        let dir = std::env::temp_dir().join("stillwave_wav_rt.wav");
        let x: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.01).sin() * 0.3).collect();
        write_mono_48k(&dir, &x).unwrap();
        let y = read_mono_48k(&dir).unwrap();
        assert_eq!(x, y);
    }
}
