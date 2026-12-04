//! A phone streaming its microphone over the network, presented to the engine as one more capture source.
//!
//! The network side (see the `stillwave-phone` crate) calls [`PhoneHub::connect`] when a phone joins and feeds the
//! returned [`PhoneSession`] with PCM. The engine opens a [`PhoneCapture`] through [`WithPhone`] when the user picks
//! the "Phone: <name>" microphone, so no engine code knows about networks.

use crate::device::*;
use crate::frame::{FRAME, SAMPLE_RATE};
use crate::normalize::{NormalizeError, Normalizer};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Prefix of the microphone name shown in the mic list.
pub const MIC_PREFIX: &str = "Phone: ";

/// Audio queued beyond this is dropped (oldest first) so a stalled engine cannot add unbounded delay.
const MAX_QUEUED: usize = SAMPLE_RATE as usize; // 1 s

#[derive(Default)]
struct State {
    name: Option<String>,
    generation: u64,
    queue: VecDeque<f32>,
    dropped: u64,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    /// The phone is also playing the computer's sound.
    speaker: std::sync::atomic::AtomicBool,
}

#[derive(Clone, Default)]
pub struct PhoneHub {
    shared: Arc<Shared>,
}

impl PhoneHub {
    pub fn new() -> Self {
        Self::default()
    }

    /// A phone joined. Any earlier phone is replaced (its session stops delivering audio).
    pub fn connect(&self, name: &str, in_rate: u32) -> Result<PhoneSession, NormalizeError> {
        let norm = Normalizer::new(in_rate, 1)?;
        let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        st.generation += 1;
        st.name = Some(clean_name(name));
        st.queue.clear();
        let generation = st.generation;
        drop(st);
        self.shared.wake.notify_all();
        Ok(PhoneSession { shared: self.shared.clone(), generation, norm, scratch: Vec::new() })
    }

    /// Name of the connected phone, if any.
    pub fn connected_name(&self) -> Option<String> {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).name.clone()
    }

    /// Entries to add to the microphone list.
    pub fn mics(&self) -> Vec<String> {
        self.connected_name().map(|n| vec![format!("{MIC_PREFIX}{n}")]).unwrap_or_default()
    }

    pub fn set_speaker_active(&self, on: bool) {
        self.shared.speaker.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn speaker_active(&self) -> bool {
        self.shared.speaker.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Samples dropped because the engine did not keep up.
    pub fn dropped_samples(&self) -> u64 {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).dropped
    }
}

fn clean_name(n: &str) -> String {
    let t: String = n.chars().filter(|c| !c.is_control()).take(40).collect();
    let t = t.trim();
    if t.is_empty() {
        "phone".into()
    } else {
        t.to_string()
    }
}

/// The sending side of one connected phone. Dropping it disconnects the phone.
pub struct PhoneSession {
    shared: Arc<Shared>,
    generation: u64,
    norm: Normalizer,
    scratch: Vec<f32>,
}

impl PhoneSession {
    /// Little-endian signed 16-bit mono PCM at the rate given to `connect`.
    pub fn push_i16_le(&mut self, bytes: &[u8]) {
        let samples: Vec<f32> =
            bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        self.push_f32(&samples);
    }

    pub fn push_f32(&mut self, mono: &[f32]) {
        self.scratch.clear();
        self.norm.push(mono, &mut self.scratch);
        if self.scratch.is_empty() {
            return;
        }
        let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.generation != self.generation {
            return; // replaced by a newer phone
        }
        st.queue.extend(self.scratch.iter().copied());
        let over = st.queue.len().saturating_sub(MAX_QUEUED);
        if over > 0 {
            st.queue.drain(..over);
            st.dropped += over as u64;
        }
        drop(st);
        self.shared.wake.notify_all();
    }
}

impl Drop for PhoneSession {
    fn drop(&mut self) {
        let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.generation == self.generation {
            st.name = None;
            st.queue.clear();
        }
        drop(st);
        self.shared.wake.notify_all();
    }
}

/// Capture source reading what the phone sends. Reports `Lost` when the phone goes away.
pub struct PhoneCapture {
    hub: PhoneHub,
    generation: u64,
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl PhoneCapture {
    fn new(hub: PhoneHub, generation: u64) -> Self {
        Self { hub, generation, stop: Arc::new(false.into()), handle: None }
    }
}

impl CaptureSource for PhoneCapture {
    fn start(&mut self, mut push: PushFn, mut on_error: ErrorFn) -> Result<(), DeviceError> {
        use std::sync::atomic::Ordering::SeqCst;
        let (shared, generation, stop) = (self.hub.shared.clone(), self.generation, self.stop.clone());
        self.handle = Some(std::thread::spawn(move || {
            let mut frame = vec![0.0f32; FRAME];
            loop {
                let mut st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                while !stop.load(SeqCst) && st.generation == generation && st.name.is_some() && st.queue.len() < FRAME {
                    st = shared.wake.wait_timeout(st, Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
                }
                if stop.load(SeqCst) {
                    return;
                }
                if st.generation != generation || st.name.is_none() {
                    drop(st);
                    on_error(DeviceError::Lost);
                    return;
                }
                for s in frame.iter_mut() {
                    *s = st.queue.pop_front().unwrap_or(0.0);
                }
                drop(st);
                push(&frame);
            }
        }));
        Ok(())
    }

    fn stop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        self.hub.shared.wake.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Wraps a real device factory and adds the phone as a selectable microphone.
pub struct WithPhone<F> {
    pub inner: F,
    pub hub: PhoneHub,
}

pub fn is_phone_selection(name: &str) -> bool {
    name.to_lowercase().starts_with(&MIC_PREFIX.to_lowercase())
}

impl<F: DeviceFactory> DeviceFactory for WithPhone<F> {
    fn open_capture(&self, sel: &MicSelection) -> Result<Box<dyn CaptureSource>, DeviceError> {
        if let MicSelection::Named(n) = sel {
            if is_phone_selection(n) {
                let st = self.hub.shared.state.lock().unwrap_or_else(|e| e.into_inner());
                return match st.name {
                    Some(_) => Ok(Box::new(PhoneCapture::new(self.hub.clone(), st.generation))),
                    None => Err(DeviceError::NotFound("phone (not connected)".into())),
                };
            }
        }
        self.inner.open_capture(sel)
    }

    fn open_sink(&self) -> Result<Box<dyn Sink>, DeviceError> {
        self.inner.open_sink()
    }

    fn default_capture_name(&self) -> Option<String> {
        self.inner.default_capture_name()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn i16_bytes(n: usize) -> Vec<u8> {
        (0..n).flat_map(|i| (((i % 100) as i16 - 50) * 300).to_le_bytes()).collect()
    }

    fn collect(hub: &PhoneHub, gen: u64, want: usize) -> (Vec<f32>, Receiver) {
        let mut cap = PhoneCapture::new(hub.clone(), gen);
        let (tx, rx) = channel::<Vec<f32>>();
        let (etx, erx) = channel::<DeviceError>();
        cap.start(Box::new(move |f| drop(tx.send(f.to_vec()))), Box::new(move |e| drop(etx.send(e)))).unwrap();
        let mut got = Vec::new();
        while got.len() < want {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(f) => got.extend(f),
                Err(_) => break,
            }
        }
        (got, Receiver { cap, erx })
    }

    struct Receiver {
        cap: PhoneCapture,
        erx: std::sync::mpsc::Receiver<DeviceError>,
    }

    #[test]
    fn audio_flows_from_phone_to_capture() {
        let hub = PhoneHub::new();
        let mut s = hub.connect("Pixel 7", 48_000).unwrap();
        assert_eq!(hub.mics(), vec!["Phone: Pixel 7".to_string()]);
        s.push_i16_le(&i16_bytes(4_800));
        let gen = hub.shared.state.lock().unwrap().generation;
        let (got, mut r) = collect(&hub, gen, 4_800);
        r.cap.stop();
        assert_eq!(got.len(), 4_800);
        assert!(got.iter().any(|v| v.abs() > 0.1));
    }

    #[test]
    fn other_rates_are_converted_to_48k() {
        let hub = PhoneHub::new();
        let mut s = hub.connect("iPhone", 44_100).unwrap();
        for _ in 0..20 {
            s.push_i16_le(&i16_bytes(4_410)); // 100 ms each at 44.1 kHz
        }
        let n = hub.shared.state.lock().unwrap().queue.len();
        // 2 s in -> about 96k out, capped at 1 s of queue
        assert!(n >= 40_000 && n <= SAMPLE_RATE as usize, "queued {n}");
        assert!(hub.dropped_samples() > 0);
    }

    #[test]
    fn disconnect_is_reported_as_lost() {
        let hub = PhoneHub::new();
        let s = hub.connect("Pixel", 48_000).unwrap();
        let gen = hub.shared.state.lock().unwrap().generation;
        let (_, r) = collect(&hub, gen, 0);
        drop(s);
        assert_eq!(r.erx.recv_timeout(Duration::from_secs(2)), Ok(DeviceError::Lost));
        assert!(hub.mics().is_empty());
    }

    #[test]
    fn a_new_phone_replaces_the_old_one() {
        let hub = PhoneHub::new();
        let mut old = hub.connect("Old", 48_000).unwrap();
        let _new = hub.connect("New", 48_000).unwrap();
        old.push_i16_le(&i16_bytes(480));
        assert_eq!(hub.shared.state.lock().unwrap().queue.len(), 0);
        drop(old); // must not disconnect the new phone
        assert_eq!(hub.connected_name().as_deref(), Some("New"));
    }

    #[test]
    fn names_are_sanitised() {
        let hub = PhoneHub::new();
        let _s = hub.connect("  \u{7}Evil\nPhone  ", 48_000).unwrap();
        assert_eq!(hub.connected_name().as_deref(), Some("EvilPhone"));
        let _t = hub.connect("\n\n", 48_000).unwrap();
        assert_eq!(hub.connected_name().as_deref(), Some("phone"));
    }

    struct NoDevices;
    impl DeviceFactory for NoDevices {
        fn open_capture(&self, _: &MicSelection) -> Result<Box<dyn CaptureSource>, DeviceError> {
            Err(DeviceError::NotFound("inner".into()))
        }
        fn open_sink(&self) -> Result<Box<dyn Sink>, DeviceError> {
            Err(DeviceError::NotFound("inner sink".into()))
        }
        fn default_capture_name(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn factory_offers_the_phone_only_while_connected() {
        let hub = PhoneHub::new();
        let f = WithPhone { inner: NoDevices, hub: hub.clone() };
        let sel = MicSelection::Named("Phone: Pixel".into());
        assert!(matches!(f.open_capture(&sel), Err(DeviceError::NotFound(m)) if m.contains("phone")));
        let _s = hub.connect("Pixel", 48_000).unwrap();
        assert!(f.open_capture(&sel).is_ok());
        // other selections still go to the real devices
        assert!(matches!(f.open_capture(&MicSelection::Default), Err(DeviceError::NotFound(m)) if m == "inner"));
    }
}
