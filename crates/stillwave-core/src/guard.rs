use std::collections::VecDeque;

/// Real-time watchdog: if the model's average frame time over the last 0.5 s exceeds the
/// budget, bypass it for 2 s, then retry.
pub struct FallbackGuard {
    budget_us: u32,
    window: VecDeque<u32>,
    bypass_left: u32,
}

impl FallbackGuard {
    const WINDOW: usize = 50; // 0.5 s of frames
    const BYPASS_FRAMES: u32 = 200; // 2 s before retrying the model

    pub fn new(budget_us: u32) -> Self {
        Self { budget_us, window: VecDeque::with_capacity(Self::WINDOW + 1), bypass_left: 0 }
    }

    /// Call before each frame. True = bypass the model for this frame.
    pub fn begin_frame(&mut self) -> bool {
        if self.bypass_left > 0 {
            self.bypass_left -= 1;
            return true;
        }
        false
    }

    /// Call after a model frame with its processing time. True = just tripped into bypass.
    pub fn end_frame(&mut self, elapsed_us: u32) -> bool {
        if self.bypass_left > 0 {
            return false;
        }
        self.window.push_back(elapsed_us);
        if self.window.len() > Self::WINDOW {
            self.window.pop_front();
        }
        if self.window.len() == Self::WINDOW {
            let avg = self.window.iter().map(|&v| v as u64).sum::<u64>() / Self::WINDOW as u64;
            if avg > self.budget_us as u64 {
                self.bypass_left = Self::BYPASS_FRAMES;
                self.window.clear();
                return true;
            }
        }
        false
    }

    pub fn is_bypassing(&self) -> bool {
        self.bypass_left > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_model_never_bypasses() {
        let mut g = FallbackGuard::new(8_000);
        for _ in 0..500 {
            assert!(!g.begin_frame());
            assert!(!g.end_frame(3_000));
        }
    }

    #[test]
    fn sustained_slowness_trips_then_recovers() {
        let mut g = FallbackGuard::new(8_000);
        let mut tripped = false;
        for _ in 0..60 {
            g.begin_frame();
            if g.end_frame(15_000) {
                tripped = true;
                break; // stop at the trip so the bypass counter is still full
            }
        }
        assert!(tripped);
        assert!(g.is_bypassing());
        // 200 bypassed frames, then the model is retried.
        for _ in 0..200 {
            assert!(g.begin_frame());
        }
        assert!(!g.begin_frame());
    }

    #[test]
    fn single_spike_does_not_trip() {
        let mut g = FallbackGuard::new(8_000);
        for i in 0..200 {
            g.begin_frame();
            assert!(!g.end_frame(if i == 100 { 30_000 } else { 2_000 }));
        }
    }
}
