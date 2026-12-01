# Stillwave Core (Phases 1–2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the Rust denoising core, an offline evaluation harness, and a live engine that turns a real microphone into a cleaned VB-Cable virtual microphone, driven from a command-line tool.

**Architecture:** A Cargo workspace with a `stillwave-core` library (denoiser, mixer, normalizer, drift correction, engine, WASAPI I/O via cpal) and a `stillwave-cli` binary. Capture, denoiser and sink are decoupled by `Denoiser`, `CaptureSource` and `Sink` traits so everything except the thin cpal layer is tested with fakes and WAV files. A Python harness in `eval/` scores any denoiser (including Krisp recordings) on a fixed noisy test set.

**Tech Stack:** Rust (stable, MSVC toolchain), `deep_filter` (DeepFilterNet 3 runtime, tract), `cpal` (WASAPI), `ringbuf`, `rubato`, `hound`, `clap`, `thiserror`; Python 3.10+ with `numpy`, `scipy`, `soundfile`, `pesq`, `pystoi`, `speechmos`, `pytest`.

**Spec:** `docs/superpowers/specs/2026-12-01-noise-cancelling-app-design.md`

**Scope:** This plan covers spec build phases 1 and 2. Phase 3 (Tauri tray app, settings, installer) gets its own plan once the engine API here is proven. Phase 4 (fine-tuning, latency trimming) is driven by harness results from Task 7. Phase 5 (own driver, macOS) is out of scope.

## Global Constraints

- Platform: Windows 11 only; audio path is microphone (outgoing) only, but `Denoiser`/`Sink`/`CaptureSource` must not hard-code direction.
- Internal format everywhere: 48 kHz, mono, `f32`, processed in 10 ms frames of 480 samples.
- No network calls, no telemetry; audio never leaves the machine. (Eval data download scripts are dev-only.)
- Latency target: under 50 ms end to end.
- Error handling: mic unplugged/default changed → reconnect/follow and emit event; model cannot keep real time → fall back to passthrough; buffer underrun → insert silence and count it.
- Phase 1 sink is VB-Cable (render endpoint "CABLE Input"; call apps pick "CABLE Output" as mic). VB-Cable is donationware, not redistributable.
- Verify DeepFilterNet 3 checkpoint license (MIT/Apache-2.0 expected) before building on it; record the result in `docs/model-license.md`.
- Out of scope: echo cancellation, accent conversion, transcription, accounts, cloud sync, telemetry.

## Deviations from the spec (decided in this plan)

1. **DeepFilterNet runtime:** the spec says "ONNX Runtime". The official `deep_filter` crate runs the DFN3 ONNX graphs through `tract` and already implements the STFT, ERB features and deep-filter state that raw ONNX Runtime would force us to rewrite. We use it behind the `Denoiser` trait, so `ort` can replace it later without touching other modules.
2. **WASAPI access:** via `cpal` (WASAPI backend, shared mode) instead of hand-written WASAPI bindings.
3. **Latency test:** the spec says "a click". A click can be classified as noise by the model, so the model test uses cross-correlation on a real speech clip; the click is used only with passthrough.
4. **Latency budget warning:** DFN3 alone is about 40 ms; capture + render buffers add more. Task 13's latency test will tell us whether `<50 ms` is reachable with the default model. If not, the documented fallbacks are `out_target_frames = 1` and the low-latency model variant — decide then, do not silently relax the assertion.

## File Structure

```
Cargo.toml                                   workspace
.gitignore
rust-toolchain.toml
crates/stillwave-core/
  Cargo.toml
  src/lib.rs                                 module declarations
  src/frame.rs                               SAMPLE_RATE, FRAME constants
  src/denoiser/mod.rs                        Denoiser trait, DenoiseError
  src/denoiser/passthrough.rs                no-op denoiser
  src/denoiser/deepfilter.rs                 DeepFilterNet 3 wrapper
  src/normalize.rs                           any rate/channels -> 48 kHz mono (streaming + offline)
  src/wav.rs                                 read/write mono 48 kHz WAV
  src/mixer.rs                               latency-aligned wet/dry intensity mix
  src/offline.rs                             denoise_buffer (whole-buffer pipeline)
  src/drift.rs                               DriftReader + DriftController
  src/stats.rs                               Stats atomics + StatsSnapshot
  src/guard.rs                               FallbackGuard (real-time watchdog)
  src/device.rs                              CaptureSource/Sink/DeviceFactory traits, errors
  src/engine.rs                              Engine, EngineConfig, EngineEvent
  src/cpal_io.rs                             CpalFactory: real WASAPI capture + VB-Cable sink
  src/testutil.rs                            fakes + helpers used by tests
  tests/fixtures/speech_48k.wav              3 s own-voice clip (mono 48 kHz)
  tests/denoiser_deepfilter.rs               model tests on WAV
  tests/engine_pipeline.rs                   pipeline tests with fakes
  tests/latency.rs                           end-to-end latency test
crates/stillwave-cli/
  Cargo.toml
  src/main.rs                                `denoise`, `devices`, `run`
  tests/cli_denoise.rs
eval/
  requirements.txt
  stillwave_eval/{__init__,mix,metrics}.py
  build_set.py  run_eval.py  check_regression.py
  tests/test_mix.py  tests/test_metrics.py
  baseline.json                              committed after first run
docs/model-license.md  docs/krisp-comparison.md  docs/manual-checklist.md
scripts/ci.ps1
```

---

## PHASE 1 — Offline denoiser and evaluation harness

### Task 1: Workspace scaffold, frame constants, `Denoiser` trait, passthrough

**Files:**
- Create: `Cargo.toml`, `.gitignore`, `rust-toolchain.toml`, `crates/stillwave-core/Cargo.toml`, `crates/stillwave-core/src/{lib.rs,frame.rs}`, `crates/stillwave-core/src/denoiser/{mod.rs,passthrough.rs}`
- Test: unit tests inside `passthrough.rs`

**Interfaces:**
- Produces: `frame::{SAMPLE_RATE: u32 = 48_000, FRAME: usize = 480}`; `trait Denoiser: Send { fn process(&mut self, input: &[f32], output: &mut [f32]) -> Result<(), DenoiseError>; fn latency_samples(&self) -> usize; fn set_post_filter(&mut self, _beta: f32) {} }`; `enum DenoiseError { BadFrame{expected:usize,got:usize}, Model(String) }`; `denoiser::passthrough::Passthrough`.

- [ ] **Step 1: Create workspace files**

`Cargo.toml`:
```toml
[workspace]
resolver = "2"
members = ["crates/stillwave-core", "crates/stillwave-cli"]

[profile.test]
opt-level = 3        # model + cross-correlation tests are far too slow unoptimised

[profile.dev]
opt-level = 1
```
`rust-toolchain.toml`:
```toml
[toolchain]
channel = "stable"
```
`.gitignore`:
```
/target
eval/data/
eval/out/
eval/.venv/
__pycache__/
```
`crates/stillwave-core/Cargo.toml`:
```toml
[package]
name = "stillwave-core"
version = "0.1.0"
edition = "2021"

[dependencies]
thiserror = "1"
```
`crates/stillwave-cli/Cargo.toml` and `src/main.rs` (placeholder so the workspace resolves; replaced in Task 5):
```toml
[package]
name = "stillwave-cli"
version = "0.1.0"
edition = "2021"

[[bin]]
name = "stillwave"
path = "src/main.rs"

[dependencies]
stillwave-core = { path = "../stillwave-core" }
```
```rust
fn main() {}
```

- [ ] **Step 2: Write `frame.rs`, `lib.rs`, `denoiser/mod.rs`**

`src/frame.rs`:
```rust
pub const SAMPLE_RATE: u32 = 48_000;
/// 10 ms at 48 kHz. Every Denoiser processes exactly this many samples per call.
pub const FRAME: usize = 480;
```
`src/lib.rs`:
```rust
pub mod denoiser;
pub mod frame;
```
`src/denoiser/mod.rs`:
```rust
use thiserror::Error;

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

pub(crate) fn check_frame(input: &[f32], output: &[f32]) -> Result<(), DenoiseError> {
    use crate::frame::FRAME;
    if input.len() != FRAME {
        return Err(DenoiseError::BadFrame { expected: FRAME, got: input.len() });
    }
    if output.len() != FRAME {
        return Err(DenoiseError::BadFrame { expected: FRAME, got: output.len() });
    }
    Ok(())
}
```

- [ ] **Step 3: Write failing tests in `passthrough.rs`**

```rust
use super::{check_frame, DenoiseError, Denoiser};

pub struct Passthrough;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::FRAME;

    #[test]
    fn copies_input_to_output() {
        let mut d = Passthrough;
        let input: Vec<f32> = (0..FRAME).map(|i| i as f32 / FRAME as f32).collect();
        let mut out = vec![0.0; FRAME];
        d.process(&input, &mut out).unwrap();
        assert_eq!(input, out);
        assert_eq!(d.latency_samples(), 0);
    }

    #[test]
    fn rejects_wrong_frame_size() {
        let mut d = Passthrough;
        let mut out = vec![0.0; FRAME];
        let err = d.process(&[0.0; 100], &mut out).unwrap_err();
        assert!(matches!(err, DenoiseError::BadFrame { expected: 480, got: 100 }));
    }

    #[test]
    fn silence_in_silence_out() {
        let mut d = Passthrough;
        let mut out = vec![1.0; FRAME];
        d.process(&[0.0; FRAME], &mut out).unwrap();
        assert!(out.iter().all(|&x| x == 0.0));
    }
}
```

- [ ] **Step 4: Run to verify failure**

Run: `cargo test -p stillwave-core`
Expected: compile error — `Passthrough` does not implement `Denoiser` / `process` not found.

- [ ] **Step 5: Implement**

Insert above the `#[cfg(test)]` block in `passthrough.rs`:
```rust
impl Denoiser for Passthrough {
    fn process(&mut self, input: &[f32], output: &mut [f32]) -> Result<(), DenoiseError> {
        check_frame(input, output)?;
        output.copy_from_slice(input);
        Ok(())
    }
    fn latency_samples(&self) -> usize {
        0
    }
}
```

- [ ] **Step 6: Run tests and commit**

Run: `cargo test -p stillwave-core`
Expected: 3 passed.
```bash
git add -A
git commit -m "feat: workspace scaffold, Denoiser trait and passthrough"
```

---

### Task 2: Format normalizer (any rate/channels → 48 kHz mono) and WAV I/O

**Files:**
- Create: `crates/stillwave-core/src/normalize.rs`, `src/wav.rs`
- Modify: `crates/stillwave-core/Cargo.toml`, `src/lib.rs`

**Interfaces:**
- Produces: `normalize::Normalizer::new(in_rate: u32, channels: u16) -> Result<Normalizer, NormalizeError>`; `Normalizer::push(&mut self, interleaved: &[f32], out: &mut Vec<f32>)` (appends 48 kHz mono samples; buffers internally); `normalize::resample_to_48k(mono: &[f32], rate: u32) -> Result<Vec<f32>, NormalizeError>`; `wav::read_mono_48k(path: &Path) -> Result<Vec<f32>, WavError>`; `wav::write_mono_48k(path: &Path, samples: &[f32]) -> Result<(), WavError>`.

- [ ] **Step 1: Add dependencies**

In `crates/stillwave-core/Cargo.toml` `[dependencies]` add:
```toml
rubato = "0.15"
hound = "3.5"
```

- [ ] **Step 2: Write failing tests (`normalize.rs`)**

```rust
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
```

- [ ] **Step 3: Run to verify failure**

Run: `cargo test -p stillwave-core normalize`
Expected: compile error — `Normalizer` / `resample_to_48k` not found.

- [ ] **Step 4: Implement**

Add above the tests in `normalize.rs`:
```rust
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
```
`src/wav.rs`:
```rust
use crate::normalize::{NormalizeError, Normalizer};
use crate::frame::SAMPLE_RATE;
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
```
Add to `lib.rs`: `pub mod normalize; pub mod wav;`.

Add a WAV round-trip test at the bottom of `wav.rs`:
```rust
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
```

- [ ] **Step 5: Run tests and commit**

Run: `cargo test -p stillwave-core`
Expected: all pass. If the `44k1` or `16k` length assertions are off by a few samples, adjust only the `skip/take` logic in `resample_to_48k`, not the test bounds.
```bash
git add -A
git commit -m "feat: format normalizer and WAV I/O"
```

---

### Task 3: Latency-aligned intensity mixer

**Files:**
- Create: `crates/stillwave-core/src/mixer.rs`
- Modify: `src/lib.rs` (`pub mod mixer;`)

**Interfaces:**
- Consumes: `frame::FRAME`.
- Produces: `Mixer::new(latency_samples: usize) -> Mixer`; `Mixer::process(&mut self, dry: &[f32], wet: &[f32], intensity: f32, out: &mut [f32])` — delays `dry` by `latency_samples`, outputs `dry_delayed*(1-t) + wet*t`, `t = intensity.clamp(0,1)`.

- [ ] **Step 1: Write failing tests**

```rust
use std::collections::VecDeque;

pub struct Mixer {
    delay: VecDeque<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intensity_zero_outputs_delayed_dry() {
        let mut m = Mixer::new(3);
        let dry = [1.0, 2.0, 3.0, 4.0, 5.0];
        let wet = [9.0; 5];
        let mut out = [0.0; 5];
        m.process(&dry, &wet, 0.0, &mut out);
        assert_eq!(out, [0.0, 0.0, 0.0, 1.0, 2.0]);
    }

    #[test]
    fn intensity_one_outputs_wet() {
        let mut m = Mixer::new(2);
        let mut out = [0.0; 4];
        m.process(&[1.0; 4], &[7.0, 8.0, 9.0, 10.0], 1.0, &mut out);
        assert_eq!(out, [7.0, 8.0, 9.0, 10.0]);
    }

    #[test]
    fn half_intensity_averages() {
        let mut m = Mixer::new(0);
        let mut out = [0.0; 2];
        m.process(&[2.0, 4.0], &[0.0, 0.0], 0.5, &mut out);
        assert_eq!(out, [1.0, 2.0]);
    }

    #[test]
    fn intensity_is_clamped() {
        let mut m = Mixer::new(0);
        let mut out = [0.0; 1];
        m.process(&[1.0], &[3.0], 5.0, &mut out);
        assert_eq!(out, [3.0]);
        m.process(&[1.0], &[3.0], -2.0, &mut out);
        assert_eq!(out, [1.0]);
    }

    #[test]
    fn delay_persists_across_calls() {
        let mut m = Mixer::new(2);
        let mut out = [0.0; 2];
        m.process(&[1.0, 2.0], &[0.0; 2], 0.0, &mut out);
        assert_eq!(out, [0.0, 0.0]);
        m.process(&[3.0, 4.0], &[0.0; 2], 0.0, &mut out);
        assert_eq!(out, [1.0, 2.0]);
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p stillwave-core mixer`
Expected: compile error — `Mixer::new` / `process` not found.

- [ ] **Step 3: Implement**

```rust
impl Mixer {
    pub fn new(latency_samples: usize) -> Self {
        let mut delay = VecDeque::with_capacity(latency_samples + crate::frame::FRAME + 1);
        delay.extend(std::iter::repeat(0.0).take(latency_samples));
        Self { delay }
    }

    pub fn process(&mut self, dry: &[f32], wet: &[f32], intensity: f32, out: &mut [f32]) {
        let t = intensity.clamp(0.0, 1.0);
        for i in 0..out.len() {
            self.delay.push_back(dry[i]);
            let d = self.delay.pop_front().unwrap_or(0.0);
            out[i] = d * (1.0 - t) + wet[i] * t;
        }
    }
}
```

- [ ] **Step 4: Run tests and commit**

Run: `cargo test -p stillwave-core mixer` → 5 passed.
```bash
git add -A
git commit -m "feat: latency-aligned wet/dry intensity mixer"
```

---

### Task 4: DeepFilterNet 3 wrapper, offline pipeline, model tests

**Files:**
- Create: `src/denoiser/deepfilter.rs`, `src/offline.rs`, `src/testutil.rs`, `tests/denoiser_deepfilter.rs`, `tests/fixtures/speech_48k.wav`, `docs/model-license.md`
- Modify: `Cargo.toml` (core), `src/denoiser/mod.rs`, `src/lib.rs`

**Interfaces:**
- Consumes: `Denoiser`, `Mixer`, `wav::read_mono_48k`, `frame::FRAME`.
- Produces: `denoiser::deepfilter::DeepFilter::new() -> Result<DeepFilter, DenoiseError>` implementing `Denoiser` (`LATENCY_SAMPLES` const, `set_post_filter` forwards to the model); `offline::denoise_buffer(d: &mut dyn Denoiser, input: &[f32], intensity: f32) -> Result<Vec<f32>, DenoiseError>` (returns exactly `input.len()` samples, latency-compensated); `testutil::{read_speech_fixture() -> Vec<f32>, estimate_delay(reference: &[f32], delayed: &[f32], max_lag: usize) -> usize, DelayDenoiser::new(lat: usize), rms(&[f32]) -> f32}`.

- [ ] **Step 1: Spike the dependency (verify the crate API before coding against it)**

The `deep_filter` crate lives in the DeepFilterNet repo (`libDF/`). Add to `crates/stillwave-core/Cargo.toml`:
```toml
ndarray = "0.15"
deep_filter = { git = "https://github.com/Rikorose/DeepFilterNet", tag = "v0.5.6", default-features = false, features = ["tract", "default-model"] }
```
Run: `cargo doc -p deep_filter --no-deps` and open `target/doc`. Confirm: (a) lib name (expected `df`) and the paths `df::tract::{DfParams, DfTract, RuntimeParams}`; (b) `DfTract::process(&mut self, noisy: ArrayView2<f32>, enh: ArrayViewMut2<f32>) -> Result<f32>`; (c) `hop_size` is 480 for the embedded model; (d) the embedded model is DeepFilterNet3 (not `_ll`), and the `default-model` feature name is right. If a name differs, adjust the imports/feature in this task only. If the git tag is not buildable on Windows MSVC, try `--tag` of the latest release or a pinned `rev`; record the final pin in `docs/model-license.md`.

- [ ] **Step 2: License note**

Create `docs/model-license.md` with: the repo URL, the license(s) shown in the repo's `LICENSE-*` files, the date checked, and the sentence "DeepFilterNet 3 weights ship inside the `deep_filter` crate under the same license." Verify that statement from the repo before writing it; if the weights have a different license, write that instead and stop to tell the user.

- [ ] **Step 3: Record the speech fixture**

Record ~3 s of your own voice (Windows Voice Recorder), then convert to mono 48 kHz float WAV:
```bash
py -m pip install soundfile scipy numpy
py -c "import soundfile as sf, scipy.signal as s, numpy as np; x,r=sf.read('rec.wav'); x=x.mean(axis=1) if x.ndim>1 else x; x=s.resample_poly(x,48000,r); sf.write('crates/stillwave-core/tests/fixtures/speech_48k.wav', x.astype(np.float32), 48000, subtype='FLOAT')"
```
Expected: file exists, 3 s ±0.5 s. (Own recording: no license issue.)

- [ ] **Step 4: Write `testutil.rs` and `offline.rs` with failing tests**

`src/testutil.rs`:
```rust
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
```
`src/offline.rs`:
```rust
use crate::denoiser::{DenoiseError, Denoiser};
use crate::frame::FRAME;
use crate::mixer::Mixer;

/// Run a whole buffer through a denoiser + mixer. Output has the same length as the
/// input and is aligned with it (algorithmic latency removed).
pub fn denoise_buffer(
    d: &mut dyn Denoiser,
    input: &[f32],
    intensity: f32,
) -> Result<Vec<f32>, DenoiseError> {
    let lat = d.latency_samples();
    let mut mixer = Mixer::new(lat);
    let nframes = (input.len() + lat).div_ceil(FRAME);
    let mut out = Vec::with_capacity(nframes * FRAME);
    let (mut inb, mut wet, mut mixed) = ([0f32; FRAME], [0f32; FRAME], [0f32; FRAME]);
    for f in 0..nframes {
        inb.fill(0.0);
        let start = f * FRAME;
        if start < input.len() {
            let end = (start + FRAME).min(input.len());
            inb[..end - start].copy_from_slice(&input[start..end]);
        }
        d.process(&inb, &mut wet)?;
        mixer.process(&inb, &wet, intensity, &mut mixed);
        out.extend_from_slice(&mixed);
    }
    Ok(out[lat..lat + input.len()].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::denoiser::passthrough::Passthrough;
    use crate::testutil::DelayDenoiser;

    fn ramp(n: usize) -> Vec<f32> {
        (0..n).map(|i| ((i % 200) as f32 - 100.0) / 100.0).collect()
    }

    #[test]
    fn passthrough_roundtrips_exactly() {
        let x = ramp(2_000);
        let y = denoise_buffer(&mut Passthrough, &x, 1.0).unwrap();
        assert_eq!(x, y);
    }

    #[test]
    fn latency_is_compensated_and_length_preserved() {
        let x = ramp(1_234);
        for intensity in [0.0, 0.5, 1.0] {
            let y = denoise_buffer(&mut DelayDenoiser::new(960), &x, intensity).unwrap();
            assert_eq!(y.len(), x.len());
            for (a, b) in x.iter().zip(&y) {
                assert!((a - b).abs() < 1e-6, "intensity {intensity}");
            }
        }
    }
}
```
Add to `lib.rs`: `pub mod mixer;` (if not yet), `pub mod offline; pub mod testutil;`. In `denoiser/mod.rs` add `pub mod deepfilter;` and make `check_frame` `pub` (not `pub(crate)`) so `testutil` can use it.

`tests/denoiser_deepfilter.rs`:
```rust
use stillwave_core::denoiser::deepfilter::{DeepFilter, LATENCY_SAMPLES};
use stillwave_core::denoiser::Denoiser;
use stillwave_core::frame::FRAME;
use stillwave_core::offline::denoise_buffer;
use stillwave_core::testutil::{estimate_delay, read_speech_fixture, rms};

#[test]
fn frame_in_frame_out() {
    let mut d = DeepFilter::new().unwrap();
    let mut out = vec![0.0; FRAME];
    d.process(&vec![0.01; FRAME], &mut out).unwrap();
    assert_eq!(out.len(), FRAME);
    assert!(d.process(&[0.0; 100], &mut out).is_err());
}

#[test]
fn silence_in_gives_near_silence() {
    let mut d = DeepFilter::new().unwrap();
    let out = denoise_buffer(&mut d, &vec![0.0; 48_000], 1.0).unwrap();
    assert!(rms(&out) < 1e-3, "rms {}", rms(&out));
}

#[test]
fn speech_survives_and_noise_is_reduced() {
    let speech = read_speech_fixture();
    // deterministic pseudo-noise (LCG) at about -20 dBFS
    let mut s: u32 = 12345;
    let noisy: Vec<f32> = speech
        .iter()
        .map(|&x| {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            x + ((s >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.2
        })
        .collect();
    let mut d = DeepFilter::new().unwrap();
    let out = denoise_buffer(&mut d, &noisy, 1.0).unwrap();
    // The last 0.3 s after speech ends is mostly noise: it must get quieter.
    let tail = |v: &[f32]| rms(&v[v.len() - 14_400..]);
    assert!(rms(&out) > 0.01, "speech was destroyed");
    assert!(tail(&out) < tail(&noisy) * 0.7, "noise not reduced: {} vs {}", tail(&out), tail(&noisy));
}

#[test]
fn measured_latency_matches_constant() {
    let speech = read_speech_fixture();
    let mut d = DeepFilter::new().unwrap();
    // raw (uncompensated) output via direct frame loop
    let mut raw = Vec::new();
    let mut o = vec![0.0; FRAME];
    for c in speech.chunks_exact(FRAME) {
        d.process(c, &mut o).unwrap();
        raw.extend_from_slice(&o);
    }
    let lag = estimate_delay(&speech, &raw, 4_800);
    println!("measured latency: {lag} samples ({:.1} ms)", lag as f32 / 48.0);
    assert!((lag as i64 - LATENCY_SAMPLES as i64).abs() <= 48, "measured {lag}, const {LATENCY_SAMPLES}");
}
```

- [ ] **Step 5: Run to verify failure**

Run: `cargo test -p stillwave-core offline` → compile error (`deepfilter` module missing). Fix by completing Step 6 first for compile; the offline unit tests should then pass, and the integration tests fail until `DeepFilter` exists.

- [ ] **Step 6: Implement `deepfilter.rs`**

```rust
use super::{check_frame, DenoiseError, Denoiser};
use crate::frame::FRAME;
use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::{ArrayView2, ArrayViewMut2};

/// Algorithmic delay of DeepFilterNet 3 (fft window + lookahead), in samples.
/// ~40 ms. Verified by the `measured_latency_matches_constant` test; if that test
/// fails, set this to the printed measured value.
pub const LATENCY_SAMPLES: usize = 1920;

pub struct DeepFilter {
    model: DfTract,
}

impl DeepFilter {
    pub fn new() -> Result<Self, DenoiseError> {
        let rp = RuntimeParams::default_with_ch(1);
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
```
(If `set_pf_beta`/`hop_size` names differ per Step 1, use the documented ones.)

- [ ] **Step 7: Run all core tests**

Run: `cargo test -p stillwave-core -- --nocapture`
Expected: all pass; note the printed measured latency. If `speech_survives_and_noise_is_reduced` fails because the fixture ends with speech (no quiet tail), re-record with ~0.5 s of silence at the end. Do not weaken the thresholds.

- [ ] **Step 8: Commit**
```bash
git add -A
git commit -m "feat: DeepFilterNet 3 denoiser wrapper and offline pipeline"
```

---

### Task 5: `stillwave denoise` offline CLI

**Files:**
- Modify: `crates/stillwave-cli/Cargo.toml`, `crates/stillwave-cli/src/main.rs`
- Test: `crates/stillwave-cli/tests/cli_denoise.rs`

**Interfaces:**
- Consumes: `wav::{read_mono_48k, write_mono_48k}`, `offline::denoise_buffer`, `DeepFilter`, `Passthrough`.
- Produces: `stillwave denoise <IN> <OUT> [--intensity 1.0] [--post-filter 0.0] [--model deepfilter|passthrough]`. Writes mono 48 kHz float WAV, same length as input; prints `processed <s> s audio in <s> s (RTF <x>)` to stderr.

- [ ] **Step 1: Add deps**

`crates/stillwave-cli/Cargo.toml`:
```toml
[dependencies]
stillwave-core = { path = "../stillwave-core" }
clap = { version = "4", features = ["derive"] }
anyhow = "1"

[dev-dependencies]
assert_cmd = "2"
```

- [ ] **Step 2: Write failing test**

`crates/stillwave-cli/tests/cli_denoise.rs`:
```rust
use assert_cmd::Command;
use stillwave_core::wav::{read_mono_48k, write_mono_48k};

#[test]
fn passthrough_model_preserves_audio_and_length() {
    let dir = std::env::temp_dir();
    let (i, o) = (dir.join("sw_cli_in.wav"), dir.join("sw_cli_out.wav"));
    let x: Vec<f32> = (0..24_000).map(|n| (n as f32 * 0.05).sin() * 0.4).collect();
    write_mono_48k(&i, &x).unwrap();
    Command::cargo_bin("stillwave").unwrap()
        .args(["denoise", i.to_str().unwrap(), o.to_str().unwrap(), "--model", "passthrough"])
        .assert().success();
    let y = read_mono_48k(&o).unwrap();
    assert_eq!(x, y);
}

#[test]
fn deepfilter_model_keeps_length() {
    let dir = std::env::temp_dir();
    let (i, o) = (dir.join("sw_cli_in2.wav"), dir.join("sw_cli_out2.wav"));
    let x: Vec<f32> = (0..30_000).map(|n| (n as f32 * 0.02).sin() * 0.3).collect();
    write_mono_48k(&i, &x).unwrap();
    Command::cargo_bin("stillwave").unwrap()
        .args(["denoise", i.to_str().unwrap(), o.to_str().unwrap()])
        .assert().success();
    assert_eq!(read_mono_48k(&o).unwrap().len(), x.len());
}
```

- [ ] **Step 3: Run to verify failure**

Run: `cargo test -p stillwave-cli`
Expected: FAIL — binary has no `denoise` subcommand.

- [ ] **Step 4: Implement `main.rs`**

```rust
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
```

- [ ] **Step 5: Run tests, measure RTF, commit**

Run: `cargo test -p stillwave-cli` → 2 passed.
Run: `cargo run --release -p stillwave-cli -- denoise crates/stillwave-core/tests/fixtures/speech_48k.wav out.wav`
Expected: prints RTF. Write the RTF and your CPU model into `docs/model-license.md` under "Measurements" (RTF must be well below 1.0; roughly <0.3 leaves headroom — if not, flag it to the user before continuing, per the spec's CPU risk).
```bash
git add -A
git commit -m "feat: stillwave denoise offline CLI"
```

---

### Task 6: Python evaluation harness

**Files:**
- Create: `eval/requirements.txt`, `eval/stillwave_eval/{__init__.py,mix.py,metrics.py}`, `eval/build_set.py`, `eval/run_eval.py`, `eval/tests/{test_mix.py,test_metrics.py}`

**Interfaces:**
- Produces: `mix.mix_at_snr(clean, noise, snr_db, rng) -> (clean_ref, noisy)`; `metrics.align(ref, test, max_lag=4800) -> np.ndarray`; `metrics.score(clean48, enhanced48) -> dict(dnsmos=float, pesq=float, stoi=float)`; `build_set.py` writes `<out>/noisy/*.wav`, `<out>/clean/*.wav`, `<out>/manifest.csv` (`id,category,snr,clean,noisy`); `run_eval.py` writes `<out>/results.json` = `{category: {dnsmos, pesq, stoi, n}, "all": {...}}`.

- [ ] **Step 1: Environment**

`eval/requirements.txt`:
```
numpy
scipy
soundfile
pesq
pystoi
speechmos
pytest
```
Run: `py -m venv eval/.venv; eval/.venv/Scripts/pip install -r eval/requirements.txt`
(`pesq` builds a C extension: needs MSVC Build Tools, already required by Rust.)

- [ ] **Step 2: Write failing tests**

`eval/tests/test_mix.py`:
```python
import numpy as np
from stillwave_eval.mix import mix_at_snr

def snr_db(clean, noisy):
    n = noisy - clean
    return 10 * np.log10(np.mean(clean**2) / np.mean(n**2))

def test_mix_hits_target_snr():
    rng = np.random.default_rng(0)
    clean = 0.05 * rng.standard_normal(48000)
    noise = 0.05 * rng.standard_normal(96000)
    for target in (-5, 0, 10):
        ref, noisy = mix_at_snr(clean, noise, target, np.random.default_rng(1))
        assert abs(snr_db(ref, noisy) - target) < 0.1

def test_short_noise_is_tiled():
    rng = np.random.default_rng(0)
    ref, noisy = mix_at_snr(0.05 * rng.standard_normal(48000), 0.05 * rng.standard_normal(1000), 5, rng)
    assert len(noisy) == 48000 == len(ref)

def test_no_clipping():
    rng = np.random.default_rng(0)
    ref, noisy = mix_at_snr(0.9 * rng.standard_normal(48000).clip(-1, 1), rng.standard_normal(48000), -5, rng)
    assert np.max(np.abs(noisy)) <= 0.99 + 1e-6
```
`eval/tests/test_metrics.py`:
```python
import numpy as np
from stillwave_eval.metrics import align, score

def speechlike(n=48000 * 3, seed=0):
    rng = np.random.default_rng(seed)
    t = np.arange(n) / 48000
    env = (np.sin(2 * np.pi * 3 * t) > 0) * 0.3
    return (env * np.sin(2 * np.pi * 180 * t) + 0.01 * rng.standard_normal(n)).astype(np.float32)

def test_align_removes_delay():
    x = speechlike()
    delayed = np.concatenate([np.zeros(960, np.float32), x])[: len(x)]
    y = align(x, delayed)
    assert np.allclose(y[2000:-2000], x[2000:-2000], atol=1e-6)

def test_perfect_enhancement_scores_high_stoi():
    x = speechlike()
    s = score(x, x.copy())
    assert s["stoi"] > 0.99
    assert s["pesq"] > 4.0
```

- [ ] **Step 3: Run to verify failure**

Run: `cd eval; .venv/Scripts/python -m pytest -q`
Expected: ImportError — `stillwave_eval` not found.

- [ ] **Step 4: Implement `mix.py` and `metrics.py`**

`eval/stillwave_eval/__init__.py`: empty file.

`eval/stillwave_eval/mix.py`:
```python
import numpy as np

def mix_at_snr(clean, noise, snr_db, rng):
    """Return (clean_reference, noisy) with the requested SNR. Both are scaled together
    if peak normalisation is needed so the reference stays comparable."""
    clean = np.asarray(clean, dtype=np.float64)
    noise = np.asarray(noise, dtype=np.float64)
    if len(noise) < len(clean):
        noise = np.tile(noise, int(np.ceil(len(clean) / len(noise))))
    start = int(rng.integers(0, len(noise) - len(clean) + 1))
    n = noise[start:start + len(clean)]
    pc = np.mean(clean ** 2) + 1e-12
    pn = np.mean(n ** 2) + 1e-12
    scale = np.sqrt(pc / (pn * 10 ** (snr_db / 10)))
    noisy = clean + scale * n
    peak = np.max(np.abs(noisy))
    g = 0.99 / peak if peak > 0.99 else 1.0
    return (clean * g).astype(np.float32), (noisy * g).astype(np.float32)
```
`eval/stillwave_eval/metrics.py`:
```python
import numpy as np
from scipy.signal import resample_poly, correlate
from pesq import pesq
from pystoi import stoi
from speechmos import dnsmos

def to16k(x):
    return resample_poly(np.asarray(x, dtype=np.float64), 1, 3).astype(np.float32)

def align(ref, test, max_lag=4800):
    """Shift `test` earlier by the lag that maximises cross-correlation with `ref`
    (needed for recordings such as Krisp's, which have unknown latency)."""
    n = min(len(ref), len(test), 48000 * 5)
    c = correlate(test[:n], ref[:n], mode="full", method="fft")
    mid = n - 1
    window = c[mid: mid + max_lag + 1]          # lags 0..max_lag (test delayed)
    lag = int(np.argmax(window))
    out = np.concatenate([test[lag:], np.zeros(lag, dtype=test.dtype)])
    return out[: len(ref)] if len(out) >= len(ref) else np.pad(out, (0, len(ref) - len(out)))

def score(clean48, enhanced48):
    enhanced48 = align(clean48, enhanced48)
    c, e = to16k(clean48), to16k(enhanced48)
    m = min(len(c), len(e))
    c, e = c[:m], e[:m]
    return {
        "dnsmos": float(dnsmos.run(e, 16000)["ovrl_mos"]),
        "pesq": float(pesq(16000, c, e, "wb")),
        "stoi": float(stoi(c, e, 16000, extended=False)),
    }
```
(If `speechmos` returns a different key than `ovrl_mos`, print the dict once and fix the key; the test for DNSMOS is covered by `run_eval` smoke in Step 7.)

- [ ] **Step 5: Implement `build_set.py`**

Input layout (placed by you, not downloaded by code — datasets have licences/terms to accept):
```
eval/data/speech/*.wav|*.flac            clean speech (LibriSpeech dev-clean or VCTK)
eval/data/noise/<category>/*.wav         e.g. keyboard, fan, traffic, babble, dog (DEMAND, MUSAN, FSD50K)
```
```python
import argparse, csv, glob, os
import numpy as np, soundfile as sf
from scipy.signal import resample_poly
from stillwave_eval.mix import mix_at_snr

def load48(path):
    x, sr = sf.read(path, dtype="float32")
    if x.ndim > 1:
        x = x.mean(axis=1)
    if sr != 48000:
        from math import gcd
        g = gcd(sr, 48000)
        x = resample_poly(x, 48000 // g, sr // g).astype(np.float32)
    return x

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--speech", default="eval/data/speech")
    ap.add_argument("--noise", default="eval/data/noise")
    ap.add_argument("--out", default="eval/data/set")
    ap.add_argument("--snrs", type=float, nargs="+", default=[-5, 0, 5, 10, 15])
    ap.add_argument("--clips", type=int, default=10, help="speech clips per (category, snr)")
    ap.add_argument("--seed", type=int, default=1234)
    a = ap.parse_args()

    rng = np.random.default_rng(a.seed)
    speech_files = sorted(glob.glob(os.path.join(a.speech, "*.wav")) + glob.glob(os.path.join(a.speech, "*.flac")))
    cats = sorted(d for d in os.listdir(a.noise) if os.path.isdir(os.path.join(a.noise, d)))
    assert speech_files, f"no speech in {a.speech}"
    assert cats, f"no noise categories in {a.noise}"
    for sub in ("clean", "noisy"):
        os.makedirs(os.path.join(a.out, sub), exist_ok=True)

    rows = []
    for cat in cats:
        noise_files = sorted(glob.glob(os.path.join(a.noise, cat, "*.wav")) + glob.glob(os.path.join(a.noise, cat, "*.flac")))
        for snr in a.snrs:
            picks = rng.choice(len(speech_files), size=min(a.clips, len(speech_files)), replace=False)
            for k, si in enumerate(picks):
                clean = load48(speech_files[si])[: 48000 * 10]
                noise = load48(noise_files[int(rng.integers(len(noise_files)))])
                ref, noisy = mix_at_snr(clean, noise, snr, rng)
                cid = f"{cat}_snr{int(snr)}_{k:02d}"
                sf.write(os.path.join(a.out, "clean", cid + ".wav"), ref, 48000, subtype="FLOAT")
                sf.write(os.path.join(a.out, "noisy", cid + ".wav"), noisy, 48000, subtype="FLOAT")
                rows.append([cid, cat, snr, f"clean/{cid}.wav", f"noisy/{cid}.wav"])
    with open(os.path.join(a.out, "manifest.csv"), "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["id", "category", "snr", "clean", "noisy"])
        w.writerows(rows)
    print(f"wrote {len(rows)} clips to {a.out}")

if __name__ == "__main__":
    main()
```

- [ ] **Step 6: Implement `run_eval.py`**

```python
import argparse, csv, json, os, subprocess
from collections import defaultdict
import numpy as np, soundfile as sf
from stillwave_eval.metrics import score

def load(path):
    x, sr = sf.read(path, dtype="float32")
    assert sr == 48000, f"{path} must be 48 kHz"
    return x.mean(axis=1) if x.ndim > 1 else x

def main():
    ap = argparse.ArgumentParser(description="Score a denoiser on the test set.")
    ap.add_argument("--set", default="eval/data/set")
    ap.add_argument("--out", default="eval/out")
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--exe", help="path to stillwave.exe; runs `denoise` on every noisy clip")
    g.add_argument("--enhanced-dir", help="directory with <id>.wav already-enhanced clips (e.g. Krisp recordings)")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    enh_dir = a.enhanced_dir or os.path.join(a.out, "enhanced")
    os.makedirs(enh_dir, exist_ok=True)

    per = defaultdict(list)
    with open(os.path.join(a.set, "manifest.csv")) as f:
        rows = list(csv.DictReader(f))
    for r in rows:
        enh = os.path.join(enh_dir, r["id"] + ".wav")
        if a.exe:
            subprocess.run([a.exe, "denoise", os.path.join(a.set, r["noisy"]), enh], check=True, capture_output=True)
        s = score(load(os.path.join(a.set, r["clean"])), load(enh))
        per[r["category"]].append(s)
        per["all"].append(s)
        print(r["id"], {k: round(v, 3) for k, v in s.items()})

    summary = {c: {**{k: float(np.mean([s[k] for s in v])) for k in ("dnsmos", "pesq", "stoi")}, "n": len(v)} for c, v in per.items()}
    with open(os.path.join(a.out, "results.json"), "w") as f:
        json.dump(summary, f, indent=2)
    print(json.dumps(summary, indent=2))

if __name__ == "__main__":
    main()
```

- [ ] **Step 7: Run tests, smoke the pipeline, commit**

Run: `cd eval; .venv/Scripts/python -m pytest -q` → all pass.
Smoke: put 3 speech files in `eval/data/speech/` and one noise clip in `eval/data/noise/fan/`, then
```
eval/.venv/Scripts/python eval/build_set.py --clips 2 --snrs 0 10
eval/.venv/Scripts/python eval/run_eval.py --exe target/release/stillwave.exe
```
(build release first: `cargo build --release -p stillwave-cli`; run from the repo root with `PYTHONPATH=eval`.)
Expected: `results.json` with dnsmos/pesq/stoi per category. If DNSMOS key errors, fix as noted in Step 4.
```bash
git add -A
git commit -m "feat: Python evaluation harness (DNSMOS, PESQ, STOI)"
```

---

### Task 7: Baseline, regression check and Krisp comparison procedure

**Files:**
- Create: `eval/check_regression.py`, `eval/tests/test_regression.py`, `scripts/ci.ps1`, `docs/krisp-comparison.md`, `eval/baseline.json` (generated)

**Interfaces:**
- Produces: `check_regression.check(baseline: dict, current: dict, max_dnsmos_drop=0.05, max_stoi_drop=0.01) -> list[str]` (empty = pass); CLI `check_regression.py <baseline.json> <results.json>` exits 1 on any failure.

- [ ] **Step 1: Write failing test**

`eval/tests/test_regression.py`:
```python
from check_regression import check

BASE = {"fan": {"dnsmos": 3.2, "stoi": 0.90, "pesq": 2.0, "n": 5}}

def test_pass_when_equal_or_better():
    assert check(BASE, {"fan": {"dnsmos": 3.3, "stoi": 0.91, "pesq": 2.0, "n": 5}}) == []

def test_fail_on_dnsmos_drop():
    msgs = check(BASE, {"fan": {"dnsmos": 3.1, "stoi": 0.90, "pesq": 2.0, "n": 5}})
    assert len(msgs) == 1 and "dnsmos" in msgs[0]

def test_fail_on_stoi_drop():
    assert check(BASE, {"fan": {"dnsmos": 3.2, "stoi": 0.85, "pesq": 2.0, "n": 5}})

def test_missing_category_fails():
    assert check(BASE, {})
```

- [ ] **Step 2: Run to verify failure**

Run: `cd eval; $env:PYTHONPATH="."; .venv/Scripts/python -m pytest tests/test_regression.py -q`
Expected: ImportError `check_regression`.

- [ ] **Step 3: Implement `check_regression.py`**

```python
import json, sys

def check(baseline, current, max_dnsmos_drop=0.05, max_stoi_drop=0.01):
    problems = []
    for cat, b in baseline.items():
        c = current.get(cat)
        if c is None:
            problems.append(f"{cat}: missing from results")
            continue
        if b["dnsmos"] - c["dnsmos"] > max_dnsmos_drop:
            problems.append(f"{cat}: dnsmos {c['dnsmos']:.3f} < baseline {b['dnsmos']:.3f} - {max_dnsmos_drop}")
        if b["stoi"] - c["stoi"] > max_stoi_drop:
            problems.append(f"{cat}: stoi {c['stoi']:.3f} < baseline {b['stoi']:.3f} - {max_stoi_drop}")
    return problems

if __name__ == "__main__":
    base, cur = (json.load(open(p)) for p in sys.argv[1:3])
    msgs = check(base, cur)
    for m in msgs:
        print("REGRESSION:", m)
    sys.exit(1 if msgs else 0)
```

- [ ] **Step 4: CI script**

`scripts/ci.ps1`:
```powershell
$ErrorActionPreference = "Stop"
cargo test --workspace
if ($LASTEXITCODE) { exit 1 }
cargo build --release -p stillwave-cli
if ($LASTEXITCODE) { exit 1 }
if (Test-Path eval/data/set/manifest.csv) {
    $env:PYTHONPATH = "eval"
    eval/.venv/Scripts/python eval/run_eval.py --exe target/release/stillwave.exe
    if ($LASTEXITCODE) { exit 1 }
    eval/.venv/Scripts/python eval/check_regression.py eval/baseline.json eval/out/results.json
    if ($LASTEXITCODE) { exit 1 }
} else {
    Write-Warning "eval set not built; skipping score regression (run eval/build_set.py)"
}
```

- [ ] **Step 5: Build the real test set, record the baseline**

Place speech + noise per Task 6 (LibriSpeech dev-clean, DEMAND/MUSAN/FSD50K categories: keyboard, fan, traffic, babble, dog; accept each dataset's terms yourself). Then:
```
$env:PYTHONPATH="eval"
eval/.venv/Scripts/python eval/build_set.py
eval/.venv/Scripts/python eval/run_eval.py --exe target/release/stillwave.exe
Copy-Item eval/out/results.json eval/baseline.json
```
Run `scripts/ci.ps1` → passes against its own baseline.

- [ ] **Step 6: Krisp comparison doc**

Create `docs/krisp-comparison.md` containing exactly this procedure: (1) install Krisp and VB-Cable; (2) set Krisp's microphone to the virtual noisy source — play each `eval/data/set/noisy/<id>.wav` into a second virtual cable chosen as Krisp's mic input and record Krisp's virtual mic output at 48 kHz mono into `eval/data/krisp/<id>.wav` (Audacity, WASAPI loopback); (3) score with `run_eval.py --enhanced-dir eval/data/krisp --out eval/out_krisp`; (4) compare `results.json` files per category; (5) note it is informal and Krisp's terms of service must be checked; recordings are never committed. Add the spec's fallback ladder: tune lookahead/post-filter/mix → fine-tune on weak categories → add VAD gate.

- [ ] **Step 7: Run tests and commit**

Run: `cd eval; $env:PYTHONPATH="."; .venv/Scripts/python -m pytest -q` → all pass.
```bash
git add -A
git commit -m "feat: score regression check, baseline and Krisp comparison procedure"
```

**Phase 1 exit check:** listen to a denoised clip (`stillwave denoise`), read `eval/baseline.json`, and record RTF in `docs/model-license.md`. Decide with the user whether quality/CPU justify continuing before Phase 2.

---

## PHASE 2 — Live engine

### Task 8: Drift correction (`DriftReader`, `DriftController`)

**Files:**
- Create: `src/drift.rs`
- Modify: `Cargo.toml` (core: `ringbuf = "0.4"`), `src/lib.rs` (`pub mod drift;`)

**Interfaces:**
- Produces: `DriftReader::new() -> Self`; `DriftReader::read<C: ringbuf::traits::Consumer<Item = f32>>(&mut self, cons: &mut C, out: &mut [f32], ratio: f64) -> usize` — fills up to `out.len()` samples consuming `ratio` input samples per output sample (linear interpolation); returns the number written (< len on underrun); `DriftController::new(target_fill: usize) -> Self`; `DriftController::update(&mut self, fill: usize) -> f64` returns the ratio (`1.0 ± ≤0.01`).

- [ ] **Step 1: Write failing tests**

```rust
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;

pub struct DriftReader {
    s0: f32,
    s1: f32,
    frac: f64,
}

pub struct DriftController {
    target: f64,
    avg: f64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::FRAME;

    #[test]
    fn ratio_one_is_one_sample_delayed_identity() {
        let rb = HeapRb::<f32>::new(4096);
        let (mut p, mut c) = rb.split();
        let x: Vec<f32> = (0..100).map(|i| i as f32).collect();
        p.push_slice(&x);
        let mut r = DriftReader::new();
        let mut out = [0.0f32; 50];
        let n = r.read(&mut c, &mut out, 1.0);
        assert_eq!(n, 50);
        // First two reads prime s0/s1 (zeros), then values follow in order.
        for i in 2..50 {
            assert!((out[i] - (i as f32 - 2.0)).abs() < 1e-5, "i={i} out={}", out[i]);
        }
    }

    #[test]
    fn underrun_returns_short_count() {
        let rb = HeapRb::<f32>::new(64);
        let (mut p, mut c) = rb.split();
        p.push_slice(&[1.0; 10]);
        let mut r = DriftReader::new();
        let mut out = [0.0f32; 50];
        let n = r.read(&mut c, &mut out, 1.0);
        assert!(n > 0 && n < 50);
    }

    #[test]
    fn controller_keeps_fill_bounded_under_producer_drift() {
        // Producer runs 0.1% fast relative to the consumer's nominal rate.
        let target = FRAME * 2;
        let rb = HeapRb::<f32>::new(FRAME * 16);
        let (mut p, mut c) = rb.split();
        p.push_slice(&vec![0.0; target]);
        let mut ctl = DriftController::new(target);
        let mut rd = DriftReader::new();
        let mut produced_f = 0.0f64;
        let mut out = vec![0.0f32; FRAME];
        let mut worst = 0usize;
        for tick in 0..12_000 {
            produced_f += FRAME as f64 * 1.001;
            let whole = produced_f as usize;
            produced_f -= whole as f64;
            let _ = p.push_slice(&vec![0.1; whole]);
            let ratio = ctl.update(c.occupied_len());
            rd.read(&mut c, &mut out, ratio);
            if tick > 6_000 {
                worst = worst.max(c.occupied_len().abs_diff(target));
            }
        }
        assert!(worst < target / 2, "fill wandered {worst} samples from target {target}");
    }

    #[test]
    fn controller_ratio_is_clamped() {
        let mut ctl = DriftController::new(100);
        for _ in 0..1000 {
            ctl.update(1_000_000);
        }
        assert!((ctl.update(1_000_000) - 1.01).abs() < 1e-9);
        let mut ctl = DriftController::new(100);
        for _ in 0..1000 {
            ctl.update(0);
        }
        assert!((ctl.update(0) - 0.99).abs() < 1e-9);
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p stillwave-core drift` → compile error (`new`/`read`/`update` not found).

- [ ] **Step 3: Implement**

```rust
impl DriftReader {
    pub fn new() -> Self {
        Self { s0: 0.0, s1: 0.0, frac: 2.0 } // frac>=1 forces two pops to prime
    }

    pub fn read<C: Consumer<Item = f32>>(&mut self, cons: &mut C, out: &mut [f32], ratio: f64) -> usize {
        let mut n = 0;
        while n < out.len() {
            while self.frac >= 1.0 {
                match cons.try_pop() {
                    Some(x) => {
                        self.s0 = self.s1;
                        self.s1 = x;
                        self.frac -= 1.0;
                    }
                    None => return n,
                }
            }
            out[n] = self.s0 + (self.s1 - self.s0) * self.frac as f32;
            self.frac += ratio;
            n += 1;
        }
        n
    }
}

impl Default for DriftReader {
    fn default() -> Self {
        Self::new()
    }
}

impl DriftController {
    const GAIN: f64 = 0.02;
    const MAX_DEV: f64 = 0.01;
    const SMOOTH: f64 = 0.01;

    pub fn new(target_fill: usize) -> Self {
        Self { target: target_fill as f64, avg: target_fill as f64 }
    }

    /// `fill` = samples currently buffered. Above target -> consume faster (ratio > 1).
    pub fn update(&mut self, fill: usize) -> f64 {
        self.avg += (fill as f64 - self.avg) * Self::SMOOTH;
        let rel = (self.avg - self.target) / self.target.max(1.0);
        1.0 + (rel * Self::GAIN).clamp(-Self::MAX_DEV, Self::MAX_DEV)
    }
}
```
Note: `controller_ratio_is_clamped` needs a huge error to saturate: `rel*0.02` with rel = (1e6-100)/100 ≈ 1e4 → saturates; and `fill=0` gives rel = -1 → -0.02 → clamped to -0.01 ✓.

- [ ] **Step 4: Run tests and commit**

Run: `cargo test -p stillwave-core drift` → 4 passed. If the drift-bounded test fails by a small margin, raise `GAIN` (not the test bound) and re-run; document the final value.
```bash
git add -A
git commit -m "feat: clock-drift correction reader and controller"
```

---

### Task 9: Stats, fallback guard, device traits and fakes

**Files:**
- Create: `src/stats.rs`, `src/guard.rs`, `src/device.rs`
- Modify: `src/testutil.rs` (add fakes), `src/lib.rs`

**Interfaces:**
- Produces:
  - `stats::Stats` (all atomics; `Default`), methods `set_input_peak(f32)`, `set_output_peak(f32)`, `snapshot(&self) -> StatsSnapshot`; `StatsSnapshot { underruns: u64, overruns: u64, frame_us: u32, cpu_percent: f32, passthrough: bool, input_level: f32, output_level: f32, latency_ms: f32 }`. Public atomic fields: `underruns: AtomicU64`, `overruns: AtomicU64`, `frame_us: AtomicU32`, `passthrough: AtomicBool`, `latency_samples: AtomicU32`.
  - `guard::FallbackGuard::new(budget_us: u32) -> Self`; `begin_frame(&mut self) -> bool` (true = bypass the model this frame); `end_frame(&mut self, elapsed_us: u32) -> bool` (true = just tripped into passthrough); `is_bypassing(&self) -> bool`.
  - `device::{PushFn, PullFn, ErrorFn, MicSelection, DeviceError, CaptureSource, Sink, DeviceFactory}` as below.
  - `testutil::{FakeFactory, SlowDenoiser}`.

```rust
// device.rs (the interface contract — copy exactly)
pub type PushFn = Box<dyn FnMut(&[f32]) + Send>;          // capture -> engine, 48 kHz mono
pub type PullFn = Box<dyn FnMut(&mut [f32]) + Send>;      // engine -> sink: must fill the whole slice
pub type ErrorFn = Box<dyn FnMut(DeviceError) + Send>;
#[derive(Debug, Clone, PartialEq)]
pub enum MicSelection { Default, Named(String) }
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum DeviceError {
    #[error("device not found: {0}")] NotFound(String),
    #[error("device lost")] Lost,
    #[error("audio backend: {0}")] Backend(String),
}
pub trait CaptureSource: Send { fn start(&mut self, push: PushFn, on_error: ErrorFn) -> Result<(), DeviceError>; fn stop(&mut self); }
pub trait Sink: Send { fn start(&mut self, pull: PullFn, on_error: ErrorFn) -> Result<(), DeviceError>; fn stop(&mut self); }
pub trait DeviceFactory: Send {
    fn open_capture(&self, sel: &MicSelection) -> Result<Box<dyn CaptureSource>, DeviceError>;
    fn open_sink(&self) -> Result<Box<dyn Sink>, DeviceError>;
    fn default_capture_name(&self) -> Option<String>;
}
```

- [ ] **Step 1: Write failing tests for `stats.rs` and `guard.rs`**

`src/guard.rs`:
```rust
use std::collections::VecDeque;

pub struct FallbackGuard {
    budget_us: u32,
    window: VecDeque<u32>,
    bypass_left: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_model_never_bypasses() {
        let mut g = FallbackGuard::new(8_000);
        for _ in 0..500 {
            assert!(!g.begin_frame());
            assert!(!g.end_frame(3_000));
        }
    }

    #[test]
    fn sustained_slowness_trips_then_recovers() {
        let mut g = FallbackGuard::new(8_000);
        let mut tripped = false;
        for _ in 0..60 {
            g.begin_frame();
            tripped |= g.end_frame(15_000);
        }
        assert!(tripped);
        assert!(g.is_bypassing());
        // 200 bypassed frames, then the model is retried.
        for _ in 0..200 {
            assert!(g.begin_frame());
        }
        assert!(!g.begin_frame());
    }

    #[test]
    fn single_spike_does_not_trip() {
        let mut g = FallbackGuard::new(8_000);
        for i in 0..200 {
            g.begin_frame();
            assert!(!g.end_frame(if i == 100 { 30_000 } else { 2_000 }));
        }
    }
}
```
`src/stats.rs` tests:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn snapshot_derives_cpu_and_latency() {
        let s = Stats::default();
        s.frame_us.store(2_500, Relaxed);
        s.latency_samples.store(2_400, Relaxed);
        s.underruns.store(3, Relaxed);
        s.set_input_peak(0.5);
        let snap = s.snapshot();
        assert_eq!(snap.underruns, 3);
        assert!((snap.cpu_percent - 25.0).abs() < 0.01);
        assert!((snap.latency_ms - 50.0).abs() < 0.01);
        assert!((snap.input_level - 0.5).abs() < 1e-6);
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p stillwave-core guard stats` → compile errors.

- [ ] **Step 3: Implement `guard.rs` and `stats.rs`**

`guard.rs` (above tests):
```rust
impl FallbackGuard {
    const WINDOW: usize = 50;      // 0.5 s of frames
    const BYPASS_FRAMES: u32 = 200; // 2 s before retrying the model

    pub fn new(budget_us: u32) -> Self {
        Self { budget_us, window: VecDeque::with_capacity(Self::WINDOW + 1), bypass_left: 0 }
    }
    pub fn begin_frame(&mut self) -> bool {
        if self.bypass_left > 0 {
            self.bypass_left -= 1;
            return true;
        }
        false
    }
    pub fn end_frame(&mut self, elapsed_us: u32) -> bool {
        if self.bypass_left > 0 {
            return false;
        }
        self.window.push_back(elapsed_us);
        if self.window.len() > Self::WINDOW {
            self.window.pop_front();
        }
        if self.window.len() == Self::WINDOW {
            let avg = self.window.iter().map(|&v| v as u64).sum::<u64>() / Self::WINDOW as u64;
            if avg > self.budget_us as u64 {
                self.bypass_left = Self::BYPASS_FRAMES;
                self.window.clear();
                return true;
            }
        }
        false
    }
    pub fn is_bypassing(&self) -> bool {
        self.bypass_left > 0
    }
}
```
`stats.rs`:
```rust
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

#[derive(Default)]
pub struct Stats {
    pub underruns: AtomicU64,
    pub overruns: AtomicU64,
    pub frame_us: AtomicU32,
    pub passthrough: AtomicBool,
    pub latency_samples: AtomicU32,
    input_peak: AtomicU32,  // f32 bits
    output_peak: AtomicU32, // f32 bits
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatsSnapshot {
    pub underruns: u64,
    pub overruns: u64,
    pub frame_us: u32,
    pub cpu_percent: f32,
    pub passthrough: bool,
    pub input_level: f32,
    pub output_level: f32,
    pub latency_ms: f32,
}

impl Stats {
    pub fn set_input_peak(&self, v: f32) {
        self.input_peak.store(v.to_bits(), Relaxed);
    }
    pub fn set_output_peak(&self, v: f32) {
        self.output_peak.store(v.to_bits(), Relaxed);
    }
    pub fn snapshot(&self) -> StatsSnapshot {
        let frame_us = self.frame_us.load(Relaxed);
        StatsSnapshot {
            underruns: self.underruns.load(Relaxed),
            overruns: self.overruns.load(Relaxed),
            frame_us,
            cpu_percent: frame_us as f32 / 10_000.0 * 100.0,
            passthrough: self.passthrough.load(Relaxed),
            input_level: f32::from_bits(self.input_peak.load(Relaxed)),
            output_level: f32::from_bits(self.output_peak.load(Relaxed)),
            latency_ms: self.latency_samples.load(Relaxed) as f32 / 48.0,
        }
    }
}
```

- [ ] **Step 4: Write `device.rs`** exactly as the contract above, with `use thiserror` already a dependency.

- [ ] **Step 5: Add fakes to `testutil.rs`**

```rust
use crate::device::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Wraps a denoiser and sleeps `delay` per frame to simulate a model that cannot keep up.
pub struct SlowDenoiser<D: Denoiser> {
    pub inner: D,
    pub delay: Duration,
}
impl<D: Denoiser> Denoiser for SlowDenoiser<D> {
    fn process(&mut self, i: &[f32], o: &mut [f32]) -> Result<(), DenoiseError> {
        std::thread::sleep(self.delay);
        self.inner.process(i, o)
    }
    fn latency_samples(&self) -> usize {
        self.inner.latency_samples()
    }
}

/// Fake devices paced in real time (10 ms per 480-sample chunk).
#[derive(Clone)]
pub struct FakeFactory {
    pub signal: Arc<Vec<f32>>,                 // looped by every capture opened
    pub mic_available: Arc<AtomicBool>,        // false => open_capture fails NotFound
    pub sink_present: Arc<AtomicBool>,         // false => open_sink fails NotFound
    pub fail_capture: Arc<AtomicBool>,         // set true to make the running capture report Lost
    pub stall_capture: Arc<AtomicBool>,        // true => capture stops delivering (forces underruns)
    pub recorded: Arc<Mutex<Vec<f32>>>,        // everything the sink was asked to play
    pub default_name: Arc<Mutex<String>>,
    pub capture_opens: Arc<AtomicUsize>,
}

impl FakeFactory {
    pub fn new(signal: Vec<f32>) -> Self {
        Self {
            signal: Arc::new(signal),
            mic_available: Arc::new(AtomicBool::new(true)),
            sink_present: Arc::new(AtomicBool::new(true)),
            fail_capture: Arc::new(AtomicBool::new(false)),
            stall_capture: Arc::new(AtomicBool::new(false)),
            recorded: Arc::new(Mutex::new(Vec::new())),
            default_name: Arc::new(Mutex::new("Fake Mic A".into())),
            capture_opens: Arc::new(AtomicUsize::new(0)),
        }
    }
}

struct FakeCapture {
    f: FakeFactory,
    stop: Arc<AtomicBool>,
    h: Option<std::thread::JoinHandle<()>>,
}
impl CaptureSource for FakeCapture {
    fn start(&mut self, mut push: PushFn, mut on_error: ErrorFn) -> Result<(), DeviceError> {
        let (f, stop) = (self.f.clone(), self.stop.clone());
        self.h = Some(std::thread::spawn(move || {
            let mut pos = 0usize;
            while !stop.load(SeqCst) {
                if f.fail_capture.swap(false, SeqCst) {
                    on_error(DeviceError::Lost);
                    return;
                }
                if !f.stall_capture.load(SeqCst) {
                    let n = crate::frame::FRAME;
                    let chunk: Vec<f32> = (0..n).map(|i| f.signal[(pos + i) % f.signal.len()]).collect();
                    pos = (pos + n) % f.signal.len();
                    push(&chunk);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }));
        Ok(())
    }
    fn stop(&mut self) {
        self.stop.store(true, SeqCst);
        if let Some(h) = self.h.take() {
            let _ = h.join();
        }
    }
}

struct FakeSink {
    f: FakeFactory,
    stop: Arc<AtomicBool>,
    h: Option<std::thread::JoinHandle<()>>,
}
impl Sink for FakeSink {
    fn start(&mut self, mut pull: PullFn, _on_error: ErrorFn) -> Result<(), DeviceError> {
        let (f, stop) = (self.f.clone(), self.stop.clone());
        self.h = Some(std::thread::spawn(move || {
            let mut buf = vec![0.0f32; crate::frame::FRAME];
            while !stop.load(SeqCst) {
                pull(&mut buf);
                f.recorded.lock().unwrap().extend_from_slice(&buf);
                std::thread::sleep(Duration::from_millis(10));
            }
        }));
        Ok(())
    }
    fn stop(&mut self) {
        self.stop.store(true, SeqCst);
        if let Some(h) = self.h.take() {
            let _ = h.join();
        }
    }
}

impl DeviceFactory for FakeFactory {
    fn open_capture(&self, _sel: &MicSelection) -> Result<Box<dyn CaptureSource>, DeviceError> {
        if !self.mic_available.load(SeqCst) {
            return Err(DeviceError::NotFound("fake mic".into()));
        }
        self.capture_opens.fetch_add(1, SeqCst);
        Ok(Box::new(FakeCapture { f: self.clone(), stop: Arc::new(AtomicBool::new(false)), h: None }))
    }
    fn open_sink(&self) -> Result<Box<dyn Sink>, DeviceError> {
        if !self.sink_present.load(SeqCst) {
            return Err(DeviceError::NotFound("CABLE Input".into()));
        }
        Ok(Box::new(FakeSink { f: self.clone(), stop: Arc::new(AtomicBool::new(false)), h: None }))
    }
    fn default_capture_name(&self) -> Option<String> {
        Some(self.default_name.lock().unwrap().clone())
    }
}
```
Add `pub mod device; pub mod guard; pub mod stats;` to `lib.rs`. The fakes are exercised by the engine tests in Task 10 (no separate test here).

- [ ] **Step 6: Run tests and commit**

Run: `cargo test -p stillwave-core guard stats` → 4 passed; `cargo build -p stillwave-core` compiles with the fakes.
```bash
git add -A
git commit -m "feat: stats, fallback guard, device traits and fakes"
```

---

### Task 10: Engine core (threads, intensity, underrun, passthrough fallback)

**Files:**
- Create: `src/engine.rs`, `tests/engine_pipeline.rs`
- Modify: `src/lib.rs` (`pub mod engine;`), core `Cargo.toml` (none new)

**Interfaces:**
- Consumes: `Denoiser`, `Mixer`, `DriftReader`, `DriftController`, `Stats`, `FallbackGuard`, `DeviceFactory`, `FRAME`.
- Produces:
  - `EngineConfig { pub mic: MicSelection, pub intensity: f32, pub enabled: bool, pub out_target_frames: usize }` with `Default` (`Default` mic, `1.0`, `true`, `2`).
  - `enum EngineEvent { MicLost, MicRestored(String), SinkLost, FellBackToPassthrough, ModelRecovered }` (`Debug, Clone, PartialEq`).
  - `Engine::start(factory: Box<dyn DeviceFactory>, denoiser: Box<dyn Denoiser>, cfg: EngineConfig) -> Result<(Engine, std::sync::mpsc::Receiver<EngineEvent>), DeviceError>` — fails only if the sink cannot be opened; a missing mic does not fail (retried by Task 11).
  - `Engine::{set_enabled(&self, bool), set_intensity(&self, f32), set_mic(&self, MicSelection), stats(&self) -> StatsSnapshot, stop(self)}`.
  - Task 10 implements everything except reconnect/`set_mic` handling; `set_mic` is a stub that stores the value (completed in Task 11).

- [ ] **Step 1: Write failing pipeline tests**

`tests/engine_pipeline.rs`:
```rust
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;
use stillwave_core::denoiser::passthrough::Passthrough;
use stillwave_core::engine::{Engine, EngineConfig};
use stillwave_core::testutil::{estimate_delay, rms, FakeFactory, SlowDenoiser};

fn tone(secs: f32) -> Vec<f32> {
    (0..(48_000.0 * secs) as usize)
        .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin() * 0.4)
        .collect()
}

fn run_for(f: &FakeFactory, den: Box<dyn stillwave_core::denoiser::Denoiser>, cfg: EngineConfig, ms: u64) -> Engine {
    let (e, _rx) = Engine::start(Box::new(f.clone()), den, cfg).unwrap();
    std::thread::sleep(Duration::from_millis(ms));
    e
}

#[test]
fn passthrough_pipeline_delivers_the_signal_with_small_delay() {
    let sig = tone(1.0);
    let f = FakeFactory::new(sig.clone());
    let e = run_for(&f, Box::new(Passthrough), EngineConfig::default(), 2_500);
    e.stop();
    let rec = f.recorded.lock().unwrap().clone();
    assert!(rec.len() > 48_000);
    let lag = estimate_delay(&sig[..24_000], &rec, 4_800);
    assert!(lag <= 1_920, "pipeline added {lag} samples ({} ms)", lag / 48);
    assert!(rms(&rec[48_000..]) > 0.2, "signal missing");
}

#[test]
fn disabled_engine_still_passes_audio() {
    let f = FakeFactory::new(tone(1.0));
    let cfg = EngineConfig { enabled: false, ..Default::default() };
    let e = run_for(&f, Box::new(Passthrough), cfg, 1_500);
    e.stop();
    assert!(rms(&f.recorded.lock().unwrap()[24_000..]) > 0.2);
}

#[test]
fn stalled_capture_counts_underruns_and_outputs_silence() {
    let f = FakeFactory::new(tone(1.0));
    let (e, _rx) = Engine::start(Box::new(f.clone()), Box::new(Passthrough), EngineConfig::default()).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    f.stall_capture.store(true, SeqCst);
    std::thread::sleep(Duration::from_millis(600));
    let snap = e.stats();
    e.stop();
    assert!(snap.underruns >= 1, "no underrun counted");
}

#[test]
fn slow_model_falls_back_to_passthrough_and_keeps_audio_flowing() {
    let f = FakeFactory::new(tone(1.0));
    let slow = SlowDenoiser { inner: Passthrough, delay: Duration::from_millis(15) };
    let (e, rx) = Engine::start(Box::new(f.clone()), Box::new(slow), EngineConfig::default()).unwrap();
    std::thread::sleep(Duration::from_millis(3_000));
    let snap = e.stats();
    e.stop();
    assert!(snap.passthrough || snap.overruns == 0);
    let events: Vec<_> = rx.try_iter().collect();
    assert!(events.contains(&stillwave_core::engine::EngineEvent::FellBackToPassthrough), "{events:?}");
    let rec = f.recorded.lock().unwrap().clone();
    assert!(rms(&rec[rec.len() / 2..]) > 0.1, "audio stopped flowing");
}

#[test]
fn missing_sink_is_reported_at_start() {
    let f = FakeFactory::new(tone(0.5));
    f.sink_present.store(false, SeqCst);
    let r = Engine::start(Box::new(f), Box::new(Passthrough), EngineConfig::default());
    assert!(matches!(r, Err(stillwave_core::device::DeviceError::NotFound(_))));
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p stillwave-core --test engine_pipeline` → compile error (`engine` module missing).

- [ ] **Step 3: Implement `engine.rs`**

```rust
use crate::denoiser::Denoiser;
use crate::device::*;
use crate::drift::{DriftController, DriftReader};
use crate::frame::FRAME;
use crate::guard::FallbackGuard;
use crate::mixer::Mixer;
use crate::stats::{Stats, StatsSnapshot};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    MicLost,
    MicRestored(String),
    SinkLost,
    FellBackToPassthrough,
    ModelRecovered,
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub mic: MicSelection,
    pub intensity: f32,
    pub enabled: bool,
    /// Output buffer target in 10 ms frames (the "buffer size" advanced setting).
    pub out_target_frames: usize,
}
impl Default for EngineConfig {
    fn default() -> Self {
        Self { mic: MicSelection::Default, intensity: 1.0, enabled: true, out_target_frames: 2 }
    }
}

pub(crate) struct Control {
    pub enabled: AtomicBool,
    pub intensity: AtomicU32, // f32 bits
    pub stop: AtomicBool,
    pub mic: Mutex<MicSelection>,
}

pub(crate) enum Cmd {
    CaptureLost,
    SinkLost,
    SetMic,
    Stop,
}

pub struct Engine {
    ctl: Arc<Control>,
    stats: Arc<Stats>,
    cmd_tx: Sender<Cmd>,
    proc: Option<JoinHandle<()>>,
    sup: Option<JoinHandle<()>>,
}

const RING_FRAMES: usize = 16;

impl Engine {
    pub fn start(
        factory: Box<dyn DeviceFactory>,
        denoiser: Box<dyn Denoiser>,
        cfg: EngineConfig,
    ) -> Result<(Engine, Receiver<EngineEvent>), DeviceError> {
        let ctl = Arc::new(Control {
            enabled: AtomicBool::new(cfg.enabled),
            intensity: AtomicU32::new(cfg.intensity.to_bits()),
            stop: AtomicBool::new(false),
            mic: Mutex::new(cfg.mic.clone()),
        });
        let stats = Arc::new(Stats::default());
        stats.latency_samples.store(denoiser.latency_samples() as u32, Relaxed);
        let (ev_tx, ev_rx) = channel();
        let (cmd_tx, cmd_rx) = channel();
        let (in_tx, in_rx) = channel::<HeapCons<f32>>();
        let (out_tx, out_rx) = channel::<HeapProd<f32>>();

        // The sink is mandatory: open it now so a missing VB-Cable is reported to the caller.
        let mut sink = factory.open_sink()?;
        let out_prod = start_sink(&mut *sink, &stats, cfg.out_target_frames, cmd_tx.clone())?;
        out_tx.send(out_prod).ok();

        let proc = {
            let (ctl, stats, ev_tx) = (ctl.clone(), stats.clone(), ev_tx.clone());
            std::thread::Builder::new()
                .name("stillwave-process".into())
                .spawn(move || process_loop(denoiser, ctl, stats, ev_tx, in_rx, out_rx))
                .expect("spawn process thread")
        };
        let sup = {
            let (ctl, stats, cmd_tx2) = (ctl.clone(), stats.clone(), cmd_tx.clone());
            std::thread::Builder::new()
                .name("stillwave-supervisor".into())
                .spawn(move || {
                    crate::engine::supervise(factory, sink, ctl, stats, cfg.out_target_frames, cmd_tx2, cmd_rx, ev_tx, in_tx, out_tx)
                })
                .expect("spawn supervisor thread")
        };
        Ok((Engine { ctl, stats, cmd_tx, proc: Some(proc), sup: Some(sup) }, ev_rx))
    }

    pub fn set_enabled(&self, on: bool) {
        self.ctl.enabled.store(on, Relaxed);
    }
    pub fn set_intensity(&self, v: f32) {
        self.ctl.intensity.store(v.clamp(0.0, 1.0).to_bits(), Relaxed);
    }
    pub fn set_mic(&self, sel: MicSelection) {
        *self.ctl.mic.lock().unwrap() = sel;
        let _ = self.cmd_tx.send(Cmd::SetMic);
    }
    pub fn stats(&self) -> StatsSnapshot {
        self.stats.snapshot()
    }
    pub fn stop(mut self) {
        self.ctl.stop.store(true, Relaxed);
        let _ = self.cmd_tx.send(Cmd::Stop);
        if let Some(h) = self.sup.take() {
            let _ = h.join();
        }
        if let Some(h) = self.proc.take() {
            let _ = h.join();
        }
    }
}

/// Starts the sink with a pull callback owning the output ring's consumer; returns the producer.
fn start_sink(
    sink: &mut dyn Sink,
    stats: &Arc<Stats>,
    target_frames: usize,
    cmd_tx: Sender<Cmd>,
) -> Result<HeapProd<f32>, DeviceError> {
    let rb = HeapRb::<f32>::new(FRAME * RING_FRAMES);
    let (prod, mut cons) = rb.split();
    let target = FRAME * target_frames.max(1);
    let stats = stats.clone();
    let mut reader = DriftReader::new();
    let mut ctl = DriftController::new(target);
    let mut primed = false;
    sink.start(
        Box::new(move |out: &mut [f32]| {
            let fill = cons.occupied_len();
            if !primed {
                if fill < target {
                    out.fill(0.0);
                    return;
                }
                primed = true;
            }
            let ratio = ctl.update(fill);
            let n = reader.read(&mut cons, out, ratio);
            if n < out.len() {
                out[n..].fill(0.0);
                stats.underruns.fetch_add(1, Relaxed);
                primed = false; // re-prime to avoid stutter
            }
            stats.set_output_peak(out.iter().fold(0.0f32, |m, v| m.max(v.abs())));
        }),
        Box::new(move |_e| {
            let _ = cmd_tx.send(Cmd::SinkLost);
        }),
    )?;
    Ok(prod)
}

fn process_loop(
    mut den: Box<dyn Denoiser>,
    ctl: Arc<Control>,
    stats: Arc<Stats>,
    ev: Sender<EngineEvent>,
    in_rx: Receiver<HeapCons<f32>>,
    out_rx: Receiver<HeapProd<f32>>,
) {
    let mut mixer = Mixer::new(den.latency_samples());
    let mut guard = FallbackGuard::new(8_000);
    let (mut cons, mut prod): (Option<HeapCons<f32>>, Option<HeapProd<f32>>) = (None, None);
    let (mut inb, mut wet, mut mixed) = ([0f32; FRAME], [0f32; FRAME], [0f32; FRAME]);
    let mut was_bypassing = false;
    while !ctl.stop.load(Relaxed) {
        while let Ok(c) = in_rx.try_recv() {
            cons = Some(c);
        }
        while let Ok(p) = out_rx.try_recv() {
            prod = Some(p);
        }
        let (Some(c), Some(p)) = (cons.as_mut(), prod.as_mut()) else {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        };
        if c.occupied_len() < FRAME {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        c.pop_slice(&mut inb);
        stats.set_input_peak(inb.iter().fold(0.0f32, |m, v| m.max(v.abs())));

        let enabled = ctl.enabled.load(Relaxed);
        let bypass = !enabled || guard.begin_frame();
        let mut intensity = f32::from_bits(ctl.intensity.load(Relaxed));
        if bypass {
            intensity = 0.0; // mixer still delays dry by the model latency: no jump when toggling
            wet.fill(0.0);
        } else {
            let t = Instant::now();
            if den.process(&inb, &mut wet).is_err() {
                wet.copy_from_slice(&inb);
            }
            let us = t.elapsed().as_micros().min(u32::MAX as u128) as u32;
            stats.frame_us.store(us, Relaxed);
            if guard.end_frame(us) {
                let _ = ev.send(EngineEvent::FellBackToPassthrough);
            }
        }
        let bypassing_now = guard.is_bypassing();
        if was_bypassing && !bypassing_now {
            let _ = ev.send(EngineEvent::ModelRecovered);
        }
        was_bypassing = bypassing_now;
        stats.passthrough.store(!enabled || bypassing_now, Relaxed);

        mixer.process(&inb, &wet, intensity, &mut mixed);
        if p.vacant_len() >= FRAME {
            p.push_slice(&mixed);
        } else {
            stats.overruns.fetch_add(1, Relaxed);
        }
    }
}

/// Supervisor: owns devices. Task 10 version only starts capture once and waits for Stop.
/// Task 11 replaces the body with the reconnect loop.
#[allow(clippy::too_many_arguments)]
pub(crate) fn supervise(
    factory: Box<dyn DeviceFactory>,
    mut sink: Box<dyn Sink>,
    ctl: Arc<Control>,
    _stats: Arc<Stats>,
    _target_frames: usize,
    cmd_tx: Sender<Cmd>,
    cmd_rx: Receiver<Cmd>,
    ev: Sender<EngineEvent>,
    in_tx: Sender<HeapCons<f32>>,
    _out_tx: Sender<HeapProd<f32>>,
) {
    let mut capture = open_capture(&*factory, &ctl, &in_tx, &cmd_tx);
    if capture.is_none() {
        let _ = ev.send(EngineEvent::MicLost);
    }
    while let Ok(cmd) = cmd_rx.recv() {
        if matches!(cmd, Cmd::Stop) {
            break;
        }
    }
    if let Some(c) = capture.as_mut() {
        c.stop();
    }
    sink.stop();
}

pub(crate) fn open_capture(
    factory: &dyn DeviceFactory,
    ctl: &Control,
    in_tx: &Sender<HeapCons<f32>>,
    cmd_tx: &Sender<Cmd>,
) -> Option<Box<dyn CaptureSource>> {
    let sel = ctl.mic.lock().unwrap().clone();
    let mut cap = factory.open_capture(&sel).ok()?;
    let rb = HeapRb::<f32>::new(FRAME * RING_FRAMES);
    let (mut prod, cons) = rb.split();
    let tx = cmd_tx.clone();
    cap.start(
        Box::new(move |samples: &[f32]| {
            let _ = prod.push_slice(samples); // full ring => drop (processing thread is behind)
        }),
        Box::new(move |_e| {
            let _ = tx.send(Cmd::CaptureLost);
        }),
    )
    .ok()?;
    in_tx.send(cons).ok()?;
    Some(cap)
}
```
Note on the first test's pipeline delay bound (1,920 samples = 40 ms): passthrough path has ring prefill (2 frames = 20 ms) + 10 ms capture chunking + scheduling jitter. If it fails by a few ms due to sleep granularity on Windows, call `timeBeginPeriod(1)` (via the `windows` crate) at `Engine::start` — do that rather than loosening the bound.

- [ ] **Step 4: Run tests**

Run: `cargo test -p stillwave-core --test engine_pipeline -- --test-threads=1`
Expected: 5 passed. `--test-threads=1` because the tests are real-time paced; CI should keep it. If `slow_model_falls_back...` fails on the event assertion, check the 15 ms sleep exceeds the 8 ms budget for 50 consecutive frames (≈0.75 s) — it should trip within the 3 s run.

- [ ] **Step 5: Commit**
```bash
git add -A
git commit -m "feat: live engine with ring buffers, underrun handling and passthrough fallback"
```

---

### Task 11: Supervisor — reconnect, default-device following, `set_mic`

**Files:**
- Modify: `src/engine.rs` (`supervise` body), `tests/engine_pipeline.rs` (append tests)

**Interfaces:**
- Consumes: `Cmd`, `open_capture`, `start_sink` (Task 10), `DeviceFactory::default_capture_name`.
- Produces: behaviour — on `Cmd::CaptureLost` stop the capture, emit `MicLost`, retry `open_capture` every 1 s, emit `MicRestored(name)` on success; on `Cmd::SetMic` reopen with the new selection; while `MicSelection::Default`, poll `default_capture_name()` every 1 s and reopen when it changes (emit `MicRestored(new_name)`); on `Cmd::SinkLost` emit `SinkLost` and retry `open_sink` + `start_sink` every 1 s, sending the new producer over `out_tx`.

- [ ] **Step 1: Append failing tests**

```rust
use stillwave_core::engine::EngineEvent;

fn wait_for(rx: &std::sync::mpsc::Receiver<EngineEvent>, want: impl Fn(&EngineEvent) -> bool, secs: u64) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < end {
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(100)) {
            if want(&e) {
                return true;
            }
        }
    }
    false
}

#[test]
fn mic_unplug_is_reported_and_audio_resumes_after_replug() {
    let f = FakeFactory::new(tone(1.0));
    let (e, rx) = Engine::start(Box::new(f.clone()), Box::new(Passthrough), EngineConfig::default()).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    f.mic_available.store(false, SeqCst);
    f.fail_capture.store(true, SeqCst);
    assert!(wait_for(&rx, |ev| *ev == EngineEvent::MicLost, 3), "no MicLost");
    f.mic_available.store(true, SeqCst);
    assert!(wait_for(&rx, |ev| matches!(ev, EngineEvent::MicRestored(_)), 4), "no MicRestored");
    std::thread::sleep(Duration::from_millis(800));
    let rec = f.recorded.lock().unwrap().clone();
    e.stop();
    assert!(rms(&rec[rec.len() - 9_600..]) > 0.1, "audio did not resume");
}

#[test]
fn default_device_change_is_followed() {
    let f = FakeFactory::new(tone(1.0));
    let (e, rx) = Engine::start(Box::new(f.clone()), Box::new(Passthrough), EngineConfig::default()).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let opens_before = f.capture_opens.load(SeqCst);
    *f.default_name.lock().unwrap() = "Fake Mic B".into();
    assert!(wait_for(&rx, |ev| *ev == EngineEvent::MicRestored("Fake Mic B".into()), 4));
    assert!(f.capture_opens.load(SeqCst) > opens_before);
    e.stop();
}

#[test]
fn missing_mic_at_start_is_retried() {
    let f = FakeFactory::new(tone(1.0));
    f.mic_available.store(false, SeqCst);
    let (e, rx) = Engine::start(Box::new(f.clone()), Box::new(Passthrough), EngineConfig::default()).unwrap();
    assert!(wait_for(&rx, |ev| *ev == EngineEvent::MicLost, 2));
    f.mic_available.store(true, SeqCst);
    assert!(wait_for(&rx, |ev| matches!(ev, EngineEvent::MicRestored(_)), 4));
    e.stop();
}

#[test]
fn set_mic_reopens_capture() {
    let f = FakeFactory::new(tone(1.0));
    let (e, _rx) = Engine::start(Box::new(f.clone()), Box::new(Passthrough), EngineConfig::default()).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let before = f.capture_opens.load(SeqCst);
    e.set_mic(stillwave_core::device::MicSelection::Named("Fake Mic B".into()));
    std::thread::sleep(Duration::from_millis(600));
    assert!(f.capture_opens.load(SeqCst) > before);
    e.stop();
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p stillwave-core --test engine_pipeline -- --test-threads=1`
Expected: the four new tests FAIL (no events / no reopen).

- [ ] **Step 3: Replace `supervise` in `engine.rs`**

```rust
#[allow(clippy::too_many_arguments)]
pub(crate) fn supervise(
    factory: Box<dyn DeviceFactory>,
    mut sink: Box<dyn Sink>,
    ctl: Arc<Control>,
    stats: Arc<Stats>,
    target_frames: usize,
    cmd_tx: Sender<Cmd>,
    cmd_rx: Receiver<Cmd>,
    ev: Sender<EngineEvent>,
    in_tx: Sender<HeapCons<f32>>,
    out_tx: Sender<HeapProd<f32>>,
) {
    let tick = Duration::from_secs(1);
    let mut capture: Option<Box<dyn CaptureSource>> = None;
    let mut sink_ok = true;
    let mut announced_lost = false;
    let mut last_default = factory.default_capture_name();

    // Opens (or reopens) the mic; emits MicRestored/MicLost transitions.
    let mut reopen = |capture: &mut Option<Box<dyn CaptureSource>>, announced_lost: &mut bool| {
        if let Some(mut c) = capture.take() {
            c.stop();
        }
        match open_capture(&*factory, &ctl, &in_tx, &cmd_tx) {
            Some(c) => {
                *capture = Some(c);
                if *announced_lost || true {
                    let name = match &*ctl.mic.lock().unwrap() {
                        MicSelection::Named(n) => n.clone(),
                        MicSelection::Default => factory.default_capture_name().unwrap_or_default(),
                    };
                    let _ = ev.send(EngineEvent::MicRestored(name));
                }
                *announced_lost = false;
            }
            None => {
                if !*announced_lost {
                    let _ = ev.send(EngineEvent::MicLost);
                    *announced_lost = true;
                }
            }
        }
    };

    // Initial open: do not announce "restored" on a clean start.
    match open_capture(&*factory, &ctl, &in_tx, &cmd_tx) {
        Some(c) => capture = Some(c),
        None => {
            let _ = ev.send(EngineEvent::MicLost);
            announced_lost = true;
        }
    }

    loop {
        match cmd_rx.recv_timeout(tick) {
            Ok(Cmd::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Cmd::CaptureLost) => {
                if let Some(mut c) = capture.take() {
                    c.stop();
                }
                if !announced_lost {
                    let _ = ev.send(EngineEvent::MicLost);
                    announced_lost = true;
                }
            }
            Ok(Cmd::SetMic) => reopen(&mut capture, &mut announced_lost),
            Ok(Cmd::SinkLost) => {
                sink.stop();
                sink_ok = false;
                let _ = ev.send(EngineEvent::SinkLost);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        // Periodic work (also runs after every command).
        if capture.is_none() {
            reopen(&mut capture, &mut announced_lost);
        } else if *ctl.mic.lock().unwrap() == MicSelection::Default {
            let now = factory.default_capture_name();
            if now != last_default {
                last_default = now;
                reopen(&mut capture, &mut announced_lost);
            }
        }
        if !sink_ok {
            if let Ok(mut s) = factory.open_sink() {
                if let Ok(p) = start_sink(&mut *s, &stats, target_frames, cmd_tx.clone()) {
                    let _ = out_tx.send(p);
                    sink = s;
                    sink_ok = true;
                }
            }
        }
    }
    if let Some(mut c) = capture {
        c.stop();
    }
    sink.stop();
}
```
Cleanup: remove the `|| true` and the stray `announced_lost` condition — emit `MicRestored` unconditionally inside `reopen` (the initial-open path above deliberately does not go through `reopen`). Write it as `let name = …; let _ = ev.send(EngineEvent::MicRestored(name));`.

- [ ] **Step 4: Run tests**

Run: `cargo test -p stillwave-core --test engine_pipeline -- --test-threads=1`
Expected: 9 passed. If `mic_unplug...` flakes, the cause to check is the 1 s retry tick vs the test's 4 s wait; do not shorten the tick below 500 ms.

- [ ] **Step 5: Commit**
```bash
git add -A
git commit -m "feat: engine supervisor with mic reconnect, default-device following and set_mic"
```

---

### Task 12: Real devices via cpal (WASAPI mic capture, VB-Cable sink)

**Files:**
- Create: `src/cpal_io.rs`
- Modify: core `Cargo.toml` (`cpal = "0.15"`), `src/lib.rs` (`pub mod cpal_io;`)

**Interfaces:**
- Consumes: `device::*`, `normalize::Normalizer`, `frame::SAMPLE_RATE`.
- Produces: `cpal_io::CpalFactory::new() -> CpalFactory` implementing `DeviceFactory` (sink = output device whose name contains `"CABLE Input"`; mic by `MicSelection`); `cpal_io::list_inputs() -> Vec<String>`; `cpal_io::list_outputs() -> Vec<String>`; pure helper `cpal_io::pick_by_name(names: &[String], wanted: &str) -> Option<usize>` (case-insensitive substring) with unit tests. cpal `Stream` is not `Send`, so each stream lives on its own thread.

- [ ] **Step 1: Write failing test for the pure helper**

At the bottom of `cpal_io.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_by_name_is_case_insensitive_substring() {
        let names = vec!["Speakers (Realtek)".to_string(), "CABLE Input (VB-Audio Virtual Cable)".to_string()];
        assert_eq!(pick_by_name(&names, "cable input"), Some(1));
        assert_eq!(pick_by_name(&names, "realtek"), Some(0));
        assert_eq!(pick_by_name(&names, "nothing"), None);
    }
}
```
Run: `cargo test -p stillwave-core cpal_io` → compile error.

- [ ] **Step 2: Implement `cpal_io.rs`**

```rust
use crate::device::*;
use crate::frame::SAMPLE_RATE;
use crate::normalize::Normalizer;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use std::sync::mpsc::{channel, Sender};
use std::thread::JoinHandle;

pub fn pick_by_name(names: &[String], wanted: &str) -> Option<usize> {
    let w = wanted.to_lowercase();
    names.iter().position(|n| n.to_lowercase().contains(&w))
}

pub fn list_inputs() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

pub fn list_outputs() -> Vec<String> {
    cpal::default_host()
        .output_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

/// A cpal Stream is !Send, so it is created, played and dropped on its own thread.
struct StreamThread {
    stop_tx: Option<Sender<()>>,
    handle: Option<JoinHandle<()>>,
}
impl StreamThread {
    fn spawn(build: impl FnOnce() -> Result<Stream, DeviceError> + Send + 'static) -> Result<Self, DeviceError> {
        let (ready_tx, ready_rx) = channel::<Result<(), DeviceError>>();
        let (stop_tx, stop_rx) = channel::<()>();
        let handle = std::thread::spawn(move || match build().and_then(|s| {
            s.play().map_err(|e| DeviceError::Backend(e.to_string()))?;
            Ok(s)
        }) {
            Ok(stream) => {
                let _ = ready_tx.send(Ok(()));
                let _ = stop_rx.recv(); // block until stop (or sender dropped)
                drop(stream);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        });
        ready_rx.recv().map_err(|_| DeviceError::Backend("stream thread died".into()))??;
        Ok(Self { stop_tx: Some(stop_tx), handle: Some(handle) })
    }
    fn stop(&mut self) {
        self.stop_tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub struct CpalFactory;
impl CpalFactory {
    pub fn new() -> Self {
        Self
    }
}
impl Default for CpalFactory {
    fn default() -> Self {
        Self::new()
    }
}

fn find_input(sel: &MicSelection) -> Result<Device, DeviceError> {
    let host = cpal::default_host();
    match sel {
        MicSelection::Default => host.default_input_device().ok_or(DeviceError::NotFound("default microphone".into())),
        MicSelection::Named(n) => {
            let devs: Vec<Device> = host.input_devices().map_err(|e| DeviceError::Backend(e.to_string()))?.collect();
            let names: Vec<String> = devs.iter().map(|d| d.name().unwrap_or_default()).collect();
            pick_by_name(&names, n).map(|i| devs[i].clone()).ok_or(DeviceError::NotFound(n.clone()))
        }
    }
}

fn find_sink() -> Result<Device, DeviceError> {
    let host = cpal::default_host();
    let devs: Vec<Device> = host.output_devices().map_err(|e| DeviceError::Backend(e.to_string()))?.collect();
    let names: Vec<String> = devs.iter().map(|d| d.name().unwrap_or_default()).collect();
    pick_by_name(&names, "CABLE Input")
        .map(|i| devs[i].clone())
        .ok_or(DeviceError::NotFound("CABLE Input (install VB-Cable)".into()))
}

struct CpalCapture {
    device: Device,
    th: Option<StreamThread>,
}

fn build_input<T>(
    device: &Device,
    cfg: &StreamConfig,
    mut push: PushFn,
    mut on_error: ErrorFn,
) -> Result<Stream, DeviceError>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let mut norm = Normalizer::new(cfg.sample_rate.0, cfg.channels).map_err(|e| DeviceError::Backend(e.to_string()))?;
    let mut tmp: Vec<f32> = Vec::with_capacity(4096);
    let mut out: Vec<f32> = Vec::with_capacity(4096);
    device
        .build_input_stream(
            cfg,
            move |data: &[T], _| {
                tmp.clear();
                tmp.extend(data.iter().map(|&s| f32::from_sample(s)));
                out.clear();
                norm.push(&tmp, &mut out);
                if !out.is_empty() {
                    push(&out);
                }
            },
            move |_e| on_error(DeviceError::Lost),
            None,
        )
        .map_err(|e| DeviceError::Backend(e.to_string()))
}

impl CaptureSource for CpalCapture {
    fn start(&mut self, push: PushFn, on_error: ErrorFn) -> Result<(), DeviceError> {
        let device = self.device.clone();
        self.th = Some(StreamThread::spawn(move || {
            let sc = device.default_input_config().map_err(|e| DeviceError::Backend(e.to_string()))?;
            let cfg: StreamConfig = sc.config();
            match sc.sample_format() {
                SampleFormat::F32 => build_input::<f32>(&device, &cfg, push, on_error),
                SampleFormat::I16 => build_input::<i16>(&device, &cfg, push, on_error),
                SampleFormat::I32 => build_input::<i32>(&device, &cfg, push, on_error),
                f => Err(DeviceError::Backend(format!("unsupported sample format {f:?}"))),
            }
        })?);
        Ok(())
    }
    fn stop(&mut self) {
        if let Some(mut t) = self.th.take() {
            t.stop();
        }
    }
}

struct CpalSink {
    device: Device,
    th: Option<StreamThread>,
}

impl Sink for CpalSink {
    fn start(&mut self, mut pull: PullFn, mut on_error: ErrorFn) -> Result<(), DeviceError> {
        let device = self.device.clone();
        self.th = Some(StreamThread::spawn(move || {
            // Require an f32 48 kHz config; VB-Cable offers it. Anything else is a clear error.
            let range = device
                .supported_output_configs()
                .map_err(|e| DeviceError::Backend(e.to_string()))?
                .find(|r| {
                    r.sample_format() == SampleFormat::F32
                        && r.min_sample_rate().0 <= SAMPLE_RATE
                        && r.max_sample_rate().0 >= SAMPLE_RATE
                })
                .ok_or_else(|| DeviceError::Backend("virtual cable has no f32 48 kHz output format".into()))?;
            let cfg: StreamConfig = range.with_sample_rate(cpal::SampleRate(SAMPLE_RATE)).config();
            let ch = cfg.channels as usize;
            let mut mono: Vec<f32> = Vec::new();
            device
                .build_output_stream(
                    &cfg,
                    move |data: &mut [f32], _| {
                        let frames = data.len() / ch;
                        mono.resize(frames, 0.0);
                        pull(&mut mono);
                        for (i, f) in data.chunks_exact_mut(ch).enumerate() {
                            f.fill(mono[i]);
                        }
                    },
                    move |_e| on_error(DeviceError::Lost),
                    None,
                )
                .map_err(|e| DeviceError::Backend(e.to_string()))
        })?);
        Ok(())
    }
    fn stop(&mut self) {
        if let Some(mut t) = self.th.take() {
            t.stop();
        }
    }
}

impl DeviceFactory for CpalFactory {
    fn open_capture(&self, sel: &MicSelection) -> Result<Box<dyn CaptureSource>, DeviceError> {
        Ok(Box::new(CpalCapture { device: find_input(sel)?, th: None }))
    }
    fn open_sink(&self) -> Result<Box<dyn Sink>, DeviceError> {
        Ok(Box::new(CpalSink { device: find_sink()?, th: None }))
    }
    fn default_capture_name(&self) -> Option<String> {
        cpal::default_host().default_input_device().and_then(|d| d.name().ok())
    }
}
```
Note: the sink's `pull` callback is given exactly the device's buffer size in frames, which may not be a multiple of 480 — the engine's `start_sink` callback already handles any length via `DriftReader`.

- [ ] **Step 3: Run tests and a device smoke check**

Run: `cargo test -p stillwave-core cpal_io` → 1 passed. `cargo build -p stillwave-core` compiles (adjust cpal generic bounds if the compiler complains; the semantic contract is unchanged).
Smoke (needs VB-Cable installed — https://vb-audio.com/Cable/): done via the CLI in Task 13.

- [ ] **Step 4: Commit**
```bash
git add -A
git commit -m "feat: cpal WASAPI capture and VB-Cable sink"
```

---

### Task 13: CLI `devices` and `run`, latency test, manual checklist

**Files:**
- Modify: `crates/stillwave-cli/src/main.rs`
- Create: `crates/stillwave-core/tests/latency.rs`, `docs/manual-checklist.md`

**Interfaces:**
- Consumes: `Engine`, `EngineConfig`, `EngineEvent`, `CpalFactory`, `list_inputs`, `list_outputs`, `DeepFilter`.
- Produces: `stillwave devices` (lists inputs and outputs, flags whether "CABLE Input" exists); `stillwave run [--mic <name>] [--intensity 1.0] [--post-filter 0.0] [--model deepfilter|passthrough]` — runs until Ctrl+C, prints events and a stats line once per second (`in/out level, latency ms, cpu %, underruns, passthrough`).

- [ ] **Step 1: Write the latency test**

`crates/stillwave-core/tests/latency.rs`:
```rust
use std::time::Duration;
use stillwave_core::denoiser::{deepfilter::DeepFilter, passthrough::Passthrough, Denoiser};
use stillwave_core::engine::{Engine, EngineConfig};
use stillwave_core::testutil::{estimate_delay, read_speech_fixture, FakeFactory};

fn measure(den: Box<dyn Denoiser>, sig: Vec<f32>, cfg: EngineConfig) -> usize {
    let f = FakeFactory::new(sig.clone());
    let (e, _rx) = Engine::start(Box::new(f.clone()), den, cfg).unwrap();
    std::thread::sleep(Duration::from_millis(sig.len() as u64 * 1000 / 48_000 + 1_500));
    e.stop();
    let rec = f.recorded.lock().unwrap().clone();
    // skip the first 0.5 s of silence/priming; correlate speech onset region
    estimate_delay(&sig[..sig.len().min(48_000)], &rec, 9_600)
}

#[test]
fn passthrough_click_through_engine_is_under_35ms() {
    let mut click = vec![0.0f32; 48_000];
    for s in &mut click[2_400..2_448] {
        *s = 0.8;
    }
    let lag = measure(Box::new(Passthrough), click, EngineConfig::default());
    assert!(lag as f32 / 48.0 < 35.0, "engine adds {} ms", lag as f32 / 48.0);
}

#[test]
fn deepfilter_end_to_end_is_under_50ms() {
    let sig = read_speech_fixture();
    let lag = measure(Box::new(DeepFilter::new().unwrap()), sig, EngineConfig::default());
    let ms = lag as f32 / 48.0;
    println!("end-to-end (fake devices): {ms:.1} ms");
    // Spec target. Real devices add driver buffering on top; see docs/manual-checklist.md.
    assert!(ms < 50.0, "end-to-end latency {ms:.1} ms exceeds 50 ms target");
}
```

- [ ] **Step 2: Run to see where we stand**

Run: `cargo test -p stillwave-core --test latency -- --nocapture --test-threads=1`
Expected: first test passes. The second is the spec's risk: if it fails, DO NOT relax the bound. Apply in order, re-running after each: (1) `EngineConfig { out_target_frames: 1, .. }` for the test and as the new default if stable (no underruns in a 60 s run); (2) report the measured number to the user and propose the low-latency model variant (`DeepFilterNet3_ll`) as a follow-up decision. Record the measured numbers in `docs/manual-checklist.md`.

- [ ] **Step 3: Extend the CLI**

Add to `main.rs` (new variants in `Cmd`, plus handlers):
```rust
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
```
```rust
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
                ..Default::default()
            };
            let (engine, events) = Engine::start(Box::new(CpalFactory::new()), make_denoiser(&model, post_filter)?, cfg)
                .context("starting engine (is VB-Cable installed? run `stillwave devices`)")?;
            while !quit.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_secs(1));
                for e in events.try_iter() {
                    eprintln!("event: {e:?}");
                }
                let s = engine.stats();
                eprintln!(
                    "in {:.2} out {:.2} | latency {:.0} ms | cpu {:.0}% | underruns {} | {}",
                    s.input_level, s.output_level, s.latency_ms, s.cpu_percent, s.underruns,
                    if s.passthrough { "PASSTHROUGH" } else { "denoising" }
                );
            }
            engine.stop();
        }
```
Add `ctrlc = "3"` to `crates/stillwave-cli/Cargo.toml`.

- [ ] **Step 4: Manual smoke test with VB-Cable**

Run: `cargo run --release -p stillwave-cli -- devices` → lists devices, reports VB-Cable.
Run: `cargo run --release -p stillwave-cli -- run`, then in Windows Sound settings → Recording → "CABLE Output" → Listen, or record it in Audacity. Speak with a fan/keyboard running.
Expected: the stats line prints each second; voice comes through, noise is reduced, `underruns` stays 0 and CPU% is low.

- [ ] **Step 5: Write `docs/manual-checklist.md`**

Copy the spec's manual checklist as checkbox items: real calls in Zoom, Meet, Discord (mic = "CABLE Output"); mic hot-plug (unplug/replug USB mic: expect `MicLost` then `MicRestored`, audio resumes); changing the Windows default mic while running; sleep/resume (engine keeps running or reconnects); one-hour soak (watch underruns, memory, latency drift); keyboard, fan and second-voice noise; intensity 0 / 0.5 / 1 audibly different; killing VB-Cable's device (disable it in Sound settings) → `SinkLost` and recovery. Add a "Measured" table: end-to-end latency (fake devices) from Task 13 Step 2, RTF from Task 5, soak-test results (to be filled in).

- [ ] **Step 6: Run full CI and commit**

Run: `scripts/ci.ps1` (and `cargo test --workspace -- --test-threads=1` if the real-time tests flake when parallel).
Expected: all green, regression check passes.
```bash
git add -A
git commit -m "feat: stillwave devices/run CLI, latency test and manual checklist"
```

**Phase 2 exit check:** a real call in Zoom/Meet/Discord with "CABLE Output" as the microphone, 10+ minutes, no glitches; checklist items ticked; measured end-to-end latency recorded. Then write the Phase 3 plan (Tauri tray UI, settings JSON, installer) against `Engine`'s public API.

---

## Self-Review

**Spec coverage**
- Goal / scope / Windows-only / mic-only: Tasks 1, 12, 13. Interfaces not blocking speaker path: traits in Tasks 1, 9.
- `capture` / `denoiser` / `sink` / `engine` modules: Tasks 12 (capture+sink), 4 (denoiser), 10–11 (engine). Drift correction by slight resampling: Task 8, wired in Task 10 (`start_sink`).
- Error handling — mic unplug/default change: Task 11; model too slow → passthrough: Tasks 9–10; underrun → silence + counted: Task 10.
- Latency < 50 ms: Task 13 (with documented, non-silent fallbacks).
- Model & quality plan: license check (Task 4), harness and metrics DNSMOS/PESQ/STOI (Task 6), score regression fails the build (Task 7), Krisp comparison (Task 7), fallback ladder (documented in Task 7). Per-frame latency/CPU: RTF in Task 5, `frame_us`/`cpu_percent` in Task 9.
- Testing section: denoiser unit tests on WAV (Task 4), pipeline tests with fakes incl. forced underruns/slow model/drift (Tasks 8, 10, 11), latency test (Task 13), manual checklist (Task 13).
- Build phases 1–2: covered. UI/settings/tray/installer (spec phase 3), phase 4/5: explicitly deferred to later plans; stats fields the UI needs (levels, latency, CPU, underruns) exist in `StatsSnapshot`, and `set_enabled/intensity/mic` match the UI controls. Buffer size "advanced" setting: `out_target_frames`. Post-filter strength: `set_post_filter`.
- Risks: CPU/latency measured in Task 5/13; drift in Task 8; VB-Cable licence in Global Constraints.

**Placeholder scan:** no TBD/TODO. Two steps intentionally require verification against live docs (Task 4 Step 1: `deep_filter` API names; Task 6 Step 4: `speechmos` result key) and say exactly what to adjust. `LATENCY_SAMPLES = 1920` is an initial value guarded by a measuring test.

**Type consistency:** `Denoiser`, `FRAME`, `Mixer::new(usize)/process(dry, wet, intensity, out)`, `denoise_buffer(&mut dyn Denoiser, &[f32], f32)`, `DriftReader::read(cons, out, ratio)`, `DriftController::update(fill)`, `FallbackGuard::{begin_frame, end_frame, is_bypassing}`, `Stats`/`StatsSnapshot` fields, device traits, `Engine::{start, set_enabled, set_intensity, set_mic, stats, stop}`, `EngineEvent` variants are used identically across tasks. `check_frame` is made `pub` in Task 4 (needed by `testutil`).
