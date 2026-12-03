use stillwave_core::denoiser::deepfilter::{DeepFilter, LATENCY_SAMPLES};
use stillwave_core::denoiser::Denoiser;
use stillwave_core::frame::FRAME;
use stillwave_core::offline::denoise_buffer;
use stillwave_core::testutil::{estimate_delay, has_speech_fixture, read_speech_fixture, rms};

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
    if !has_speech_fixture() {
        eprintln!("skipped: needs the local speech fixture");
        return;
    }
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
    if !has_speech_fixture() {
        eprintln!("skipped: needs the local speech fixture");
        return;
    }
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
