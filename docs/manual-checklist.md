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
| default (`model-standard`) | 30 ms | 50.0 ms (misses `< 50`) | 2.44 / 1.66 / 0.88 |
| `--no-default-features --features model-ll` | 10 ms | **29.8 ms** | 2.42 / 1.59 / 0.90 |

The toy set is too small to judge quality; re-run `eval/run_eval.py` on the real set with both
builds before choosing a shipping default. Real WASAPI shared-mode buffers add on top of both figures.
A one-frame output cushion is not viable (40 ms but 300+ underruns / 10 s): the sink pulls fixed
480-sample chunks at an arbitrary phase.
Build the low-latency CLI: `cargo build --release -p stillwave-cli --no-default-features --features model-ll`.
