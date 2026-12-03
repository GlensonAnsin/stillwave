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
    assert!(rec.len() > 48_000, "recorded only {} samples in 2.5 s", rec.len());
    // Latency over simulated devices is only meaningful on a quiet machine; shared CI virtual machines add
    // tens of milliseconds of scheduling jitter (99 ms seen on macOS runners). Real latency needs a real device.
    if std::env::var_os("CI").is_none() {
        let lag = estimate_delay(&sig[..24_000], &rec, 4_800);
        assert!(lag <= 1_920, "pipeline added {lag} samples ({} ms)", lag / 48);
    }
    assert!(rms(&rec[48_000..]) > 0.2, "signal missing");
}

#[test]
fn disabled_engine_still_passes_audio() {
    let f = FakeFactory::new(tone(1.0));
    let cfg = EngineConfig { enabled: false, ..Default::default() };
    let e = run_for(&f, Box::new(Passthrough), cfg, 1_500);
    e.stop();
    let rec = f.recorded.lock().unwrap().clone();
    assert!(rec.len() > 24_000, "recorded only {} samples in 1.5 s", rec.len());
    assert!(rms(&rec[24_000..]) > 0.2);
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
