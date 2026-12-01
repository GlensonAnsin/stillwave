use thiserror::Error;

pub mod deepfilter;
pub mod passthrough;

#[derive(Debug, Error)]
pub enum DenoiseError {
    #[error("expected {expected} samples, got {got}")]
    BadFrame { expected: usize, got: usize },
    #[error("model error: {0}")]
    Model(String),
}

/// One 10 ms mono 48 kHz frame in, one out. Knows nothing about devices.
pub trait Denoiser: Send {
    fn process(&mut self, input: &[f32], output: &mut [f32]) -> Result<(), DenoiseError>;
    /// Algorithmic delay: output sample n corresponds to input sample n - latency_samples().
    fn latency_samples(&self) -> usize;
    /// Post-filter strength (0.0 = off). Default: ignored.
    fn set_post_filter(&mut self, _beta: f32) {}
}

pub fn check_frame(input: &[f32], output: &[f32]) -> Result<(), DenoiseError> {
    use crate::frame::FRAME;
    if input.len() != FRAME {
        return Err(DenoiseError::BadFrame { expected: FRAME, got: input.len() });
    }
    if output.len() != FRAME {
        return Err(DenoiseError::BadFrame { expected: FRAME, got: output.len() });
    }
    Ok(())
}
