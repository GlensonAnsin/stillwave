use crate::device::*;
use crate::frame::SAMPLE_RATE;
use crate::normalize::Normalizer;
use crate::system_mic::PreferredMic;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use std::sync::mpsc::{channel, Sender};
use std::thread::JoinHandle;

pub fn pick_by_name(names: &[String], wanted: &str) -> Option<usize> {
    let w = wanted.to_lowercase();
    names.iter().position(|n| n.to_lowercase().contains(&w))
}

/// The virtual microphone's own endpoints carry our output; capturing one would feed back.
pub fn is_virtual_cable(name: &str) -> bool {
    crate::virtual_mic::is_virtual(name)
}

/// Index of the input to open, never a virtual cable. `Default` follows the Windows default
/// unless that is a cable (the VB-Cable driver can make itself the default), then the first real input.
pub fn choose_input(names: &[String], default_name: Option<&str>, sel: &MicSelection) -> Option<usize> {
    let usable = |n: &String| !is_virtual_cable(n);
    match sel {
        MicSelection::Default => default_name
            .and_then(|d| names.iter().position(|n| n == d && usable(n)))
            .or_else(|| names.iter().position(usable)),
        MicSelection::Named(w) => {
            let w = w.to_lowercase();
            names.iter().position(|n| usable(n) && n.to_lowercase().contains(&w))
        }
    }
}

/// What "System default" means: the OS default, or the remembered real mic while the virtual one
/// holds that spot.
pub fn real_default(os_default: Option<String>, preferred: Option<String>) -> Option<String> {
    os_default.filter(|n| !is_virtual_cable(n)).or(preferred)
}

pub fn list_inputs() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).filter(|n| !is_virtual_cable(n)).collect())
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

#[derive(Default)]
pub struct CpalFactory {
    preferred: PreferredMic,
}

impl CpalFactory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn following(preferred: PreferredMic) -> Self {
        Self { preferred }
    }

    fn default_input_name(&self) -> Option<String> {
        let os = cpal::default_host().default_input_device().and_then(|d| d.name().ok());
        real_default(os, self.preferred.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }
}

fn find_input(sel: &MicSelection, default_name: Option<String>) -> Result<Device, DeviceError> {
    let host = cpal::default_host();
    let devs: Vec<Device> = host.input_devices().map_err(|e| DeviceError::Backend(e.to_string()))?.collect();
    let names: Vec<String> = devs.iter().map(|d| d.name().unwrap_or_default()).collect();
    choose_input(&names, default_name.as_deref(), sel).map(|i| devs[i].clone()).ok_or_else(|| {
        DeviceError::NotFound(match sel {
            MicSelection::Default => "default microphone".into(),
            MicSelection::Named(n) => n.clone(),
        })
    })
}

fn find_sink() -> Result<Device, DeviceError> {
    let host = cpal::default_host();
    let devs: Vec<Device> = host.output_devices().map_err(|e| DeviceError::Backend(e.to_string()))?.collect();
    let names: Vec<String> = devs.iter().map(|d| d.name().unwrap_or_default()).collect();
    crate::virtual_mic::ensure_ready().map_err(DeviceError::Backend)?;
    let wanted: &[&str] = if cfg!(target_os = "linux") { &["pulse", "pipewire", "default"] } else { &[crate::virtual_mic::sink_match()] };
    wanted
        .iter()
        .find_map(|w| pick_by_name(&names, w))
        .map(|i| devs[i].clone())
        .ok_or_else(|| DeviceError::NotFound(format!("{} ({})", crate::virtual_mic::sink_match(), crate::virtual_mic::install_hint())))
}

struct CpalCapture {
    device: Device,
    th: Option<StreamThread>,
    /// Capture what an output device is playing (WASAPI loopback) instead of a microphone.
    loopback: bool,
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
        let loopback = self.loopback;
        self.th = Some(StreamThread::spawn(move || {
            let sc = if loopback { device.default_output_config() } else { device.default_input_config() }
                .map_err(|e| DeviceError::Backend(e.to_string()))?;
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

/// Capture of what the computer is playing, as 48 kHz mono, for sending to a phone speaker.
/// Windows: loopback on the default output. Linux: the default sink's monitor through `parec`.
/// macOS has no built-in loopback, so it needs a "BlackHole 16ch" device that the sound is routed to.
#[cfg(target_os = "windows")]
pub fn open_loopback() -> Result<Box<dyn CaptureSource>, DeviceError> {
    let dev = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| DeviceError::NotFound("default speakers".into()))?;
    if dev.name().map(|n| is_virtual_cable(&n)).unwrap_or(false) {
        return Err(DeviceError::NotFound("real default speakers (the default output is the virtual microphone)".into()));
    }
    Ok(Box::new(CpalCapture { device: dev, th: None, loopback: true }))
}

#[cfg(target_os = "macos")]
pub fn open_loopback() -> Result<Box<dyn CaptureSource>, DeviceError> {
    let host = cpal::default_host();
    let found = host
        .input_devices()
        .map_err(|e| DeviceError::Backend(e.to_string()))?
        .find(|d| d.name().map(|n| n.to_lowercase().contains("blackhole 16ch")).unwrap_or(false));
    match found {
        Some(device) => Ok(Box::new(CpalCapture { device, th: None, loopback: false })),
        None => Err(DeviceError::NotFound(
            "BlackHole 16ch (run `brew install blackhole-16ch`, then make a Multi-Output device in Audio MIDI Setup that includes your speakers and BlackHole 16ch, and use it as the sound output)".into(),
        )),
    }
}

#[cfg(target_os = "linux")]
pub fn open_loopback() -> Result<Box<dyn CaptureSource>, DeviceError> {
    crate::loopback_linux::ParecCapture::new().map(|c| Box::new(c) as Box<dyn CaptureSource>)
}

impl DeviceFactory for CpalFactory {
    fn open_capture(&self, sel: &MicSelection) -> Result<Box<dyn CaptureSource>, DeviceError> {
        let device = find_input(sel, self.default_input_name())?;
        Ok(Box::new(CpalCapture { device, th: None, loopback: false }))
    }
    fn open_sink(&self) -> Result<Box<dyn Sink>, DeviceError> {
        Ok(Box::new(CpalSink { device: find_sink()?, th: None }))
    }
    fn default_capture_name(&self) -> Option<String> {
        // Report the input that would actually be opened, which is never our own cable.
        let preferred = self.default_input_name();
        let names = list_inputs();
        choose_input(&names, preferred.as_deref(), &MicSelection::Default).map(|i| names[i].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    const V: &str = "CABLE Output (VB-Audio Virtual Cable)";
    #[cfg(target_os = "windows")]
    const W: &str = "cable";
    #[cfg(target_os = "macos")]
    const V: &str = "BlackHole 2ch";
    #[cfg(target_os = "macos")]
    const W: &str = "blackhole";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    const V: &str = "stillwave_mic";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    const W: &str = "stillwave";

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn virtual_cable_is_recognised() {
        #[cfg(target_os = "windows")]
        {
            assert!(is_virtual_cable("CABLE Output (VB-Audio Virtual Cable)"));
            assert!(is_virtual_cable("CABLE In 16ch (VB-Audio Virtual Cable)"));
        }
        assert!(!is_virtual_cable("Microphone (C-Media USB Headphone Set  )"));
    }

    #[test]
    fn default_input_skips_the_cable() {
        let n = names(&[V, "Headset Microphone (Jabra)", "Microphone (C-Media)"]);
        assert_eq!(choose_input(&n, Some(V), &MicSelection::Default), Some(1));
        assert_eq!(choose_input(&n, Some("Microphone (C-Media)"), &MicSelection::Default), Some(2));
        assert_eq!(choose_input(&n, None, &MicSelection::Default), Some(1));
    }

    #[test]
    fn named_input_never_matches_the_cable() {
        let n = names(&[V, "Microphone (C-Media)"]);
        assert_eq!(choose_input(&n, None, &MicSelection::Named(W.into())), None);
        assert_eq!(choose_input(&n, None, &MicSelection::Named("c-media".into())), Some(1));
        assert_eq!(choose_input(&names(&[V]), None, &MicSelection::Default), None);
    }

    #[test]
    fn the_remembered_mic_stands_in_while_the_cable_is_default() {
        let s = |n: &str| Some(n.to_string());
        assert_eq!(real_default(s(V), s("Headset")), s("Headset"));
        assert_eq!(real_default(s("USB Mic"), s("Headset")), s("USB Mic"));
        assert_eq!(real_default(s(V), None), None);
    }

    #[test]
    fn pick_by_name_is_case_insensitive_substring() {
        let names = vec!["Speakers (Realtek)".to_string(), "Cable Input (VB-Audio Virtual Cable)".to_string()];
        assert_eq!(pick_by_name(&names, "cable input"), Some(1));
        assert_eq!(pick_by_name(&names, "realtek"), Some(0));
        assert_eq!(pick_by_name(&names, "nothing"), None);
    }
}
