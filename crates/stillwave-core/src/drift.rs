use ringbuf::traits::Consumer;

pub struct DriftReader {
    s0: f32,
    s1: f32,
    frac: f64,
}

pub struct DriftController {
    target: f64,
    avg: f64,
}

impl DriftReader {
    pub fn new() -> Self {
        Self { s0: 0.0, s1: 0.0, frac: 2.0 } // frac>=1 forces two pops to prime
    }

    /// Fill up to `out.len()` samples, consuming `ratio` input samples per output sample
    /// (linear interpolation). Returns the number written (< len on underrun).
    pub fn read<C: Consumer<Item = f32>>(&mut self, cons: &mut C, out: &mut [f32], ratio: f64) -> usize {
        let mut n = 0;
        while n < out.len() {
            while self.frac >= 1.0 {
                match cons.try_pop() {
                    Some(x) => {
                        self.s0 = self.s1;
                        self.s1 = x;
                        self.frac -= 1.0;
                    }
                    None => return n,
                }
            }
            out[n] = self.s0 + (self.s1 - self.s0) * self.frac as f32;
            self.frac += ratio;
            n += 1;
        }
        n
    }
}

impl Default for DriftReader {
    fn default() -> Self {
        Self::new()
    }
}

impl DriftController {
    const GAIN: f64 = 0.02;
    const MAX_DEV: f64 = 0.01;
    const SMOOTH: f64 = 0.01;

    pub fn new(target_fill: usize) -> Self {
        Self { target: target_fill as f64, avg: target_fill as f64 }
    }

    /// `fill` = samples currently buffered. Above target -> consume faster (ratio > 1).
    pub fn update(&mut self, fill: usize) -> f64 {
        self.avg += (fill as f64 - self.avg) * Self::SMOOTH;
        let rel = (self.avg - self.target) / self.target.max(1.0);
        1.0 + (rel * Self::GAIN).clamp(-Self::MAX_DEV, Self::MAX_DEV)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::FRAME;
    use ringbuf::traits::{Consumer, Observer, Producer, Split};
    use ringbuf::HeapRb;

    #[test]
    fn ratio_one_is_identity() {
        let rb = HeapRb::<f32>::new(4096);
        let (mut p, mut c) = rb.split();
        let x: Vec<f32> = (0..100).map(|i| i as f32).collect();
        p.push_slice(&x);
        let mut r = DriftReader::new();
        let mut out = [0.0f32; 50];
        let n = r.read(&mut c, &mut out, 1.0);
        assert_eq!(n, 50);
        // The two priming pops load x0/x1, so at ratio 1.0 output i == input i exactly.
        for i in 0..50 {
            assert!((out[i] - i as f32).abs() < 1e-5, "i={i} out={}", out[i]);
        }
    }

    #[test]
    fn underrun_returns_short_count() {
        let rb = HeapRb::<f32>::new(64);
        let (mut p, mut c) = rb.split();
        p.push_slice(&[1.0; 10]);
        let mut r = DriftReader::new();
        let mut out = [0.0f32; 50];
        let n = r.read(&mut c, &mut out, 1.0);
        assert!(n > 0 && n < 50);
    }

    #[test]
    fn controller_keeps_fill_bounded_under_producer_drift() {
        // Producer runs 0.1% fast relative to the consumer's nominal rate.
        let target = FRAME * 2;
        let rb = HeapRb::<f32>::new(FRAME * 16);
        let (mut p, mut c) = rb.split();
        p.push_slice(&vec![0.0; target]);
        let mut ctl = DriftController::new(target);
        let mut rd = DriftReader::new();
        let mut produced_f = 0.0f64;
        let mut out = vec![0.0f32; FRAME];
        let mut worst = 0usize;
        for tick in 0..12_000 {
            produced_f += FRAME as f64 * 1.001;
            let whole = produced_f as usize;
            produced_f -= whole as f64;
            let _ = p.push_slice(&vec![0.1; whole]);
            let ratio = ctl.update(c.occupied_len());
            rd.read(&mut c, &mut out, ratio);
            if tick > 6_000 {
                worst = worst.max(c.occupied_len().abs_diff(target));
            }
        }
        assert!(worst < target / 2, "fill wandered {worst} samples from target {target}");
    }

    #[test]
    fn controller_ratio_is_clamped() {
        let mut ctl = DriftController::new(100);
        for _ in 0..1000 {
            ctl.update(1_000_000);
        }
        assert!((ctl.update(1_000_000) - 1.01).abs() < 1e-9);
        let mut ctl = DriftController::new(100);
        for _ in 0..1000 {
            ctl.update(0);
        }
        assert!((ctl.update(0) - 0.99).abs() < 1e-9);
    }
}
