pub const SAMPLE_RATE: u32 = 48_000;
/// 10 ms at 48 kHz. Every Denoiser processes exactly this many samples per call.
pub const FRAME: usize = 480;
