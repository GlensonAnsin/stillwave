//! Linux: capture what the computer plays by reading the default sink's monitor with `parec`
//! (PulseAudio and PipeWire's pulse layer both provide it). A subprocess avoids touching the
//! process-wide PULSE_* environment that the microphone capture also uses.

use crate::device::*;
use crate::virtual_mic::LINUX_SINK_NAME;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const FRAME_SAMPLES: usize = 480; // 10 ms at 48 kHz

pub struct ParecCapture {
    monitor: String,
    child: Option<Child>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

fn default_sink() -> Result<String, DeviceError> {
    let out = Command::new("pactl")
        .arg("get-default-sink")
        .output()
        .map_err(|e| DeviceError::Backend(format!("pactl not available: {e}")))?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || name.is_empty() {
        return Err(DeviceError::NotFound("default speakers".into()));
    }
    if name == LINUX_SINK_NAME {
        return Err(DeviceError::NotFound("real default speakers (the default output is the Stillwave virtual mic)".into()));
    }
    Ok(name)
}

pub fn i16_le_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()
}

impl ParecCapture {
    pub fn new() -> Result<Self, DeviceError> {
        Ok(Self { monitor: format!("{}.monitor", default_sink()?), child: None, stop: Arc::new(false.into()), handle: None })
    }
}

impl CaptureSource for ParecCapture {
    fn start(&mut self, mut push: PushFn, mut on_error: ErrorFn) -> Result<(), DeviceError> {
        let mut child = Command::new("parec")
            .args(["-d", &self.monitor, "--format=s16le", "--rate=48000", "--channels=1", "--latency-msec=20"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| DeviceError::Backend(format!("parec not available: {e}")))?;
        let mut stdout = child.stdout.take().ok_or_else(|| DeviceError::Backend("parec has no output".into()))?;
        let stop = self.stop.clone();
        self.handle = Some(std::thread::spawn(move || {
            let mut buf = vec![0u8; FRAME_SAMPLES * 2];
            loop {
                if stdout.read_exact(&mut buf).is_err() {
                    if !stop.load(Ordering::SeqCst) {
                        on_error(DeviceError::Lost);
                    }
                    return;
                }
                push(&i16_le_to_f32(&buf));
            }
        }));
        self.child = Some(child);
        Ok(())
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn converts_little_endian_pcm() {
        let v = super::i16_le_to_f32(&[0x00, 0x40, 0x00, 0xC0, 0xFF]);
        assert_eq!(v.len(), 2); // a trailing odd byte is ignored
        assert!((v[0] - 0.5).abs() < 1e-4 && (v[1] + 0.5).abs() < 1e-4);
    }
}
