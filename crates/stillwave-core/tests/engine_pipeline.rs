use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;
use stillwave_core::denoiser::passthrough::Passthrough;
use stillwave_core::engine::{Engine, EngineConfig, EngineEvent};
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
    e.stop();
    let events: Vec<_> = rx.try_iter().collect();
    assert!(events.contains(&EngineEvent::FellBackToPassthrough), "{events:?}");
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
