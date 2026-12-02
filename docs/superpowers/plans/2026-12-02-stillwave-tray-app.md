# Stillwave Tray App (Phase 3) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Tauri system-tray app around the existing `Engine`: power toggle, mic picker, VB-Cable status, intensity slider, level meters, stats strip, settings, close-to-tray, start with Windows, and an NSIS installer.

**Architecture:** All behaviour that can be tested without a window lives in `stillwave-core` (`settings.rs`, `service.rs`) and is TDD'd with the existing fake devices. `crates/stillwave-app` is a thin Tauri 2 shell: commands call `Service`, a ticker thread emits `status` events to a plain HTML/JS/CSS frontend (no bundler, no npm runtime deps), and the tray menu mirrors the same `Service` calls. Pure UI formatting lives in `ui/format.js` and is tested with `node --test`.

**Tech Stack:** Rust, Tauri 2 (`tray-icon`, `tauri-plugin-single-instance`, `tauri-plugin-autostart`), serde/serde_json, vanilla JS, Node 24 (tests only), `tauri-cli` (installer), NSIS (downloaded by tauri-cli).

**Spec:** `docs/superpowers/specs/2026-12-01-noise-cancelling-app-design.md` (section "UI and settings", build phase 3). Builds on `docs/superpowers/plans/2026-12-01-stillwave-core-engine.md`.

## Global Constraints

- Windows 11 only; no network calls, no telemetry; settings in a local JSON file.
- "Closing the window keeps the engine running in the tray."
- Main window (single screen): power toggle (off = passthrough); microphone picker; virtual-device status with install guidance if VB-Cable is missing and a hint to set the call app's mic to "CABLE Output"; intensity slider (wet/dry mix and post-filter strength); live input vs. cleaned level meter; stats strip (latency ms, CPU %, underruns).
- Tray menu: toggle, mic selection, open window, quit.
- Settings drawer: start with Windows, remember last mic and intensity, model variant (one in v1), buffer size under "advanced".
- Engine API is frozen except for the one addition in Task 1: `Engine::start(factory, denoiser, cfg) -> Result<(Engine, Receiver<EngineEvent>), DeviceError>`, `set_enabled`, `set_intensity`, `set_mic`, `stats`, `stop`.
- Real-time tests run with `--test-threads=1`. Commit trailer: `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`.
- VB-Cable is not redistributable: the installer must NOT bundle it; the app only links to its download page.

## File Structure

- Modify `crates/stillwave-core/src/engine.rs`: runtime post-filter (`EngineConfig.post_filter`, `Control.post_filter`, `Engine::set_post_filter`).
- Modify `crates/stillwave-core/src/testutil.rs`: `BetaProbe` denoiser.
- Create `crates/stillwave-core/src/settings.rs`: `Settings`, load/save, `post_filter_for`.
- Create `crates/stillwave-core/src/service.rs`: `Service`, `ServiceDeps`, `Status`.
- Modify `crates/stillwave-core/Cargo.toml`, `src/lib.rs`: serde deps, module exports.
- Modify `crates/stillwave-cli/src/main.rs`: pass `post_filter` through `EngineConfig`.
- Create `crates/stillwave-app/` : `Cargo.toml`, `build.rs`, `tauri.conf.json`, `capabilities/default.json`, `icons/` (generated), `src/main.rs`, `ui/{index.html,style.css,app.js,format.js,format.test.js}`.
- Modify `Cargo.toml` (workspace member), `scripts/ci.ps1`, `docs/manual-checklist.md`.
- Create `scripts/make_icon.py`.

---

### Task 1: Runtime post-filter on the engine

The slider drives both mix and post-filter strength, but today the post-filter is only set on the denoiser before the engine starts.

**Files:**
- Modify: `crates/stillwave-core/src/engine.rs` (EngineConfig, Control, Engine, process_loop)
- Modify: `crates/stillwave-core/src/testutil.rs`
- Modify: `crates/stillwave-cli/src/main.rs:100-104`
- Test: `crates/stillwave-core/tests/engine_pipeline.rs`

**Interfaces:**
- Produces: `EngineConfig.post_filter: f32` (default 0.0), `Engine::set_post_filter(&self, beta: f32)` (clamped 0.0..=1.0), `testutil::BetaProbe { pub beta: Arc<AtomicU32> }` (f32 bits of the last beta received, initial `u32::MAX`).

- [ ] **Step 1: Write the failing test** (append to `tests/engine_pipeline.rs`; reuse that file's existing imports, add the ones missing)

```rust
#[test]
fn post_filter_changes_reach_the_denoiser_while_running() {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    use std::sync::Arc;
    use stillwave_core::testutil::{read_speech_fixture, BetaProbe, FakeFactory};
    let beta = Arc::new(AtomicU32::new(u32::MAX));
    let probe = BetaProbe { beta: beta.clone() };
    let cfg = stillwave_core::engine::EngineConfig { post_filter: 0.01, ..Default::default() };
    let (engine, _ev) = stillwave_core::engine::Engine::start(
        Box::new(FakeFactory::new(read_speech_fixture())),
        Box::new(probe),
        cfg,
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert_eq!(f32::from_bits(beta.load(SeqCst)), 0.01, "initial value applied");
    engine.set_post_filter(0.04);
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert_eq!(f32::from_bits(beta.load(SeqCst)), 0.04, "runtime change applied");
    engine.stop();
}
```

- [ ] **Step 2: Run it, expect a compile failure**

Run: `cargo test -p stillwave-core --test engine_pipeline post_filter -- --test-threads=1`
Expected: FAIL, `BetaProbe` / `post_filter` / `set_post_filter` not found.

- [ ] **Step 3: Implement**

In `testutil.rs` (after `DelayDenoiser`):

```rust
/// Zero-latency passthrough that records the last post-filter beta it was given.
pub struct BetaProbe {
    pub beta: Arc<AtomicU32>,
}
impl Denoiser for BetaProbe {
    fn process(&mut self, input: &[f32], output: &mut [f32]) -> Result<(), DenoiseError> {
        check_frame(input, output)?;
        output.copy_from_slice(input);
        Ok(())
    }
    fn latency_samples(&self) -> usize {
        0
    }
    fn set_post_filter(&mut self, beta: f32) {
        self.beta.store(beta.to_bits(), std::sync::atomic::Ordering::SeqCst);
    }
}
```
and add `AtomicU32` to the existing `use std::sync::atomic::{...}` line in that file.

In `engine.rs`:
- `EngineConfig`: add `pub post_filter: f32,`; default `post_filter: 0.0`.
- `Control`: add `pub post_filter: AtomicU32, // f32 bits`; in `Engine::start` initialise `post_filter: AtomicU32::new(cfg.post_filter.to_bits()),`.
- `impl Engine`: add

```rust
    pub fn set_post_filter(&self, beta: f32) {
        self.ctl.post_filter.store(beta.clamp(0.0, 1.0).to_bits(), Relaxed);
    }
```
- `process_loop`: before the loop add `let mut applied_pf = u32::MAX; // NaN bit pattern: forces the first apply`; inside the loop, right before `let enabled = ...`:

```rust
        let pf = ctl.post_filter.load(Relaxed);
        if pf != applied_pf {
            den.set_post_filter(f32::from_bits(pf));
            applied_pf = pf;
        }
```
Fix any other `EngineConfig { .. }` struct literals that do not use `..Default::default()` (the compiler lists them).

In `crates/stillwave-cli/src/main.rs`, in `Cmd::Run`, change the config to `EngineConfig { mic: ..., intensity, post_filter, ..Default::default() }` (the CLI value now flows through the engine, which would otherwise reset it to 0.0 on the first frame).

- [ ] **Step 4: Run tests**

Run: `cargo test -p stillwave-core --test engine_pipeline -- --test-threads=1`
Expected: all pass including the new one.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat: runtime post-filter control on the engine

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

---

### Task 2: Settings (JSON file, tolerant load)

**Files:**
- Create: `crates/stillwave-core/src/settings.rs`
- Modify: `crates/stillwave-core/Cargo.toml` (add `serde = { version = "1", features = ["derive"] }`, `serde_json = "1"`), `crates/stillwave-core/src/lib.rs` (add `pub mod settings;`)

**Interfaces:**
- Produces:
  - `Settings { enabled: bool, mic: Option<String>, intensity: f32, start_with_windows: bool, out_target_frames: usize }` (`Serialize, Deserialize, Clone, Debug, PartialEq`, `#[serde(default)]`); `Default` = `{ true, None, 1.0, false, 2 }`.
  - `Settings::load(path: &Path) -> Settings` (missing or corrupt file gives defaults; result is sanitized), `Settings::save(&self, path: &Path) -> std::io::Result<()>` (creates parent dir, writes `*.tmp` then renames), `Settings::sanitized(self) -> Settings` (intensity clamped to 0..=1, NaN becomes 1.0; `out_target_frames` clamped to 1..=6).
  - `post_filter_for(intensity: f32) -> f32` = `0.05 * intensity.clamp(0.0, 1.0)` (one slider drives mix and post-filter; the 0.05 ceiling is a tuning knob for Phase 4).

- [ ] **Step 1: Write the failing tests** (bottom of `settings.rs`)

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("stillwave-{}-{name}", std::process::id()))
    }

    #[test]
    fn missing_file_gives_defaults() {
        assert_eq!(Settings::load(&tmp("missing.json")), Settings::default());
    }

    #[test]
    fn corrupt_file_gives_defaults() {
        let p = tmp("corrupt.json");
        std::fs::write(&p, "{ not json").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
    }

    #[test]
    fn roundtrip_and_creates_parent_dir() {
        let p = tmp("dir").join("nested").join("s.json");
        let s = Settings { enabled: false, mic: Some("USB Mic".into()), intensity: 0.4, start_with_windows: true, out_target_frames: 3 };
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        std::fs::remove_dir_all(tmp("dir")).ok();
    }

    #[test]
    fn partial_file_fills_defaults() {
        let p = tmp("partial.json");
        std::fs::write(&p, r#"{"intensity":0.25}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.intensity, 0.25);
        assert!(s.enabled);
        assert_eq!(s.out_target_frames, 2);
    }

    #[test]
    fn out_of_range_values_are_sanitized() {
        let s = Settings { intensity: 7.0, out_target_frames: 99, ..Default::default() }.sanitized();
        assert_eq!((s.intensity, s.out_target_frames), (1.0, 6));
        let s = Settings { intensity: f32::NAN, out_target_frames: 0, ..Default::default() }.sanitized();
        assert_eq!((s.intensity, s.out_target_frames), (1.0, 1));
    }

    #[test]
    fn post_filter_follows_intensity() {
        assert_eq!(post_filter_for(0.0), 0.0);
        assert!((post_filter_for(1.0) - 0.05).abs() < 1e-6);
        assert!((post_filter_for(5.0) - 0.05).abs() < 1e-6);
    }
}
```

- [ ] **Step 2: Run, expect failure**

Run: `cargo test -p stillwave-core --lib settings`
Expected: FAIL (module empty / items missing).

- [ ] **Step 3: Implement** (top of `settings.rs`)

```rust
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// `None` = follow the Windows default microphone.
    pub mic: Option<String>,
    pub intensity: f32,
    pub start_with_windows: bool,
    /// Output buffer in 10 ms frames ("advanced"); applied at next start.
    pub out_target_frames: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: true, mic: None, intensity: 1.0, start_with_windows: false, out_target_frames: 2 }
    }
}

impl Settings {
    pub fn sanitized(mut self) -> Self {
        self.intensity = if self.intensity.is_nan() { 1.0 } else { self.intensity.clamp(0.0, 1.0) };
        self.out_target_frames = self.out_target_frames.clamp(1, 6);
        self
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
            .unwrap_or_default()
            .sanitized()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(&tmp, path)
    }
}

/// One slider drives both wet/dry mix and post-filter strength.
pub fn post_filter_for(intensity: f32) -> f32 {
    0.05 * intensity.clamp(0.0, 1.0)
}
```

- [ ] **Step 4: Run tests**

Run: `cargo test -p stillwave-core --lib settings`
Expected: 6 pass.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat: settings JSON with tolerant load and intensity-to-post-filter mapping

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

---

### Task 3: Service (controller the UI and tray both call)

**Files:**
- Create: `crates/stillwave-core/src/service.rs`
- Modify: `crates/stillwave-core/src/lib.rs` (add `pub mod service;`)

**Interfaces:**
- Consumes: `Engine`, `EngineConfig`, `EngineEvent`, `Settings`, `post_filter_for`, `DeviceFactory`, `Denoiser`, `DenoiseError`, `MicSelection`, `testutil::{FakeFactory, DelayDenoiser}` (tests).
- Produces:
  - `ServiceDeps { factory: Box<dyn Fn() -> Box<dyn DeviceFactory> + Send>, denoiser: Box<dyn Fn() -> Result<Box<dyn Denoiser>, DenoiseError> + Send>, list_mics: Box<dyn Fn() -> Vec<String> + Send>, cable_present: Box<dyn Fn() -> bool + Send> }`
  - `Service::new(deps, settings_path: Option<PathBuf>) -> Service`; `start(&mut self) -> bool` (also the "check again" action; false sets `status().error`); `status(&mut self) -> Status`; `set_enabled(&mut self, bool)`; `set_intensity(&mut self, f32)`; `set_mic(&mut self, Option<String>)`; `set_start_with_windows(&mut self, bool)`; `set_buffer_frames(&mut self, usize)`; `list_mics(&self) -> Vec<String>`; `settings(&self) -> &Settings`; `stop(&mut self)`.
  - `Status` (`Serialize, Clone, Debug, PartialEq`): `running, enabled, mic: Option<String>, intensity, passthrough, input_level, output_level, latency_ms, cpu_percent, underruns, cable_present, start_with_windows, buffer_frames: usize, error: Option<String>, last_event: Option<String>`.

- [ ] **Step 1: Write the failing tests** (bottom of `service.rs`)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{read_speech_fixture, DelayDenoiser, FakeFactory};
    use std::sync::atomic::Ordering::SeqCst;

    fn deps(f: &FakeFactory) -> ServiceDeps {
        let (f1, f2) = (f.clone(), f.clone());
        ServiceDeps {
            factory: Box::new(move || Box::new(f1.clone())),
            denoiser: Box::new(|| Ok(Box::new(DelayDenoiser::new(0)) as Box<dyn Denoiser>)),
            list_mics: Box::new(|| vec!["Fake Mic A".into(), "Fake Mic B".into()]),
            cable_present: Box::new(move || f2.sink_present.load(SeqCst)),
        }
    }

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("stillwave-svc-{}-{name}", std::process::id()))
    }

    #[test]
    fn starts_and_reports_running() {
        let f = FakeFactory::new(read_speech_fixture());
        let mut s = Service::new(deps(&f), None);
        assert!(s.start());
        let st = s.status();
        assert!(st.running && st.enabled && st.cable_present && st.error.is_none());
        assert_eq!(st.intensity, 1.0);
        s.stop();
        assert!(!s.status().running);
    }

    #[test]
    fn missing_cable_is_an_error_not_a_crash_and_retry_recovers() {
        let f = FakeFactory::new(read_speech_fixture());
        f.sink_present.store(false, SeqCst);
        let mut s = Service::new(deps(&f), None);
        assert!(!s.start());
        let st = s.status();
        assert!(!st.running && !st.cable_present);
        assert!(st.error.unwrap().contains("VB-Cable"));
        f.sink_present.store(true, SeqCst);
        assert!(s.start());
        let st = s.status();
        assert!(st.running && st.error.is_none());
        s.stop();
    }

    #[test]
    fn changes_are_persisted_and_restored() {
        let p = tmp("persist.json");
        std::fs::remove_file(&p).ok();
        let f = FakeFactory::new(read_speech_fixture());
        let mut s = Service::new(deps(&f), Some(p.clone()));
        s.start();
        s.set_intensity(0.3);
        s.set_enabled(false);
        s.set_mic(Some("Fake Mic B".into()));
        s.set_start_with_windows(true);
        s.set_buffer_frames(4);
        s.stop();
        let mut s2 = Service::new(deps(&f), Some(p.clone()));
        let st = s2.status();
        assert_eq!(
            (st.intensity, st.enabled, st.mic.as_deref(), st.start_with_windows, st.buffer_frames),
            (0.3, false, Some("Fake Mic B"), true, 4)
        );
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn events_surface_as_last_event() {
        let f = FakeFactory::new(read_speech_fixture());
        let mut s = Service::new(deps(&f), None);
        s.start();
        f.mic_available.store(false, SeqCst);
        f.fail_capture.store(true, SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert_eq!(s.status().last_event.as_deref(), Some("Microphone disconnected"));
        s.stop();
    }

    #[test]
    fn model_load_failure_is_reported() {
        let f = FakeFactory::new(read_speech_fixture());
        let mut d = deps(&f);
        d.denoiser = Box::new(|| Err(DenoiseError::Model("boom".into())));
        let mut s = Service::new(d, None);
        assert!(!s.start());
        assert!(s.status().error.unwrap().contains("noise model"));
    }
}
```

- [ ] **Step 2: Run, expect failure**

Run: `cargo test -p stillwave-core --lib service -- --test-threads=1`
Expected: FAIL (items missing).

- [ ] **Step 3: Implement** (top of `service.rs`)

```rust
use crate::denoiser::{DenoiseError, Denoiser};
use crate::device::{DeviceFactory, MicSelection};
use crate::engine::{Engine, EngineConfig, EngineEvent};
use crate::settings::{post_filter_for, Settings};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

pub struct ServiceDeps {
    pub factory: Box<dyn Fn() -> Box<dyn DeviceFactory> + Send>,
    pub denoiser: Box<dyn Fn() -> Result<Box<dyn Denoiser>, DenoiseError> + Send>,
    pub list_mics: Box<dyn Fn() -> Vec<String> + Send>,
    pub cable_present: Box<dyn Fn() -> bool + Send>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub running: bool,
    pub enabled: bool,
    pub mic: Option<String>,
    pub intensity: f32,
    pub passthrough: bool,
    pub input_level: f32,
    pub output_level: f32,
    pub latency_ms: f32,
    pub cpu_percent: f32,
    pub underruns: u64,
    pub cable_present: bool,
    pub start_with_windows: bool,
    pub buffer_frames: usize,
    pub error: Option<String>,
    pub last_event: Option<String>,
}

pub struct Service {
    deps: ServiceDeps,
    settings: Settings,
    path: Option<PathBuf>,
    engine: Option<Engine>,
    events: Option<Receiver<EngineEvent>>,
    error: Option<String>,
    last_event: Option<String>,
}

fn mic_sel(m: &Option<String>) -> MicSelection {
    m.clone().map(MicSelection::Named).unwrap_or(MicSelection::Default)
}

fn describe(e: &EngineEvent) -> String {
    match e {
        EngineEvent::MicLost => "Microphone disconnected".into(),
        EngineEvent::MicRestored(n) => format!("Using microphone: {n}"),
        EngineEvent::SinkLost => "Virtual microphone lost".into(),
        EngineEvent::FellBackToPassthrough => "Too slow for noise removal: passing audio through".into(),
        EngineEvent::ModelRecovered => "Noise removal restored".into(),
    }
}

impl Service {
    pub fn new(deps: ServiceDeps, path: Option<PathBuf>) -> Self {
        let settings = path.as_deref().map(Settings::load).unwrap_or_default();
        Self { deps, settings, path, engine: None, events: None, error: None, last_event: None }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn list_mics(&self) -> Vec<String> {
        (self.deps.list_mics)()
    }

    fn save(&self) {
        if let Some(p) = &self.path {
            if let Err(e) = self.settings.save(p) {
                eprintln!("could not save settings: {e}");
            }
        }
    }

    /// Start the engine (or retry after a failure). Returns whether it is running.
    pub fn start(&mut self) -> bool {
        if self.engine.is_some() {
            return true;
        }
        let den = match (self.deps.denoiser)() {
            Ok(d) => d,
            Err(e) => {
                self.error = Some(format!("Could not load the noise model: {e}"));
                return false;
            }
        };
        let cfg = EngineConfig {
            mic: mic_sel(&self.settings.mic),
            intensity: self.settings.intensity,
            enabled: self.settings.enabled,
            out_target_frames: self.settings.out_target_frames,
            post_filter: post_filter_for(self.settings.intensity),
        };
        match Engine::start((self.deps.factory)(), den, cfg) {
            Ok((engine, rx)) => {
                self.engine = Some(engine);
                self.events = Some(rx);
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(format!(
                    "Virtual microphone unavailable ({e}). Install VB-Cable (vb-audio.com/Cable) and reboot."
                ));
                false
            }
        }
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.settings.enabled = on;
        if let Some(e) = &self.engine {
            e.set_enabled(on);
        }
        self.save();
    }

    pub fn set_intensity(&mut self, v: f32) {
        self.settings.intensity = v;
        self.settings = std::mem::take(&mut self.settings).sanitized();
        if let Some(e) = &self.engine {
            e.set_intensity(self.settings.intensity);
            e.set_post_filter(post_filter_for(self.settings.intensity));
        }
        self.save();
    }

    pub fn set_mic(&mut self, name: Option<String>) {
        self.settings.mic = name;
        if let Some(e) = &self.engine {
            e.set_mic(mic_sel(&self.settings.mic));
        }
        self.save();
    }

    pub fn set_start_with_windows(&mut self, on: bool) {
        self.settings.start_with_windows = on;
        self.save();
    }

    /// Takes effect at next start.
    pub fn set_buffer_frames(&mut self, n: usize) {
        self.settings.out_target_frames = n;
        self.settings = std::mem::take(&mut self.settings).sanitized();
        self.save();
    }

    pub fn status(&mut self) -> Status {
        let drained: Vec<EngineEvent> = self.events.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        if let Some(e) = drained.last() {
            self.last_event = Some(describe(e));
        }
        let s = self.engine.as_ref().map(|e| e.stats());
        Status {
            running: self.engine.is_some(),
            enabled: self.settings.enabled,
            mic: self.settings.mic.clone(),
            intensity: self.settings.intensity,
            passthrough: s.as_ref().map(|s| s.passthrough).unwrap_or(false),
            input_level: s.as_ref().map(|s| s.input_level).unwrap_or(0.0),
            output_level: s.as_ref().map(|s| s.output_level).unwrap_or(0.0),
            latency_ms: s.as_ref().map(|s| s.latency_ms).unwrap_or(0.0),
            cpu_percent: s.as_ref().map(|s| s.cpu_percent).unwrap_or(0.0),
            underruns: s.as_ref().map(|s| s.underruns).unwrap_or(0),
            cable_present: (self.deps.cable_present)(),
            start_with_windows: self.settings.start_with_windows,
            buffer_frames: self.settings.out_target_frames,
            error: self.error.clone(),
            last_event: self.last_event.clone(),
        }
    }

    pub fn stop(&mut self) {
        if let Some(e) = self.engine.take() {
            e.stop();
        }
        self.events = None;
    }
}
```
`Settings` needs `impl Default` (done in Task 2), which `mem::take` uses.

- [ ] **Step 4: Run tests**

Run: `cargo test -p stillwave-core --lib service -- --test-threads=1`
Expected: 5 pass. If `events_surface_as_last_event` is flaky, lengthen its sleep to 2.5 s rather than weakening the assertion (the supervisor ticks every 1 s).

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat: Service controller with persisted settings and UI status

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

---

### Task 4: Tauri shell: commands, tray, close-to-tray, single instance

This is the one task where exact crate APIs may differ slightly from the code below (Tauri 2.x minor versions). Treat the compiler as the authority: keep the structure and behaviour, adapt call signatures.

**Files:**
- Create: `crates/stillwave-app/Cargo.toml`, `build.rs`, `tauri.conf.json`, `capabilities/default.json`, `src/main.rs`, `ui/index.html` (one-line placeholder for now: `<!doctype html><title>Stillwave</title>`)
- Modify: `Cargo.toml` (workspace members add `"crates/stillwave-app"`)

**Interfaces:**
- Consumes: everything produced by Tasks 1–3, `cpal_io::{CpalFactory, list_inputs, list_outputs}`, `denoiser::deepfilter::DeepFilter`.
- Produces (Tauri commands, called from JS via `window.__TAURI__.core.invoke`): `get_status() -> Status`, `list_mics() -> Vec<String>`, `set_enabled(on: bool) -> Status`, `set_intensity(value: f32) -> Status`, `set_mic(name: Option<String>) -> Status`, `retry_start() -> Status` (async), `set_start_with_windows(on: bool) -> Status`, `set_buffer_frames(frames: usize) -> Status`. Event `"status"` (payload `Status`) emitted every 100 ms to all windows.

- [ ] **Step 1: Scaffold the crate**

`crates/stillwave-app/Cargo.toml`:

```toml
[package]
name = "stillwave-app"
version = "0.1.0"
edition = "2021"

[dependencies]
stillwave-core = { path = "../stillwave-core", default-features = false }
tauri = { version = "2", features = ["tray-icon"] }
tauri-plugin-single-instance = "2"
tauri-plugin-autostart = "2"

[build-dependencies]
tauri-build = "2"

[features]
default = ["model-standard"]
model-standard = ["stillwave-core/model-standard"]
model-ll = ["stillwave-core/model-ll"]
```

`build.rs`: `fn main() { tauri_build::build() }`

`tauri.conf.json`:

```json
{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "Stillwave",
  "version": "0.1.0",
  "identifier": "dev.stillwave.app",
  "build": { "frontendDist": "ui" },
  "app": {
    "withGlobalTauri": true,
    "security": { "csp": null },
    "windows": [
      { "label": "main", "title": "Stillwave", "width": 420, "height": 680, "resizable": false, "visible": false }
    ]
  },
  "bundle": {
    "active": true,
    "targets": ["nsis"],
    "icon": ["icons/32x32.png", "icons/128x128.png", "icons/icon.ico"]
  }
}
```

`capabilities/default.json`:

```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "default",
  "windows": ["main"],
  "permissions": ["core:default"]
}
```

The `icons/` files do not exist yet: do Task 6 Step 1 first if `tauri-build` complains, or create a temporary icon with `cargo tauri icon` once Task 6's PNG exists. (Order tip: run Task 6 Step 1 before this task's build step.)

- [ ] **Step 2: Write `src/main.rs`**

```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Mutex;
use std::time::Duration;
use stillwave_core::cpal_io::{list_inputs, list_outputs, CpalFactory};
use stillwave_core::denoiser::{deepfilter::DeepFilter, Denoiser};
use stillwave_core::service::{Service, ServiceDeps, Status};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

struct AppState(Mutex<Service>);

fn svc<'a>(s: &'a State<'_, AppState>) -> std::sync::MutexGuard<'a, Service> {
    s.0.lock().unwrap_or_else(|e| e.into_inner())
}

#[tauri::command]
fn get_status(s: State<AppState>) -> Status {
    svc(&s).status()
}
#[tauri::command]
fn list_mics(s: State<AppState>) -> Vec<String> {
    svc(&s).list_mics()
}
#[tauri::command]
fn set_enabled(app: AppHandle, s: State<AppState>, on: bool) -> Status {
    let mut g = svc(&s);
    g.set_enabled(on);
    let st = g.status();
    drop(g);
    refresh_tray(&app);
    st
}
#[tauri::command]
fn set_intensity(s: State<AppState>, value: f32) -> Status {
    let mut g = svc(&s);
    g.set_intensity(value);
    g.status()
}
#[tauri::command]
fn set_mic(app: AppHandle, s: State<AppState>, name: Option<String>) -> Status {
    let mut g = svc(&s);
    g.set_mic(name);
    let st = g.status();
    drop(g);
    refresh_tray(&app);
    st
}
#[tauri::command]
async fn retry_start(s: State<'_, AppState>) -> Result<Status, String> {
    let mut g = svc(&s);
    g.start();
    Ok(g.status())
}
#[tauri::command]
fn set_start_with_windows(app: AppHandle, s: State<AppState>, on: bool) -> Status {
    let al = app.autolaunch();
    let _ = if on { al.enable() } else { al.disable() };
    let mut g = svc(&s);
    g.set_start_with_windows(on);
    g.status()
}
#[tauri::command]
fn set_buffer_frames(s: State<AppState>, frames: usize) -> Status {
    let mut g = svc(&s);
    g.set_buffer_frames(frames);
    g.status()
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let (st, mics) = {
        let mut g = svc(&state);
        (g.status(), g.list_mics())
    };
    let toggle = CheckMenuItem::with_id(app, "toggle", "Noise cancelling on", true, st.enabled, None::<&str>)?;
    let mic_menu = Submenu::with_id(app, "mics", "Microphone", true)?;
    mic_menu.append(&CheckMenuItem::with_id(app, "mic:", "System default", true, st.mic.is_none(), None::<&str>)?)?;
    for m in &mics {
        mic_menu.append(&CheckMenuItem::with_id(
            app,
            format!("mic:{m}"),
            m,
            true,
            st.mic.as_deref() == Some(m.as_str()),
            None::<&str>,
        )?)?;
    }
    let open = MenuItem::with_id(app, "open", "Open Stillwave", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    Menu::with_items(app, &[&toggle, &mic_menu, &PredefinedMenuItem::separator(app)?, &open, &quit])
}

fn refresh_tray(app: &AppHandle) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), build_menu(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn on_menu(app: &AppHandle, id: &str) {
    let state = app.state::<AppState>();
    match id {
        "toggle" => {
            let mut g = svc(&state);
            let on = !g.settings().enabled;
            g.set_enabled(on);
        }
        "open" => show_main(app),
        "quit" => app.exit(0),
        _ => {
            if let Some(name) = id.strip_prefix("mic:") {
                svc(&state).set_mic(if name.is_empty() { None } else { Some(name.to_string()) });
            }
        }
    }
    refresh_tray(app);
}

fn make_service() -> Service {
    Service::new(
        ServiceDeps {
            factory: Box::new(|| Box::new(CpalFactory::new())),
            denoiser: Box::new(|| DeepFilter::new().map(|d| Box::new(d) as Box<dyn Denoiser>)),
            list_mics: Box::new(list_inputs),
            cable_present: Box::new(|| list_outputs().iter().any(|n| n.to_lowercase().contains("cable input"))),
        },
        None, // real path is set in setup() once the app config dir is known
    )
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close(); // keep the engine running in the tray
                let _ = w.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status, list_mics, set_enabled, set_intensity, set_mic, retry_start,
            set_start_with_windows, set_buffer_frames
        ])
        .setup(|app| {
            let path = app.path().app_config_dir()?.join("settings.json");
            let mut svc_inst = Service::new(make_service_deps(), Some(path));
            svc_inst.start(); // a failure is surfaced in the UI, not fatal
            let want_autostart = svc_inst.settings().start_with_windows;
            let al = app.autolaunch();
            let _ = if want_autostart { al.enable() } else { al.disable() };
            app.manage(AppState(Mutex::new(svc_inst)));

            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().cloned().expect("window icon"))
                .tooltip("Stillwave")
                .menu(&build_menu(app.handle())?)
                .on_menu_event(|app, ev| on_menu(app, ev.id().as_ref()))
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;

            if !std::env::args().any(|a| a == "--minimized") {
                show_main(app.handle());
            }

            // 10 Hz status feed; tray menu re-synced every 3 s (mic hot-plug, external changes).
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut tick = 0u32;
                loop {
                    std::thread::sleep(Duration::from_millis(100));
                    let st = svc(&handle.state::<AppState>()).status();
                    let _ = handle.emit("status", st);
                    tick += 1;
                    if tick % 30 == 0 {
                        refresh_tray(&handle);
                    }
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error building Stillwave");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            svc(&handle.state::<AppState>()).stop();
        }
    });
}
```

Replace the stray `make_service()` with a `make_service_deps() -> ServiceDeps` that returns just the `ServiceDeps { .. }` literal above (the `Service::new` call moves into `setup`, where the settings path is known). Delete the unused `make_service` function.

- [ ] **Step 3: Build**

Run: `cargo build -p stillwave-app`
Expected: compiles. Fix any Tauri API drift the compiler reports (menu builders, `tray_by_id`, `autolaunch`), keeping behaviour identical.

- [ ] **Step 4: Smoke test**

Run: `cargo run -p stillwave-app`
Expected: the tray icon appears; the window opens blank (placeholder page); right-click tray shows toggle / Microphone submenu / Open / Quit; closing the window leaves the tray icon; launching a second copy focuses the first; Quit exits and the process ends (check Task Manager). If VB-Cable is absent the app still starts.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "feat: Tauri tray shell with commands, status feed, close-to-tray, single instance

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

---

### Task 5: Main window UI (single screen)

**Files:**
- Create: `crates/stillwave-app/ui/format.js`, `format.test.js`, `index.html`, `style.css`, `app.js`

**Interfaces:**
- Consumes: Tauri commands/event from Task 4 (`window.__TAURI__.core.invoke`, `window.__TAURI__.event.listen`), `Status` fields.
- Produces (`format.js`, also `module.exports` for Node): `meterPercent(level) -> 0..100` (peak, mapped over -60..0 dBFS, silence = 0), `statLine(status) -> {latency, cpu, underruns}` strings, `banner(status) -> {kind: "error"|"warn"|"ok", text} | null`.

- [ ] **Step 1: Write the failing test** `format.test.js`

```js
const test = require("node:test");
const assert = require("node:assert");
const { meterPercent, statLine, banner } = require("./format.js");

test("meterPercent maps -60..0 dBFS to 0..100", () => {
  assert.strictEqual(meterPercent(0), 0);
  assert.strictEqual(meterPercent(1), 100);
  assert.strictEqual(Math.round(meterPercent(0.1)), 67); // -20 dB
  assert.strictEqual(meterPercent(5), 100);
  assert.strictEqual(meterPercent(NaN), 0);
});

test("statLine formats numbers", () => {
  const s = statLine({ latency_ms: 29.8, cpu_percent: 4.26, underruns: 3 });
  assert.deepStrictEqual(s, { latency: "30 ms", cpu: "4%", underruns: "3" });
});

test("banner priority: error, then missing cable, then passthrough, then event", () => {
  const base = { running: true, cable_present: true, enabled: true, passthrough: false, error: null, last_event: null };
  assert.strictEqual(banner(base), null);
  assert.strictEqual(banner({ ...base, error: "x" }).kind, "error");
  const nc = banner({ ...base, cable_present: false });
  assert.strictEqual(nc.kind, "error");
  assert.match(nc.text, /VB-Cable/);
  assert.strictEqual(banner({ ...base, passthrough: true, enabled: false }), null); // user turned it off: not a warning
  assert.strictEqual(banner({ ...base, passthrough: true }).kind, "warn");
  assert.strictEqual(banner({ ...base, last_event: "Microphone disconnected" }).kind, "warn");
});
```

- [ ] **Step 2: Run, expect failure**

Run: `node --test crates/stillwave-app/ui/format.test.js`
Expected: FAIL (cannot find module).

- [ ] **Step 3: Implement `format.js`**

```js
(function (root) {
  function meterPercent(level) {
    if (!(level > 0)) return 0;
    const db = 20 * Math.log10(level);
    return Math.max(0, Math.min(100, ((db + 60) / 60) * 100));
  }
  function statLine(s) {
    return {
      latency: Math.round(s.latency_ms) + " ms",
      cpu: Math.round(s.cpu_percent) + "%",
      underruns: String(s.underruns),
    };
  }
  function banner(s) {
    if (s.error) return { kind: "error", text: s.error };
    if (!s.cable_present)
      return {
        kind: "error",
        text: "VB-Cable is not installed. Install it from vb-audio.com/Cable and reboot, then press Check again.",
      };
    if (s.running && s.enabled && s.passthrough)
      return { kind: "warn", text: "Noise removal is paused: the computer cannot keep up, audio passes through." };
    if (s.last_event) return { kind: "warn", text: s.last_event };
    return null;
  }
  const api = { meterPercent, statLine, banner };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else root.Format = api;
})(typeof window !== "undefined" ? window : globalThis);
```

- [ ] **Step 4: Run tests**

Run: `node --test crates/stillwave-app/ui/format.test.js`
Expected: 3 pass.

- [ ] **Step 5: Write the page** (`index.html`, `style.css`, `app.js`)

`index.html`:

```html
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Stillwave</title>
  <link rel="stylesheet" href="style.css">
</head>
<body>
  <header>
    <h1>Stillwave</h1>
    <label class="switch" title="Noise cancelling on/off (off = passthrough)">
      <input id="power" type="checkbox"><span></span>
    </label>
  </header>

  <div id="banner" class="banner" hidden></div>

  <section>
    <label for="mic">Microphone</label>
    <select id="mic"></select>
    <p class="hint">In Zoom, Meet or Discord set the microphone to <b>CABLE Output</b>.</p>
  </section>

  <section>
    <label for="intensity">Intensity <output id="intensityOut"></output></label>
    <input id="intensity" type="range" min="0" max="100" step="1">
  </section>

  <section>
    <div class="meter"><span>In</span><div><i id="meterIn"></i></div></div>
    <div class="meter"><span>Clean</span><div><i id="meterOut"></i></div></div>
  </section>

  <section class="stats">
    <div><b id="sLat">-</b><small>latency</small></div>
    <div><b id="sCpu">-</b><small>CPU</small></div>
    <div><b id="sUnd">-</b><small>underruns</small></div>
  </section>

  <button id="retry" hidden>Check again</button>
  <button id="gear" class="link">Settings</button>

  <aside id="drawer" hidden>
    <h2>Settings</h2>
    <label class="row"><input id="autostart" type="checkbox"> Start with Windows</label>
    <label class="row">Model <select disabled><option>DeepFilterNet 3</option></select></label>
    <details>
      <summary>Advanced</summary>
      <label class="row">Buffer size
        <select id="buffer">
          <option value="1">10 ms (may crackle)</option>
          <option value="2">20 ms (default)</option>
          <option value="3">30 ms</option>
          <option value="4">40 ms</option>
        </select>
      </label>
      <p class="hint">Takes effect after restarting Stillwave.</p>
    </details>
    <button id="close" class="link">Close</button>
  </aside>

  <script src="format.js"></script>
  <script src="app.js"></script>
</body>
</html>
```

`style.css` (dark/light via `prefers-color-scheme`, tokens on `:root`):

```css
:root{--bg:#f6f8fa;--fg:#14202b;--mut:#5b6b7a;--card:#fff;--acc:#0e8f8a;--err:#b3261e;--warn:#8a5a00;--bar:#dde4ea}
@media (prefers-color-scheme:dark){:root{--bg:#10171d;--fg:#e6edf3;--mut:#8fa1b1;--card:#18222b;--acc:#2bc4bd;--err:#ff8a80;--warn:#f0c36a;--bar:#2a3743}}
*{box-sizing:border-box}
body{margin:0;padding:16px;background:var(--bg);color:var(--fg);font:14px/1.45 "Segoe UI",system-ui,sans-serif}
header{display:flex;justify-content:space-between;align-items:center;margin-bottom:12px}
h1{font-size:20px;margin:0}h2{font-size:16px;margin:0 0 8px}
section{background:var(--card);border-radius:10px;padding:12px;margin-bottom:12px}
label{display:block;font-weight:600;margin-bottom:6px}
select,button{width:100%;padding:8px;border-radius:8px;border:1px solid var(--bar);background:var(--card);color:var(--fg);font:inherit}
input[type=range]{width:100%;accent-color:var(--acc)}
.hint{color:var(--mut);margin:8px 0 0;font-size:12px}
.banner{padding:10px 12px;border-radius:10px;margin-bottom:12px;border:1px solid}
.banner.error{color:var(--err);border-color:var(--err)}.banner.warn{color:var(--warn);border-color:var(--warn)}
.meter{display:flex;align-items:center;gap:8px;margin:6px 0}.meter span{width:40px;color:var(--mut)}
.meter div{flex:1;height:10px;background:var(--bar);border-radius:5px;overflow:hidden}
.meter i{display:block;height:100%;width:0;background:var(--acc);transition:width .08s linear}
.stats{display:flex;justify-content:space-around;text-align:center}.stats b{display:block;font-size:18px}.stats small{color:var(--mut)}
.switch input{display:none}.switch span{display:block;width:46px;height:26px;border-radius:13px;background:var(--bar);position:relative;cursor:pointer;transition:background .15s}
.switch span::after{content:"";position:absolute;top:3px;left:3px;width:20px;height:20px;border-radius:50%;background:#fff;transition:left .15s}
.switch input:checked+span{background:var(--acc)}.switch input:checked+span::after{left:23px}
.link{border:none;background:none;color:var(--acc);width:auto;padding:4px 0;cursor:pointer}
#drawer{position:fixed;inset:0;background:var(--bg);padding:16px;overflow:auto}
.row{display:flex;justify-content:space-between;align-items:center;gap:12px;font-weight:400}.row select{width:auto}
```

`app.js`:

```js
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);
let lastMics = "";
let dragging = false;

function render(s) {
  $("power").checked = s.enabled;
  if (!dragging) {
    $("intensity").value = Math.round(s.intensity * 100);
    $("intensityOut").textContent = Math.round(s.intensity * 100) + "%";
  }
  $("meterIn").style.width = Format.meterPercent(s.input_level) + "%";
  $("meterOut").style.width = Format.meterPercent(s.output_level) + "%";
  const l = Format.statLine(s);
  $("sLat").textContent = l.latency;
  $("sCpu").textContent = l.cpu;
  $("sUnd").textContent = l.underruns;
  const b = Format.banner(s);
  $("banner").hidden = !b;
  if (b) {
    $("banner").className = "banner " + b.kind;
    $("banner").textContent = b.text;
  }
  $("retry").hidden = s.running;
  $("autostart").checked = s.start_with_windows;
  $("buffer").value = String(s.buffer_frames);
  const sel = $("mic");
  if (document.activeElement !== sel) sel.value = s.mic === null ? "" : s.mic;
}

async function fillMics(selected) {
  const mics = await invoke("list_mics");
  const key = JSON.stringify(mics);
  if (key === lastMics) return;
  lastMics = key;
  const sel = $("mic");
  sel.innerHTML = "";
  sel.append(new Option("System default", ""));
  for (const m of mics) sel.append(new Option(m, m));
  sel.value = selected === null ? "" : selected;
}

$("power").onchange = (e) => invoke("set_enabled", { on: e.target.checked }).then(render);
$("intensity").onpointerdown = () => (dragging = true);
$("intensity").onpointerup = () => (dragging = false);
$("intensity").oninput = (e) => {
  $("intensityOut").textContent = e.target.value + "%";
  invoke("set_intensity", { value: e.target.value / 100 });
};
$("mic").onchange = (e) => invoke("set_mic", { name: e.target.value === "" ? null : e.target.value }).then(render);
$("retry").onclick = () => invoke("retry_start").then(render);
$("autostart").onchange = (e) => invoke("set_start_with_windows", { on: e.target.checked }).then(render);
$("buffer").onchange = (e) => invoke("set_buffer_frames", { frames: Number(e.target.value) }).then(render);
$("gear").onclick = () => ($("drawer").hidden = false);
$("close").onclick = () => ($("drawer").hidden = true);

listen("status", (ev) => render(ev.payload));
invoke("get_status").then(async (s) => {
  await fillMics(s.mic);
  render(s);
});
setInterval(() => invoke("get_status").then((s) => fillMics(s.mic)), 3000);
```

- [ ] **Step 6: Visual smoke test**

Run: `cargo run -p stillwave-app`
Expected: window shows toggle, mic dropdown (lists your real mics), slider moves and persists (close and reopen app: same value; file at `%APPDATA%\dev.stillwave.app\settings.json`), meters move when you speak, stats strip live, banner appears when VB-Cable is missing and "Check again" is visible, Settings drawer opens/closes. Take a screenshot to confirm layout at 420x680 in both Windows light and dark modes.

- [ ] **Step 7: Commit**

```bash
git add -A && git commit -m "feat: main window UI with meters, stats, banner and settings drawer

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

---

### Task 6: Icon, installer, CI and manual checklist

**Files:**
- Create: `scripts/make_icon.py`, `crates/stillwave-app/icons/*` (generated)
- Modify: `scripts/ci.ps1`, `docs/manual-checklist.md`, `.gitignore` (nothing new expected; verify `target/` covers bundle output)

- [ ] **Step 1: Generate the icon**

`scripts/make_icon.py` (stdlib only):

```python
"""Writes a 1024x1024 placeholder app icon (teal disc with a white wave) to icon-source.png."""
import math, struct, sys, zlib

N = 1024
rows = []
for y in range(N):
    row = bytearray([0])
    for x in range(N):
        dx, dy = x - N / 2, y - N / 2
        r = math.hypot(dx, dy)
        if r > N / 2 - 8:
            px = (0, 0, 0, 0)
        else:
            wave = N / 2 + math.sin((x / N) * 4 * math.pi) * N * 0.12
            px = (255, 255, 255, 255) if abs(y - wave) < N * 0.035 and r < N * 0.38 else (14, 143, 138, 255)
        row += bytes(px)
    rows.append(bytes(row))

def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0)) \
    + chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b"")
open(sys.argv[1] if len(sys.argv) > 1 else "icon-source.png", "wb").write(png)
```

Run:

```bash
python scripts/make_icon.py crates/stillwave-app/icon-source.png
cargo install tauri-cli --version "^2" --locked
cd crates/stillwave-app && cargo tauri icon icon-source.png
```
Expected: `crates/stillwave-app/icons/` contains `32x32.png`, `128x128.png`, `icon.ico` and others. Commit the generated `icons/` and `icon-source.png`.

- [ ] **Step 2: Build the installer**

Run: `cd crates/stillwave-app && cargo tauri build`
Expected: `target/release/bundle/nsis/Stillwave_0.1.0_x64-setup.exe` is produced (tauri-cli downloads NSIS on first run; needs internet once). For the low-latency model: `cargo tauri build -- --no-default-features --features model-ll`. Which model ships is decided by the Phase 1 quality comparison (see `docs/manual-checklist.md`, "Latency: model choice").

- [ ] **Step 3: Install and verify on this machine**

Run the generated setup.exe. Expected: per-user install (no admin), Start-menu entry, app launches to tray, uninstall via Settings removes it. Confirm the installer does NOT contain or install VB-Cable.

- [ ] **Step 4: CI**

Append to `scripts/ci.ps1` before the Python section:

```powershell
node --test crates/stillwave-app/ui/format.test.js
if ($LASTEXITCODE) { exit 1 }
```
(`cargo test --workspace` already compiles the app crate, which catches Rust/Tauri breakage.)

- [ ] **Step 5: Manual checklist**

Append to `docs/manual-checklist.md`:

```markdown
## Phase 3: tray app

Prerequisite: VB-Cable installed, `cargo tauri build` installer or `cargo run -p stillwave-app`.

- [ ] Fresh install: app starts in tray, window opens once, power on, speaking moves "In" and "Clean" meters
- [ ] Zoom/Meet/Discord with mic set to CABLE Output: others hear the cleaned voice
- [ ] Close window: tray icon stays, call audio continues; tray "Open Stillwave" restores it
- [ ] Tray toggle and window toggle stay in sync (within 3 s)
- [ ] Tray mic submenu switches the mic; unplug/replug refreshes the list
- [ ] Intensity slider audibly changes the result at 0 / 50 / 100 %; value persists across restart
- [ ] VB-Cable missing (disable "CABLE Input"): red banner with install hint, "Check again" recovers without restarting
- [ ] Start with Windows: reboot, app starts hidden in tray, engine running
- [ ] Second launch focuses the existing window (no second instance, no second engine)
- [ ] Quit from tray ends the process (Task Manager) and releases the mic
- [ ] Corrupt `%APPDATA%\dev.stillwave.app\settings.json` (type junk): app still starts with defaults
- [ ] Uninstall removes app and autostart entry; settings file left behind is acceptable
- [ ] 1-hour soak with the window hidden: no memory growth, underruns ~0
```

- [ ] **Step 6: Full verification and commit**

Run: `powershell -File scripts/ci.ps1`
Expected: green (the eval-baseline warning is acceptable).

```bash
git add -A && git commit -m "feat: icon, NSIS installer, CI hook and Phase 3 manual checklist

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

---

## Self-review notes

- **Spec coverage:** power toggle (T4/T5), mic picker (T5, tray T4), VB-Cable status + install guidance + "CABLE Output" hint (T3 error text, T5 banner/hint), intensity = mix + post-filter (T1, T2 mapping, T3), meters and stats strip (T5), tray menu toggle/mic/open/quit (T4), close-to-tray (T4), settings drawer with start-with-Windows, remembered mic/intensity, model variant (disabled single entry), buffer size under advanced (T5/T3/T2), JSON settings and no network (T2), installer (T6).
- **Known soft spots:** Tauri API signatures in T4 may need compiler-driven adjustment; buffer size applies after restart (stated in UI); model variant is a fixed label until a second model exists; mic submenu refreshes on a 3 s timer, not on tray open (Windows gives no open hook).
- **Out of scope here:** code signing, auto-update, macOS, Phase 4 quality work, replacing VB-Cable.
