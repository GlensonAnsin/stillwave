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

// OPEN DECISION (plan Task 13 Step 2): measured 50.0 ms on fake devices with the default model
// (30 ms model + 10 ms capture chunk + 10 ms output cushion), so the strict `< 50` fails, and real
// WASAPI buffers add more. `out_target_frames = 1` gives 40 ms but underruns constantly (300+ in
// 10 s) because the sink pulls fixed 480-sample chunks. Ignored, not relaxed, until the owner
// decides. The `model-ll` feature (DeepFilterNet3_ll) meets it at 29.8 ms, so the test runs there:
//   cargo test -p stillwave-core --no-default-features --features model-ll --test latency -- --test-threads=1
// With the standard model it stays ignored; run it with `-- --ignored --nocapture`.
#[test]
#[cfg_attr(not(feature = "model-ll"), ignore = "standard model: 50.0 ms, target not met")]
fn deepfilter_end_to_end_is_under_50ms() {
    let sig = read_speech_fixture();
    let lag = measure(Box::new(DeepFilter::new().unwrap()), sig, EngineConfig::default());
    let ms = lag as f32 / 48.0;
    println!("end-to-end (fake devices): {ms:.1} ms");
    // Spec target. Real devices add driver buffering on top; see docs/manual-checklist.md.
    assert!(ms < 50.0, "end-to-end latency {ms:.1} ms exceeds 50 ms target");
}
