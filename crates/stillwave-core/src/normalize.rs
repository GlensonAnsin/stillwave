use crate::frame::SAMPLE_RATE;
use rubato::{FftFixedIn, Resampler};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum NormalizeError {
    #[error("unsupported format: {0}")]
    Unsupported(String),
    #[error("resampler: {0}")]
    Resample(String),
}

const CHUNK_IN: usize = 480;

/// Streaming converter: interleaved f32 at any rate/channel count -> mono 48 kHz f32.
pub struct Normalizer {
    channels: usize,
    rs: Option<FftFixedIn<f32>>,
    pending: Vec<f32>, // mono at the input rate, waiting for a full resampler chunk
}

impl Normalizer {
    pub fn new(in_rate: u32, channels: u16) -> Result<Self, NormalizeError> {
        if channels == 0 {
            return Err(NormalizeError::Unsupported("0 channels".into()));
        }
        if in_rate == 0 {
            return Err(NormalizeError::Unsupported("0 Hz".into()));
        }
        let rs = if in_rate == SAMPLE_RATE {
            None
        } else {
            Some(
                FftFixedIn::<f32>::new(in_rate as usize, SAMPLE_RATE as usize, CHUNK_IN, 2, 1)
                    .map_err(|e| NormalizeError::Resample(e.to_string()))?,
            )
        };
        Ok(Self { channels: channels as usize, rs, pending: Vec::with_capacity(CHUNK_IN * 4) })
    }

    pub fn push(&mut self, interleaved: &[f32], out: &mut Vec<f32>) {
        let ch = self.channels;
        let mono = interleaved.chunks_exact(ch).map(|f| f.iter().sum::<f32>() / ch as f32);
        match self.rs.as_mut() {
            None => out.extend(mono),
            Some(rs) => {
                self.pending.extend(mono);
                loop {
                    let need = rs.input_frames_next();
                    if self.pending.len() < need {
                        break;
                    }
                    let chunk: Vec<f32> = self.pending.drain(..need).collect();
                    if let Ok(res) = rs.process(&[chunk], None) {
                        out.extend_from_slice(&res[0]);
                    }
                }
            }
        }
    }

    /// Resampler group delay in output (48 kHz) frames; 0 when no resampling.
    fn delay_frames(&self) -> usize {
        self.rs.as_ref().map_or(0, |r| r.output_delay())
    }
}

/// Offline helper: resample a whole mono buffer, compensating the filter delay.
pub fn resample_to_48k(mono: &[f32], rate: u32) -> Result<Vec<f32>, NormalizeError> {
    if rate == SAMPLE_RATE {
        return Ok(mono.to_vec());
    }
    let mut n = Normalizer::new(rate, 1)?;
    let delay = n.delay_frames();
    let expected = (mono.len() as u64 * SAMPLE_RATE as u64 / rate as u64) as usize;
    let mut out = Vec::new();
    n.push(mono, &mut out);
    // flush: zeros long enough to push out the tail plus the filter delay
    let flush = vec![0.0f32; (delay * rate as usize / SAMPLE_RATE as usize) + 2 * CHUNK_IN + 64];
    n.push(&flush, &mut out);
    let out: Vec<f32> = out.into_iter().skip(delay).take(expected).collect();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * 0.5)
            .collect()
    }

    /// Dominant frequency via zero crossings.
    fn freq(x: &[f32], rate: u32) -> f32 {
        let crossings = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        crossings as f32 * rate as f32 / x.len() as f32
    }

    #[test]
    fn same_rate_mono_is_identity() {
        let x = sine(48_000, 440.0, 0.5);
        let mut n = Normalizer::new(48_000, 1).unwrap();
        let mut out = Vec::new();
        n.push(&x, &mut out);
        assert_eq!(out, x);
    }

    #[test]
    fn stereo_is_averaged_to_mono() {
        let mut n = Normalizer::new(48_000, 2).unwrap();
        let mut out = Vec::new();
        n.push(&[1.0, 0.0, 0.5, 0.5, -1.0, 1.0], &mut out);
        assert_eq!(out, vec![0.5, 0.5, 0.0]);
    }

    #[test]
    fn resample_16k_to_48k_keeps_length_and_pitch() {
        let x = sine(16_000, 440.0, 1.0);
        let y = resample_to_48k(&x, 16_000).unwrap();
        assert_eq!(y.len(), 48_000);
        let f = freq(&y[2_000..46_000], 48_000);
        assert!((f - 440.0).abs() < 5.0, "got {f} Hz");
    }

    #[test]
    fn resample_44k1_to_48k_keeps_length() {
        let x = sine(44_100, 1000.0, 1.0);
        let y = resample_to_48k(&x, 44_100).unwrap();
        assert!((y.len() as i64 - 48_000).abs() <= 1);
    }

    #[test]
    fn streaming_chunks_match_total_duration() {
        let x = sine(44_100, 500.0, 1.0);
        let mut n = Normalizer::new(44_100, 1).unwrap();
        let mut out = Vec::new();
        for c in x.chunks(441) {
            n.push(c, &mut out);
        }
        // Streaming output lags by at most one resampler chunk + filter delay.
        assert!(out.len() > 47_000 && out.len() <= 48_000, "len {}", out.len());
    }
}
