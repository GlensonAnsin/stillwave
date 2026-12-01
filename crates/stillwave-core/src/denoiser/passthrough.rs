use super::{check_frame, DenoiseError, Denoiser};

pub struct Passthrough;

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
