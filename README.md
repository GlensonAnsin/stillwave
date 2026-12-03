<div align="center">

<img src="docs/assets/logo.png" alt="Stillwave logo" width="140" />

# Stillwave

**Real-time microphone noise cancellation for Windows 11.**
Keyboard clatter, fans and traffic stay out of your calls. Your voice stays in.

[![Release](https://img.shields.io/badge/release-v0.2.0%20pre--release-0f8f88?style=for-the-badge)](../../releases)
[![Platform](https://img.shields.io/badge/Windows-11-0f8f88?style=for-the-badge&logo=windows11&logoColor=white)](#install)
[![Latency](https://img.shields.io/badge/latency-~30%20ms-0f8f88?style=for-the-badge)](#how-it-works)
[![Built with](https://img.shields.io/badge/Rust-Tauri%202-0f8f88?style=for-the-badge&logo=rust&logoColor=white)](#build-from-source)

[Install](#install) · [How it works](#how-it-works) · [Quality](#quality) · [Build](#build-from-source) · [Limits](#known-limits)

</div>

---

## What is it?

Stillwave sits between your microphone and your call app. It cleans your voice with
[DeepFilterNet 3](https://github.com/Rikorose/DeepFilterNet), a neural noise suppressor, and shows up as a virtual
microphone (**CABLE Output**) that you select in Zoom, Meet, Discord, Teams, OBS and anything else that takes a mic.

- **Runs locally.** Audio never leaves your PC.
- **Low latency.** About 30 ms from mic to call app.
- **Lives in the tray.** One click to toggle, switch mic or quit.
- **Installs everything it needs.** The installer sets up the virtual microphone for you.

> [!NOTE]
> This is a first build (v0.2.0, pre-release). It is not yet tested in long real calls, not compared against Krisp,
> and the installer is unsigned. See [Known limits](#known-limits).

## Install

1. Download **`Stillwave_0.2.0_x64-setup.exe`** from [Releases](../../releases).
2. Run it. Windows SmartScreen warns because the installer is unsigned: click **More info → Run anyway**.
3. Accept the administrator prompt. If the virtual microphone (VB-Cable) is missing, the installer downloads it from
   vb-audio.com, verifies its signature and installs it. This needs internet, and a reboot may be needed afterwards.
4. Open **Stillwave** and choose your **real** microphone.
5. In your call app, set the microphone to **CABLE Output**.

That is all. Closing the window keeps Stillwave running in the tray.

## How it works

```mermaid
flowchart LR
    A[Real microphone] --> B[WASAPI capture]
    B --> C["DeepFilterNet 3<br/>low-latency"]
    C --> D[CABLE Input]
    D --> E[CABLE Output]
    E --> F[Zoom / Meet / Discord]
```

| Part | What it does |
|---|---|
| `stillwave-core` | Audio I/O (cpal/WASAPI), ring buffers, the engine, DeepFilterNet 3 via the `deep_filter` crate (tract runtime) |
| `stillwave-cli` | `devices`, `denoise` and `run` commands for testing and scripting |
| `stillwave-app` | Tauri 2 tray app with a small vanilla-JS UI, autostart and single-instance |
| `eval/` | Python harness scoring DNSMOS, PESQ and STOI |

Settings live in `%APPDATA%\dev.stillwave.app\settings.json`. Stillwave never captures the CABLE endpoint itself,
so it cannot feed back into itself.

### Models

| Feature | Algorithmic latency | End to end | Notes |
|---|---|---|---|
| `model-ll` (default) | 10 ms | ~30 ms | Scored higher in our tests |
| `model-standard` | 30 ms | ~50 ms | Larger context |

## Quality

Measured offline on 130 mixes (13 noise classes, SNR −5 to 15 dB). Higher is better on all three metrics.

| Metric | Noisy input | Upstream defaults | **Stillwave (tuned)** |
|---|---|---|---|
| DNSMOS OVRL | 2.02 | 2.61 | **2.95** |
| PESQ (wideband) | 1.39 | 1.74 | **2.46** |
| STOI | 0.821 | 0.886 | **0.907** |

Every one of the 13 classes improved against the upstream defaults. The weakest case is competing voices (babble).

<details>
<summary>What was tuned and how far to trust it</summary>

Attenuation limit 40 dB, no muting of "no speech" frames, deep filtering always on, post-filter off. The set was
used for both tuning and measuring, so treat the numbers as indicative, not as a benchmark. Noise comes from ESC-50
(CC BY-NC) plus synthetic babble, speech from LibriSpeech. Full details:
[phase4-tuning](docs/phase4-tuning.md) and [eval-results](docs/eval-results.md).

</details>

## Build from source

Requirements: Windows 11, Rust (pinned in `rust-toolchain.toml`), Node.js, Python 3 for the eval harness.

```powershell
cargo build --release                          # core, CLI and app
cargo install tauri-cli --version "^2" --locked
cd crates/stillwave-app; cargo tauri build     # installer in target/release/bundle/nsis
scripts/ci.ps1                                 # tests, build, UI tests, eval regression if data exists
```

```powershell
stillwave devices                       # list audio devices
stillwave denoise in.wav out.wav        # offline denoise
stillwave run                           # live: mic -> CABLE Input
```

<details>
<summary>Evaluation data</summary>

The data is not in the repo. Fetch it with `python scripts/fetch_eval_data.py`, build the set with
`eval/build_set.py`, then score with `eval/run_eval.py`.

</details>

## Known limits

- Windows 11 only. The installer is unsigned.
- Needs VB-Cable as the virtual microphone (installed for you). Shipping our own driver would need a
  Microsoft-signed kernel driver, which is not free.
- The intensity slider only changes the wet/dry mix.
- Pauses between words are not hard-muted, so faint residual noise can be audible in gaps.
- Not yet verified on a clean PC, in long calls, or against Krisp.
- Model weights licence is unresolved ([model-license](docs/model-license.md)). Keep the repository private until it is.

## Docs

[Design spec](docs/superpowers/specs/2026-12-01-noise-cancelling-app-design.md) ·
[Manual test checklist](docs/manual-checklist.md) ·
[Krisp comparison plan](docs/krisp-comparison.md)

## Licence and credits

Stillwave's own licence is not chosen yet. Built on [DeepFilterNet](https://github.com/Rikorose/DeepFilterNet)
(MIT / Apache-2.0; see [model-license](docs/model-license.md) for the weights). The virtual microphone is
[VB-Cable](https://vb-audio.com/Cable/) by VB-Audio, which is not redistributed here.

<div align="center">

<sub>Stillwave · quiet in, clear out</sub>

</div>
