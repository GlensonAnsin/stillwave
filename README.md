# Stillwave

Real-time noise cancellation for your microphone on Windows 11, in the spirit of Krisp. Stillwave cleans up your mic
with [DeepFilterNet 3](https://github.com/Rikorose/DeepFilterNet) and exposes the result as a virtual microphone
("CABLE Output") that you pick in Zoom, Meet, Discord, Teams, OBS and so on.

> Status: first build (0.2.0, pre-release). Not yet tested in long real calls, not compared against Krisp, and the
> installer is unsigned. See [Known limits](#known-limits).

## Install

1. Download `Stillwave_0.2.0_x64-setup.exe` from the [Releases](../../releases) page.
2. Run it. SmartScreen will warn because the installer is unsigned: choose **More info > Run anyway**.
3. Accept the administrator prompt. If the VB-Cable virtual microphone is missing, the installer downloads it from
   vb-audio.com, checks its signature and installs it. This needs internet. A reboot may be needed before the
   device appears.
4. Open Stillwave from the Start menu or tray. Choose your **real** microphone in the app.
5. In your call app, set the microphone to **CABLE Output**.

Stillwave lives in the system tray. Closing the window keeps it running; use the tray menu to toggle, switch mic or quit.

## How it works

```
real mic -> WASAPI capture -> DeepFilterNet 3 (low-latency) -> CABLE Input -> "CABLE Output" -> your call app
```

- Rust core: cpal/WASAPI I/O, ring buffers, DeepFilterNet 3 through the `deep_filter` crate (tract runtime).
- Tauri 2 tray app with a small vanilla-JS UI. Settings are saved in `%APPDATA%\dev.stillwave.app\settings.json`.
- Latency: about 30 ms end to end with the default low-latency model (50 ms with `model-standard`).
- Stillwave never captures the CABLE endpoint itself, so it cannot feed back into itself.

## Quality

Measured offline on 130 mixes (13 noise classes, SNR -5 to 15 dB), mean over all mixes:

| | DNSMOS | PESQ | STOI |
|---|---|---|---|
| Noisy input | 2.02 | 1.39 | 0.821 |
| Stillwave (tuned) | 2.95 | 2.46 | 0.907 |

Tuned and measured on the same set, so treat it as indicative. The weakest case is competing voices (babble).
Details: [eval-results](docs/eval-results.md), [phase4-tuning](docs/phase4-tuning.md).

## Build from source

Requirements: Windows 11, Rust (see `rust-toolchain.toml`), Node.js, Python 3 for the eval harness.

```powershell
cargo build --release                 # core, CLI and app
cargo install tauri-cli --version "^2" --locked
cd crates/stillwave-app; cargo tauri build   # NSIS installer in target/release/bundle/nsis
scripts/ci.ps1                         # tests, build, format.js tests, eval regression if data exists
```

CLI: `stillwave devices`, `stillwave denoise in.wav out.wav`, `stillwave run`. Cargo features: `model-ll` (default),
`model-standard`.

Evaluation data is not in the repo: `python scripts/fetch_eval_data.py`, then `eval/build_set.py`, then `eval/run_eval.py`.

## Known limits

- Windows 11 only. The installer is unsigned.
- Needs VB-Cable as the virtual microphone (installed for you). A custom driver would need a Microsoft-signed kernel
  driver, which is not free.
- The intensity slider only changes the wet/dry mix.
- Pauses between words are not hard-muted, so faint residual noise can be audible in gaps.
- Model weights licence is unresolved ([model-license](docs/model-license.md)). Keep the repository private until it is.
- Evaluation noise comes from ESC-50 (CC BY-NC) and is for personal evaluation only.

## Docs

[Spec](docs/superpowers/specs/2026-12-01-noise-cancelling-app-design.md) · [Manual test checklist](docs/manual-checklist.md) ·
[Krisp comparison plan](docs/krisp-comparison.md)

## Licence and credits

Licence for Stillwave's own code: not yet chosen. DeepFilterNet is MIT/Apache-2.0; its pretrained weights come with the
`deep_filter` crate (see docs/model-license.md). VB-Cable is donationware by VB-Audio and is not redistributed here.
