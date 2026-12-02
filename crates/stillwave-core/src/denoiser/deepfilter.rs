use super::{check_frame, DenoiseError, Denoiser};
use crate::frame::FRAME;
use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::{ArrayView2, ArrayViewMut2};

/// Algorithmic delay of DeepFilterNet 3 (fft window + lookahead), in samples.
/// 30 ms (480 FFT overlap + 2 frames lookahead; measured). Verified by the `measured_latency_matches_constant` test; if that test
/// fails, set this to the printed measured value.
#[cfg(not(feature = "model-ll"))]
pub const LATENCY_SAMPLES: usize = 1440;
/// Low-latency variant (feature `model-ll`): 10 ms, measured.
#[cfg(feature = "model-ll")]
pub const LATENCY_SAMPLES: usize = 480;

/// Runtime knobs of the model. `Default` is `TUNED`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeepFilterParams {
    /// Maximum noise reduction in dB; 100 or more = unlimited.
    pub atten_lim_db: f32,
    /// Local SNR below this is treated as "no speech": the frame is muted.
    pub min_db_thresh: f32,
    /// Local SNR above this is treated as clean speech: no processing.
    pub max_db_erb_thresh: f32,
    /// Local SNR above this skips the second (deep filtering) stage.
    pub max_db_df_thresh: f32,
}

/// Chosen by the parameter sweep in `docs/phase4-tuning.md` (130 mixes, 13 noise classes):
/// DNSMOS 2.61 -> 2.95, PESQ 1.74 -> 2.46, STOI 0.886 -> 0.908 versus `UPSTREAM`.
pub const TUNED: DeepFilterParams =
    DeepFilterParams { atten_lim_db: 40.0, min_db_thresh: -20.0, max_db_erb_thresh: 30.0, max_db_df_thresh: 30.0 };

/// DeepFilterNet's own defaults, kept for comparison.
pub const UPSTREAM: DeepFilterParams =
    DeepFilterParams { atten_lim_db: 100.0, min_db_thresh: -10.0, max_db_erb_thresh: 30.0, max_db_df_thresh: 20.0 };

impl Default for DeepFilterParams {
    fn default() -> Self {
        TUNED
    }
}

pub struct DeepFilter {
    model: DfTract,
}

// SAFETY: `DfTract` is !Send only because tract stores `Rc`s (tensors, op state) inside the
// model. Every one of those `Rc` clones lives inside this single `DfTract` value; none is ever
// handed out (we only expose `process`/`set_pf_beta`). Moving the whole value to another thread
// therefore moves all owners together, so non-atomic refcounts are never touched concurrently.
// `DeepFilter` is not `Sync` and is never shared between threads.
unsafe impl Send for DeepFilter {}

impl DeepFilter {
    pub fn new() -> Result<Self, DenoiseError> {
        Self::with_params(DeepFilterParams::default())
    }

    pub fn with_params(p: DeepFilterParams) -> Result<Self, DenoiseError> {
        let rp = RuntimeParams::default_with_ch(1)
            .with_atten_lim(p.atten_lim_db)
            .with_thresholds(p.min_db_thresh, p.max_db_erb_thresh, p.max_db_df_thresh);
        let model = DfTract::new(DfParams::default(), &rp)
            .map_err(|e| DenoiseError::Model(format!("{e:#}")))?;
        if model.hop_size != FRAME {
            return Err(DenoiseError::Model(format!(
                "model hop size {} != frame size {FRAME}",
                model.hop_size
            )));
        }
        Ok(Self { model })
    }
}

impl Denoiser for DeepFilter {
    fn process(&mut self, input: &[f32], output: &mut [f32]) -> Result<(), DenoiseError> {
        check_frame(input, output)?;
        let noisy = ArrayView2::from_shape((1, FRAME), input).map_err(|e| DenoiseError::Model(e.to_string()))?;
        let enh = ArrayViewMut2::from_shape((1, FRAME), output).map_err(|e| DenoiseError::Model(e.to_string()))?;
        self.model.process(noisy, enh).map_err(|e| DenoiseError::Model(format!("{e:#}")))?;
        Ok(())
    }
    fn latency_samples(&self) -> usize {
        LATENCY_SAMPLES
    }
    fn set_post_filter(&mut self, beta: f32) {
        self.model.set_pf_beta(beta);
    }
}
