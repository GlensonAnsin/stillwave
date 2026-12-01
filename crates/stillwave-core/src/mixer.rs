use std::collections::VecDeque;

pub struct Mixer {
    delay: VecDeque<f32>,
}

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
