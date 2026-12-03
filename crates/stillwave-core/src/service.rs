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
    pub mic_label: String,
    pub install_hint: String,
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
                    "Virtual microphone unavailable ({e}). {}", crate::virtual_mic::install_hint()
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
        let drained: Vec<EngineEvent> =
            self.events.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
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
            mic_label: crate::virtual_mic::label().to_string(),
            install_hint: crate::virtual_mic::install_hint().to_string(),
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
        assert!(st.error.unwrap().contains(crate::virtual_mic::install_hint()));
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
        std::thread::sleep(std::time::Duration::from_millis(2500));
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
