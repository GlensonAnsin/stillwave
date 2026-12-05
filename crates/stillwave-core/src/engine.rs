use crate::denoiser::Denoiser;
use crate::device::*;
use crate::drift::{DriftController, DriftReader};
use crate::frame::FRAME;
use crate::guard::FallbackGuard;
use crate::mixer::Mixer;
use crate::stats::{Stats, StatsSnapshot};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    MicLost,
    MicRestored(String),
    SinkLost,
    FellBackToPassthrough,
    ModelRecovered,
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub mic: MicSelection,
    pub intensity: f32,
    pub enabled: bool,
    /// Output buffer target in 10 ms frames (the "buffer size" advanced setting).
    pub out_target_frames: usize,
    /// Post-filter strength passed to the denoiser (0.0 = off).
    pub post_filter: f32,
}
impl Default for EngineConfig {
    fn default() -> Self {
        Self { mic: MicSelection::Default, intensity: 1.0, enabled: true, out_target_frames: 2, post_filter: 0.0 }
    }
}

pub(crate) struct Control {
    pub enabled: AtomicBool,
    pub intensity: AtomicU32, // f32 bits
    pub post_filter: AtomicU32, // f32 bits
    pub stop: AtomicBool,
    pub mic: Mutex<MicSelection>,
}

pub(crate) enum Cmd {
    CaptureLost,
    SinkLost,
    SetMic,
    Stop,
}

/// Windows' default timer tick is ~15.6 ms, which makes `sleep(1 ms)` in the processing loop
/// add up to ~15 ms of latency and jitter. Request 1 ms resolution while an engine is alive.
struct TimerGuard;

#[cfg(windows)]
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(period_ms: u32) -> u32;
    fn timeEndPeriod(period_ms: u32) -> u32;
}

#[cfg(windows)]
#[repr(C)]
struct PowerThrottling {
    version: u32,
    control_mask: u32,
    state_mask: u32,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn GetCurrentThread() -> isize;
    fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    fn SetProcessInformation(process: isize, class: i32, info: *const PowerThrottling, size: u32) -> i32;
}

/// Windows 11 puts hidden or minimised apps into "efficiency mode" (low-power cores, coarse
/// timers), which is exactly what a tray app that does real-time audio must not be.
#[cfg(windows)]
fn opt_out_of_power_throttling() {
    // ProcessPowerThrottling = 4; control bits: EXECUTION_SPEED (1) | IGNORE_TIMER_RESOLUTION (4);
    // a state mask of 0 means "do not throttle".
    let info = PowerThrottling { version: 1, control_mask: 1 | 4, state_mask: 0 };
    unsafe {
        SetProcessInformation(GetCurrentProcess(), 4, &info, std::mem::size_of::<PowerThrottling>() as u32);
    }
}

/// Keeps the model thread from being pre-empted by ordinary work, which would show up as a
/// slow frame and trip the fallback.
fn raise_audio_thread_priority() {
    #[cfg(windows)]
    unsafe {
        SetThreadPriority(GetCurrentThread(), 2); // THREAD_PRIORITY_HIGHEST
    }
}

impl TimerGuard {
    fn new() -> Self {
        #[cfg(windows)]
        {
            opt_out_of_power_throttling();
            unsafe {
                timeBeginPeriod(1);
            }
        }
        TimerGuard
    }
}

impl Drop for TimerGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            timeEndPeriod(1);
        }
    }
}

pub struct Engine {
    _timer: TimerGuard,
    ctl: Arc<Control>,
    stats: Arc<Stats>,
    cmd_tx: Sender<Cmd>,
    proc: Option<JoinHandle<()>>,
    sup: Option<JoinHandle<()>>,
}

const RING_FRAMES: usize = 16;

impl Engine {
    /// Fails only if the sink (virtual cable) cannot be opened; a missing mic is retried.
    pub fn start(
        factory: Box<dyn DeviceFactory>,
        denoiser: Box<dyn Denoiser>,
        cfg: EngineConfig,
    ) -> Result<(Engine, Receiver<EngineEvent>), DeviceError> {
        let timer = TimerGuard::new();
        let ctl = Arc::new(Control {
            enabled: AtomicBool::new(cfg.enabled),
            intensity: AtomicU32::new(cfg.intensity.to_bits()),
            post_filter: AtomicU32::new(cfg.post_filter.to_bits()),
            stop: AtomicBool::new(false),
            mic: Mutex::new(cfg.mic.clone()),
        });
        let stats = Arc::new(Stats::default());
        stats.latency_samples.store(denoiser.latency_samples() as u32, Relaxed);
        let (ev_tx, ev_rx) = channel();
        let (cmd_tx, cmd_rx) = channel();
        let (in_tx, in_rx) = channel::<HeapCons<f32>>();
        let (out_tx, out_rx) = channel::<HeapProd<f32>>();

        // The sink is mandatory: open it now so a missing VB-Cable is reported to the caller.
        let mut sink = factory.open_sink()?;
        let out_prod = start_sink(&mut *sink, &stats, cfg.out_target_frames, cmd_tx.clone())?;
        out_tx.send(out_prod).ok();

        let proc = {
            let (ctl, stats, ev_tx) = (ctl.clone(), stats.clone(), ev_tx.clone());
            std::thread::Builder::new()
                .name("stillwave-process".into())
                .spawn(move || {
                    raise_audio_thread_priority();
                    process_loop(denoiser, ctl, stats, ev_tx, in_rx, out_rx)
                })
                .expect("spawn process thread")
        };
        let sup = {
            let (ctl, stats, cmd_tx2) = (ctl.clone(), stats.clone(), cmd_tx.clone());
            let target_frames = cfg.out_target_frames;
            std::thread::Builder::new()
                .name("stillwave-supervisor".into())
                .spawn(move || {
                    supervise(factory, sink, ctl, stats, target_frames, cmd_tx2, cmd_rx, ev_tx, in_tx, out_tx)
                })
                .expect("spawn supervisor thread")
        };
        Ok((Engine { _timer: timer, ctl, stats, cmd_tx, proc: Some(proc), sup: Some(sup) }, ev_rx))
    }

    pub fn set_enabled(&self, on: bool) {
        self.ctl.enabled.store(on, Relaxed);
    }
    pub fn set_intensity(&self, v: f32) {
        self.ctl.intensity.store(v.clamp(0.0, 1.0).to_bits(), Relaxed);
    }
    pub fn set_post_filter(&self, beta: f32) {
        self.ctl.post_filter.store(beta.clamp(0.0, 1.0).to_bits(), Relaxed);
    }
    pub fn set_mic(&self, sel: MicSelection) {
        *self.ctl.mic.lock().unwrap() = sel;
        let _ = self.cmd_tx.send(Cmd::SetMic);
    }
    pub fn stats(&self) -> StatsSnapshot {
        self.stats.snapshot()
    }
    pub fn stop(mut self) {
        self.ctl.stop.store(true, Relaxed);
        let _ = self.cmd_tx.send(Cmd::Stop);
        if let Some(h) = self.sup.take() {
            let _ = h.join();
        }
        if let Some(h) = self.proc.take() {
            let _ = h.join();
        }
    }
}

/// Starts the sink with a pull callback owning the output ring's consumer; returns the producer.
fn start_sink(
    sink: &mut dyn Sink,
    stats: &Arc<Stats>,
    target_frames: usize,
    cmd_tx: Sender<Cmd>,
) -> Result<HeapProd<f32>, DeviceError> {
    let rb = HeapRb::<f32>::new(FRAME * RING_FRAMES);
    let (prod, mut cons) = rb.split();
    let target = FRAME * target_frames.max(1);
    let stats = stats.clone();
    let mut reader = DriftReader::new();
    let mut ctl = DriftController::new(target);
    let mut primed = false;
    sink.start(
        Box::new(move |out: &mut [f32]| {
            let fill = cons.occupied_len();
            if !primed {
                if fill < target {
                    out.fill(0.0);
                    return;
                }
                primed = true;
            }
            let ratio = ctl.update(fill);
            let n = reader.read(&mut cons, out, ratio);
            if n < out.len() {
                out[n..].fill(0.0);
                stats.underruns.fetch_add(1, Relaxed);
                primed = false; // re-prime to avoid stutter
            }
            stats.set_output_peak(out.iter().fold(0.0f32, |m, v| m.max(v.abs())));
        }),
        Box::new(move |_e| {
            let _ = cmd_tx.send(Cmd::SinkLost);
        }),
    )?;
    Ok(prod)
}

fn process_loop(
    mut den: Box<dyn Denoiser>,
    ctl: Arc<Control>,
    stats: Arc<Stats>,
    ev: Sender<EngineEvent>,
    in_rx: Receiver<HeapCons<f32>>,
    out_rx: Receiver<HeapProd<f32>>,
) {
    let mut mixer = Mixer::new(den.latency_samples());
    let mut guard = FallbackGuard::new(8_000);
    let (mut cons, mut prod): (Option<HeapCons<f32>>, Option<HeapProd<f32>>) = (None, None);
    let (mut inb, mut wet, mut mixed) = ([0f32; FRAME], [0f32; FRAME], [0f32; FRAME]);
    let mut was_bypassing = false;
    let mut applied_pf = u32::MAX; // NaN bit pattern: forces the first apply
    while !ctl.stop.load(Relaxed) {
        while let Ok(c) = in_rx.try_recv() {
            cons = Some(c);
        }
        while let Ok(p) = out_rx.try_recv() {
            prod = Some(p);
        }
        let (Some(c), Some(p)) = (cons.as_mut(), prod.as_mut()) else {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        };
        if c.occupied_len() < FRAME {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        c.pop_slice(&mut inb);
        stats.set_input_peak(inb.iter().fold(0.0f32, |m, v| m.max(v.abs())));

        let pf = ctl.post_filter.load(Relaxed);
        if pf != applied_pf {
            den.set_post_filter(f32::from_bits(pf));
            applied_pf = pf;
        }
        let enabled = ctl.enabled.load(Relaxed);
        let bypass = !enabled || guard.begin_frame();
        let mut intensity = f32::from_bits(ctl.intensity.load(Relaxed));
        if bypass {
            intensity = 0.0; // mixer still delays dry by the model latency: no jump when toggling
            wet.fill(0.0);
        } else {
            let t = Instant::now();
            if den.process(&inb, &mut wet).is_err() {
                wet.copy_from_slice(&inb);
            }
            let us = t.elapsed().as_micros().min(u32::MAX as u128) as u32;
            stats.frame_us.store(us, Relaxed);
            if guard.end_frame(us) {
                let _ = ev.send(EngineEvent::FellBackToPassthrough);
            }
        }
        let bypassing_now = guard.is_bypassing();
        if was_bypassing && !bypassing_now {
            let _ = ev.send(EngineEvent::ModelRecovered);
        }
        was_bypassing = bypassing_now;
        stats.passthrough.store(!enabled || bypassing_now, Relaxed);

        mixer.process(&inb, &wet, intensity, &mut mixed);
        if p.vacant_len() >= FRAME {
            p.push_slice(&mixed);
        } else {
            stats.overruns.fetch_add(1, Relaxed);
        }
    }
}

/// Supervisor: owns the devices. Reconnects a lost mic every second, follows the default
/// device while `MicSelection::Default`, handles `set_mic`, and retries a lost sink.
#[allow(clippy::too_many_arguments)]
fn supervise(
    factory: Box<dyn DeviceFactory>,
    mut sink: Box<dyn Sink>,
    ctl: Arc<Control>,
    stats: Arc<Stats>,
    target_frames: usize,
    cmd_tx: Sender<Cmd>,
    cmd_rx: Receiver<Cmd>,
    ev: Sender<EngineEvent>,
    in_tx: Sender<HeapCons<f32>>,
    out_tx: Sender<HeapProd<f32>>,
) {
    let tick = Duration::from_secs(1);
    let mut capture: Option<Box<dyn CaptureSource>> = None;
    let mut sink_ok = true;
    let mut announced_lost = false;
    let mut last_default = factory.default_capture_name();

    // (Re)opens the mic; emits MicRestored on success, MicLost once on failure.
    let reopen = |capture: &mut Option<Box<dyn CaptureSource>>, announced_lost: &mut bool| {
        if let Some(mut c) = capture.take() {
            c.stop();
        }
        match open_capture(&*factory, &ctl, &in_tx, &cmd_tx) {
            Some(c) => {
                *capture = Some(c);
                let name = match &*ctl.mic.lock().unwrap() {
                    MicSelection::Named(n) => n.clone(),
                    MicSelection::Default => factory.default_capture_name().unwrap_or_default(),
                };
                let _ = ev.send(EngineEvent::MicRestored(name));
                *announced_lost = false;
            }
            None => {
                if !*announced_lost {
                    let _ = ev.send(EngineEvent::MicLost);
                    *announced_lost = true;
                }
            }
        }
    };

    // Initial open: a clean start does not announce "restored".
    match open_capture(&*factory, &ctl, &in_tx, &cmd_tx) {
        Some(c) => capture = Some(c),
        None => {
            let _ = ev.send(EngineEvent::MicLost);
            announced_lost = true;
        }
    }

    loop {
        match cmd_rx.recv_timeout(tick) {
            Ok(Cmd::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Cmd::CaptureLost) => {
                if let Some(mut c) = capture.take() {
                    c.stop();
                }
                if !announced_lost {
                    let _ = ev.send(EngineEvent::MicLost);
                    announced_lost = true;
                }
            }
            Ok(Cmd::SetMic) => reopen(&mut capture, &mut announced_lost),
            Ok(Cmd::SinkLost) => {
                sink.stop();
                sink_ok = false;
                let _ = ev.send(EngineEvent::SinkLost);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        // Periodic work (also runs after every command).
        if capture.is_none() {
            reopen(&mut capture, &mut announced_lost);
        } else if *ctl.mic.lock().unwrap() == MicSelection::Default {
            let now = factory.default_capture_name();
            if now != last_default {
                last_default = now;
                reopen(&mut capture, &mut announced_lost);
            }
        }
        if !sink_ok {
            if let Ok(mut s) = factory.open_sink() {
                if let Ok(p) = start_sink(&mut *s, &stats, target_frames, cmd_tx.clone()) {
                    let _ = out_tx.send(p);
                    sink = s;
                    sink_ok = true;
                }
            }
        }
    }
    if let Some(mut c) = capture {
        c.stop();
    }
    sink.stop();
}

fn open_capture(
    factory: &dyn DeviceFactory,
    ctl: &Control,
    in_tx: &Sender<HeapCons<f32>>,
    cmd_tx: &Sender<Cmd>,
) -> Option<Box<dyn CaptureSource>> {
    let sel = ctl.mic.lock().unwrap().clone();
    let mut cap = factory.open_capture(&sel).ok()?;
    let rb = HeapRb::<f32>::new(FRAME * RING_FRAMES);
    let (mut prod, cons) = rb.split();
    let tx = cmd_tx.clone();
    cap.start(
        Box::new(move |samples: &[f32]| {
            let _ = prod.push_slice(samples); // full ring => drop (processing thread is behind)
        }),
        Box::new(move |_e| {
            let _ = tx.send(Cmd::CaptureLost);
        }),
    )
    .ok()?;
    in_tx.send(cons).ok()?;
    Some(cap)
}
