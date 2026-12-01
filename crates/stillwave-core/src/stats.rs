use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

#[derive(Default)]
pub struct Stats {
    pub underruns: AtomicU64,
    pub overruns: AtomicU64,
    pub frame_us: AtomicU32,
    pub passthrough: AtomicBool,
    pub latency_samples: AtomicU32,
    input_peak: AtomicU32,  // f32 bits
    output_peak: AtomicU32, // f32 bits
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatsSnapshot {
    pub underruns: u64,
    pub overruns: u64,
    pub frame_us: u32,
    pub cpu_percent: f32,
    pub passthrough: bool,
    pub input_level: f32,
    pub output_level: f32,
    pub latency_ms: f32,
}

impl Stats {
    pub fn set_input_peak(&self, v: f32) {
        self.input_peak.store(v.to_bits(), Relaxed);
    }
    pub fn set_output_peak(&self, v: f32) {
        self.output_peak.store(v.to_bits(), Relaxed);
    }
    pub fn snapshot(&self) -> StatsSnapshot {
        let frame_us = self.frame_us.load(Relaxed);
        StatsSnapshot {
            underruns: self.underruns.load(Relaxed),
            overruns: self.overruns.load(Relaxed),
            frame_us,
            cpu_percent: frame_us as f32 / 10_000.0 * 100.0,
            passthrough: self.passthrough.load(Relaxed),
            input_level: f32::from_bits(self.input_peak.load(Relaxed)),
            output_level: f32::from_bits(self.output_peak.load(Relaxed)),
            latency_ms: self.latency_samples.load(Relaxed) as f32 / 48.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn snapshot_derives_cpu_and_latency() {
        let s = Stats::default();
        s.frame_us.store(2_500, Relaxed);
        s.latency_samples.store(2_400, Relaxed);
        s.underruns.store(3, Relaxed);
        s.set_input_peak(0.5);
        let snap = s.snapshot();
        assert_eq!(snap.underruns, 3);
        assert!((snap.cpu_percent - 25.0).abs() < 0.01);
        assert!((snap.latency_ms - 50.0).abs() < 0.01);
        assert!((snap.input_level - 0.5).abs() < 1e-6);
    }
}
