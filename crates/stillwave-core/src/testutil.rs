//! Helpers shared by unit and integration tests. Compiled always; tiny.
use crate::denoiser::{check_frame, DenoiseError, Denoiser};
use std::collections::VecDeque;
use std::path::PathBuf;

pub fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

pub fn read_speech_fixture() -> Vec<f32> {
    crate::wav::read_mono_48k(&fixture_path("speech_48k.wav")).expect("fixture speech_48k.wav")
}

pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

/// Lag (in samples, 0..=max_lag) at which `delayed` best matches `reference`.
pub fn estimate_delay(reference: &[f32], delayed: &[f32], max_lag: usize) -> usize {
    let n = reference.len().min(delayed.len().saturating_sub(max_lag)).min(48_000);
    let mut best = (0usize, f32::MIN);
    for lag in 0..=max_lag {
        let mut acc = 0.0f32;
        for i in 0..n {
            acc += reference[i] * delayed[i + lag];
        }
        if acc > best.1 {
            best = (lag, acc);
        }
    }
    best.0
}

/// Test denoiser that only delays its input (so `wet == delayed dry`).
pub struct DelayDenoiser {
    line: VecDeque<f32>,
    lat: usize,
}
impl DelayDenoiser {
    pub fn new(lat: usize) -> Self {
        Self { line: std::iter::repeat(0.0).take(lat).collect(), lat }
    }
}
impl Denoiser for DelayDenoiser {
    fn process(&mut self, input: &[f32], output: &mut [f32]) -> Result<(), DenoiseError> {
        check_frame(input, output)?;
        for (i, &x) in input.iter().enumerate() {
            self.line.push_back(x);
            output[i] = self.line.pop_front().unwrap();
        }
        Ok(())
    }
    fn latency_samples(&self) -> usize {
        self.lat
    }
}
