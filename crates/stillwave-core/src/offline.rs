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
