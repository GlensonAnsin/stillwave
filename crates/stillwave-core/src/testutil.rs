//! Helpers shared by unit and integration tests. Compiled always; tiny.
use crate::denoiser::{check_frame, DenoiseError, Denoiser};
use std::collections::VecDeque;
use std::path::PathBuf;

pub fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// The real speech clip is not in the repo (its licence forbids it), so only some tests can use it.
pub fn has_speech_fixture() -> bool {
    fixture_path("speech_48k.wav").exists()
}

/// The local speech clip if present, otherwise a synthetic voiced signal (harmonics with syllable-like
/// amplitude modulation, 3 s, ending in 0.5 s of silence) that is good enough for plumbing tests.
pub fn read_speech_fixture() -> Vec<f32> {
    if has_speech_fixture() {
        return crate::wav::read_mono_48k(&fixture_path("speech_48k.wav")).expect("fixture speech_48k.wav");
    }
    let sr = 48_000.0f32;
    let n = (sr * 3.0) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            if t > 2.5 {
                return 0.0;
            }
            let f0 = 140.0 + 20.0 * (2.0 * std::f32::consts::PI * 1.5 * t).sin();
            let env = 0.5 * (1.0 + (2.0 * std::f32::consts::PI * 3.0 * t).sin());
            let v: f32 = (1..=8).map(|h| (2.0 * std::f32::consts::PI * f0 * h as f32 * t).sin() / h as f32).sum();
            0.15 * env * v
        })
        .collect()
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
        self.beta.store(beta.to_bits(), SeqCst);
    }
}

// ---------------------------------------------------------------------------------------------
// Fake devices (real-time paced: 10 ms per 480-sample chunk)
// ---------------------------------------------------------------------------------------------
use crate::device::*;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::SeqCst};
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

#[derive(Clone)]
pub struct FakeFactory {
    pub signal: Arc<Vec<f32>>,          // looped by every capture opened
    pub mic_available: Arc<AtomicBool>, // false => open_capture fails NotFound
    pub sink_present: Arc<AtomicBool>,  // false => open_sink fails NotFound
    pub fail_capture: Arc<AtomicBool>,  // set true to make the running capture report Lost
    pub stall_capture: Arc<AtomicBool>, // true => capture stops delivering (forces underruns)
    pub recorded: Arc<Mutex<Vec<f32>>>, // everything the sink was asked to play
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
            let mut next = std::time::Instant::now();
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
                // Pace against a fixed schedule so a late wake-up is caught up, like a real audio callback.
                next += Duration::from_millis(10);
                if let Some(wait) = next.checked_duration_since(std::time::Instant::now()) {
                    std::thread::sleep(wait);
                }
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
            let mut next = std::time::Instant::now();
            while !stop.load(SeqCst) {
                pull(&mut buf);
                f.recorded.lock().unwrap().extend_from_slice(&buf);
                next += Duration::from_millis(10);
                if let Some(wait) = next.checked_duration_since(std::time::Instant::now()) {
                    std::thread::sleep(wait);
                }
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

pub const CABLE_ID: &str = "cable";

#[derive(Default)]
struct FakeDevices {
    defaults: crate::system_mic::Defaults,
    present: Vec<(&'static str, &'static str)>,
}

/// An in-memory stand-in for the system's default-microphone settings.
#[derive(Clone)]
pub struct FakeSystemMic(std::sync::Arc<std::sync::Mutex<FakeDevices>>);

impl FakeSystemMic {
    pub fn new() -> Self {
        let present = vec![
            (CABLE_ID, "CABLE Output (VB-Audio Virtual Cable)"),
            ("usb", "Microphone (USB Camera)"),
            ("headset", "Headset Microphone"),
        ];
        Self(std::sync::Arc::new(std::sync::Mutex::new(FakeDevices { defaults: Default::default(), present })))
    }

    pub fn put(&self, ids: [&str; crate::system_mic::ROLES]) {
        self.0.lock().unwrap().defaults = ids.map(|i| Some(i.to_string()));
    }

    pub fn ids(&self) -> [String; crate::system_mic::ROLES] {
        self.0.lock().unwrap().defaults.clone().map(Option::unwrap_or_default)
    }

    pub fn unplug(&self, id: &str) {
        self.0.lock().unwrap().present.retain(|(i, _)| *i != id);
    }
}

impl Default for FakeSystemMic {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::system_mic::SystemMic for FakeSystemMic {
    fn supported(&self) -> bool {
        true
    }
    fn defaults(&self) -> crate::system_mic::Defaults {
        self.0.lock().unwrap().defaults.clone()
    }
    fn virtual_id(&self) -> Option<String> {
        self.0.lock().unwrap().present.iter().find(|(i, _)| *i == CABLE_ID).map(|(i, _)| i.to_string())
    }
    fn first_real_id(&self) -> Option<String> {
        self.0.lock().unwrap().present.iter().rev().find(|(i, _)| *i != CABLE_ID).map(|(i, _)| i.to_string())
    }
    fn name(&self, id: &str) -> Option<String> {
        self.0.lock().unwrap().present.iter().find(|(i, _)| *i == id).map(|(_, n)| n.to_string())
    }
    fn set_default(&self, role: usize, id: &str) -> Result<(), String> {
        let mut g = self.0.lock().unwrap();
        if !g.present.iter().any(|(i, _)| *i == id) {
            return Err(format!("no device {id}"));
        }
        g.defaults[role] = Some(id.to_string());
        Ok(())
    }
}
