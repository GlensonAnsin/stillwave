# Manual checklist (Phase 2 exit)

Prerequisite: install VB-Cable (https://vb-audio.com/Cable/, admin + reboot). Then `stillwave devices` must say
"VB-Cable found". Run the engine with `cargo run --release -p stillwave-cli -- run` and, in each call app, pick
**CABLE Output** as the microphone.

- [ ] Real call in Zoom, 10+ minutes, no glitches
- [ ] Real call in Google Meet
- [ ] Real call in Discord
- [ ] Mic hot-plug: unplug and replug the USB mic. Expect `event: MicLost`, then `event: MicRestored(..)`; audio resumes
- [ ] Change the Windows default microphone while running: engine follows (`MicRestored` with the new name)
- [ ] Sleep/resume: engine keeps running or reconnects
- [ ] Disable "CABLE Input" in Sound settings, then re-enable: expect `SinkLost`, then recovery
- [ ] One-hour soak: watch `underruns` (should stay ~0), memory (no growth), latency (no drift)
- [ ] Noise types: keyboard, fan, a second voice nearby
- [ ] Intensity 0 / 0.5 / 1.0 (`--intensity`) are audibly different

## Measured

| Item | Value | Where |
|---|---|---|
| Model algorithmic latency (DeepFilterNet 3) | 1440 samples = **30 ms** | `tests/denoiser_deepfilter.rs` |
| Offline real-time factor | **0.041** (AMD Ryzen 7 1700) | `docs/model-license.md` |
| Engine added latency, passthrough model, fake devices | < 35 ms (asserted) | `tests/latency.rs` |
| End-to-end, DeepFilterNet 3 standard, fake devices | **50.0 ms** (test `#[ignore]`d) | `tests/latency.rs` |
| End-to-end, DeepFilterNet 3 low-latency (`model-ll`), fake devices | **29.8 ms** (passes) | `tests/latency.rs` |
| Same with `out_target_frames = 1` | 40 ms but **300+ underruns / 10 s** (unusable) | experiment, Task 13 |
| Soak test results | _not run yet_ | |
| Live end-to-end latency (real devices) | _not measured yet_; expect more than the fake-device figure | |

## Latency: model choice

Target is under 50 ms. Build-time feature selects the model (core and CLI):

| Build | Model delay | End-to-end, fake devices | Toy-set DNSMOS / PESQ / STOI (4 clips) |
|---|---|---|---|
| `--no-default-features --features model-standard` | 30 ms | 50.0 ms (misses `< 50`) | 2.44 / 1.66 / 0.88 |
| **default (`model-ll`)** | 10 ms | **29.8 ms** | 2.42 / 1.59 / 0.90 |

The toy set is too small to judge quality; re-run `eval/run_eval.py` on the real set with both
builds before choosing a shipping default. Real WASAPI shared-mode buffers add on top of both figures.
A one-frame output cushion is not viable (40 ms but 300+ underruns / 10 s): the sink pulls fixed
480-sample chunks at an arbitrary phase.
The default is now the low-latency model (decision 2026-12-02: faster and higher scores on `docs/eval-results.md`).
Build the standard one: `cargo build --release -p stillwave-cli --no-default-features --features model-standard`.

## Phase 3: tray app

Prerequisite: VB-Cable installed; `cargo tauri build` installer or `cargo run -p stillwave-app`.

- [ ] Fresh install: app starts in tray, window opens once, power on, speaking moves "In" and "Clean" meters
- [ ] Zoom/Meet/Discord with mic set to CABLE Output: others hear the cleaned voice
- [ ] Close window: tray icon stays, call audio continues; tray "Open Stillwave" restores it
- [ ] Tray toggle and window toggle stay in sync (within 3 s)
- [ ] Tray mic submenu switches the mic; unplug/replug refreshes the list
- [ ] Intensity slider audibly changes the result at 0 / 50 / 100 %; value persists across restart
- [ ] VB-Cable missing (disable "CABLE Input"): red banner with install hint, "Check again" recovers without restarting
- [ ] Start with Windows: reboot, app starts hidden in tray, engine running
- [ ] Second launch focuses the existing window (no second instance, no second engine)
- [ ] Quit from tray ends the process (Task Manager) and releases the mic
- [ ] Corrupt `%APPDATA%\dev.stillwave.app\settings.json` (type junk): app still starts with defaults
- [ ] Uninstall removes app and autostart entry; settings file left behind is acceptable
- [ ] 1-hour soak with the window hidden: no memory growth, underruns ~0

Checked so far (automated session, no VB-Cable): app launches, tray process stays up, window renders
(dark mode, 420x680), missing-cable banner and "Check again" button appear.

## Phase 5: installer sets up the virtual mic

The NSIS installer (per-machine, asks for admin) runs `install-vbcable.ps1` after copying files. It skips if a CABLE
device exists; otherwise downloads the official VB-Cable pack from vb-audio.com, checks the setup exe's Authenticode
signature (VB-Audio's legal entity), and runs it silently. Log: `%TEMP%\stillwave-vbcable.log`.
Not yet tested on a clean PC (needs a machine without VB-Cable; a reboot may be needed before CABLE Output appears).
A custom driver is not free to ship: Windows needs a Microsoft-signed kernel driver (EV cert + Partner Center).
