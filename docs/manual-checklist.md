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
| End-to-end, DeepFilterNet 3, fake devices, `out_target_frames = 2` | **50.0 ms** (target < 50; test is `#[ignore]`d) | `tests/latency.rs` |
| Same with `out_target_frames = 1` | 40 ms but **300+ underruns / 10 s** (unusable) | experiment, Task 13 |
| Soak test results | _not run yet_ | |
| Live end-to-end latency (real devices) | _not measured yet_; expect more than the fake-device figure | |

## Latency: open decision

Target is under 50 ms. With the default model the fake-device chain measures 50.0 ms
(30 ms model + 10 ms capture chunking + 10 ms output cushion). Real WASAPI shared-mode buffers add on top.
A one-frame output cushion is not viable because the sink pulls fixed 480-sample chunks at an arbitrary phase.
Options: (1) low-latency model `DeepFilterNet3_ll` (already shipped in the crate via the `default-model-ll`
feature; quality cost to be measured with the harness); (2) smaller device buffers / smaller sink chunks;
(3) accept a looser target (e.g. 70 ms, still fine for calls).
Run the ignored test with: `cargo test -p stillwave-core --test latency -- --ignored --nocapture`.
