use crate::device::*;
use crate::frame::SAMPLE_RATE;
use crate::normalize::Normalizer;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use std::sync::mpsc::{channel, Sender};
use std::thread::JoinHandle;

pub fn pick_by_name(names: &[String], wanted: &str) -> Option<usize> {
    let w = wanted.to_lowercase();
    names.iter().position(|n| n.to_lowercase().contains(&w))
}

pub fn list_inputs() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

pub fn list_outputs() -> Vec<String> {
    cpal::default_host()
        .output_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

/// A cpal Stream is !Send, so it is created, played and dropped on its own thread.
struct StreamThread {
    stop_tx: Option<Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl StreamThread {
    fn spawn(build: impl FnOnce() -> Result<Stream, DeviceError> + Send + 'static) -> Result<Self, DeviceError> {
        let (ready_tx, ready_rx) = channel::<Result<(), DeviceError>>();
        let (stop_tx, stop_rx) = channel::<()>();
        let handle = std::thread::spawn(move || {
            let built = build().and_then(|s| {
                s.play().map_err(|e| DeviceError::Backend(e.to_string()))?;
                Ok(s)
            });
            match built {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    let _ = stop_rx.recv(); // block until stop (or sender dropped)
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        });
        ready_rx.recv().map_err(|_| DeviceError::Backend("stream thread died".into()))??;
        Ok(Self { stop_tx: Some(stop_tx), handle: Some(handle) })
    }

    fn stop(&mut self) {
        self.stop_tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub struct CpalFactory;

impl CpalFactory {
    pub fn new() -> Self {
        Self
    }
}

impl Default for CpalFactory {
    fn default() -> Self {
        Self::new()
    }
}

fn find_input(sel: &MicSelection) -> Result<Device, DeviceError> {
    let host = cpal::default_host();
    match sel {
        MicSelection::Default => host
            .default_input_device()
            .ok_or_else(|| DeviceError::NotFound("default microphone".into())),
        MicSelection::Named(n) => {
            let devs: Vec<Device> = host.input_devices().map_err(|e| DeviceError::Backend(e.to_string()))?.collect();
            let names: Vec<String> = devs.iter().map(|d| d.name().unwrap_or_default()).collect();
            pick_by_name(&names, n).map(|i| devs[i].clone()).ok_or_else(|| DeviceError::NotFound(n.clone()))
        }
    }
}

fn find_sink() -> Result<Device, DeviceError> {
    let host = cpal::default_host();
    let devs: Vec<Device> = host.output_devices().map_err(|e| DeviceError::Backend(e.to_string()))?.collect();
    let names: Vec<String> = devs.iter().map(|d| d.name().unwrap_or_default()).collect();
    pick_by_name(&names, "CABLE Input")
        .map(|i| devs[i].clone())
        .ok_or_else(|| DeviceError::NotFound("CABLE Input (install VB-Cable)".into()))
}

struct CpalCapture {
    device: Device,
    th: Option<StreamThread>,
}

fn build_input<T>(
    device: &Device,
    cfg: &StreamConfig,
    mut push: PushFn,
    mut on_error: ErrorFn,
) -> Result<Stream, DeviceError>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let mut norm = Normalizer::new(cfg.sample_rate.0, cfg.channels).map_err(|e| DeviceError::Backend(e.to_string()))?;
    let mut tmp: Vec<f32> = Vec::with_capacity(4096);
    let mut out: Vec<f32> = Vec::with_capacity(4096);
    device
        .build_input_stream(
            cfg,
            move |data: &[T], _| {
                tmp.clear();
                tmp.extend(data.iter().map(|&s| f32::from_sample(s)));
                out.clear();
                norm.push(&tmp, &mut out);
                if !out.is_empty() {
                    push(&out);
                }
            },
            move |_e| on_error(DeviceError::Lost),
            None,
        )
        .map_err(|e| DeviceError::Backend(e.to_string()))
}

impl CaptureSource for CpalCapture {
    fn start(&mut self, push: PushFn, on_error: ErrorFn) -> Result<(), DeviceError> {
        let device = self.device.clone();
        self.th = Some(StreamThread::spawn(move || {
            let sc = device.default_input_config().map_err(|e| DeviceError::Backend(e.to_string()))?;
            let cfg: StreamConfig = sc.config();
            match sc.sample_format() {
                SampleFormat::F32 => build_input::<f32>(&device, &cfg, push, on_error),
                SampleFormat::I16 => build_input::<i16>(&device, &cfg, push, on_error),
                SampleFormat::I32 => build_input::<i32>(&device, &cfg, push, on_error),
                f => Err(DeviceError::Backend(format!("unsupported sample format {f:?}"))),
            }
        })?);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(mut t) = self.th.take() {
            t.stop();
        }
    }
}

struct CpalSink {
    device: Device,
    th: Option<StreamThread>,
}

impl Sink for CpalSink {
    fn start(&mut self, mut pull: PullFn, mut on_error: ErrorFn) -> Result<(), DeviceError> {
        let device = self.device.clone();
        self.th = Some(StreamThread::spawn(move || {
            // Require an f32 48 kHz config; VB-Cable offers it. Anything else is a clear error.
            let range = device
                .supported_output_configs()
                .map_err(|e| DeviceError::Backend(e.to_string()))?
                .find(|r| {
                    r.sample_format() == SampleFormat::F32
                        && r.min_sample_rate().0 <= SAMPLE_RATE
                        && r.max_sample_rate().0 >= SAMPLE_RATE
                })
                .ok_or_else(|| DeviceError::Backend("virtual cable has no f32 48 kHz output format".into()))?;
            let cfg: StreamConfig = range.with_sample_rate(cpal::SampleRate(SAMPLE_RATE)).config();
            let ch = cfg.channels as usize;
            let mut mono: Vec<f32> = Vec::new();
            device
                .build_output_stream(
                    &cfg,
                    move |data: &mut [f32], _| {
                        let frames = data.len() / ch;
                        mono.resize(frames, 0.0);
                        pull(&mut mono);
                        for (i, f) in data.chunks_exact_mut(ch).enumerate() {
                            f.fill(mono[i]);
                        }
                    },
                    move |_e| on_error(DeviceError::Lost),
                    None,
                )
                .map_err(|e| DeviceError::Backend(e.to_string()))
        })?);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(mut t) = self.th.take() {
            t.stop();
        }
    }
}

impl DeviceFactory for CpalFactory {
    fn open_capture(&self, sel: &MicSelection) -> Result<Box<dyn CaptureSource>, DeviceError> {
        Ok(Box::new(CpalCapture { device: find_input(sel)?, th: None }))
    }
    fn open_sink(&self) -> Result<Box<dyn Sink>, DeviceError> {
        Ok(Box::new(CpalSink { device: find_sink()?, th: None }))
    }
    fn default_capture_name(&self) -> Option<String> {
        cpal::default_host().default_input_device().and_then(|d| d.name().ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_by_name_is_case_insensitive_substring() {
        let names = vec!["Speakers (Realtek)".to_string(), "CABLE Input (VB-Audio Virtual Cable)".to_string()];
        assert_eq!(pick_by_name(&names, "cable input"), Some(1));
        assert_eq!(pick_by_name(&names, "realtek"), Some(0));
        assert_eq!(pick_by_name(&names, "nothing"), None);
    }
}
