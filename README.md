<div align="center">

<img src="docs/assets/logo.png" alt="Stillwave logo" width="140" />

# Stillwave

**Real-time microphone noise cancellation for Windows, macOS and Linux.**
Keyboard clatter, fans and traffic stay out of your calls. Your voice stays in.

[![Release](https://img.shields.io/badge/release-v1.1.1-0f8f88?style=for-the-badge)](../../releases)
[![Platform](https://img.shields.io/badge/Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-0f8f88?style=for-the-badge)](#install)
[![Latency](https://img.shields.io/badge/latency-~30%20ms-0f8f88?style=for-the-badge)](#how-it-works)
[![Built with](https://img.shields.io/badge/Rust-Tauri%202-0f8f88?style=for-the-badge&logo=rust&logoColor=white)](#build-from-source)

[Install](#install) · [Phone mic](#use-your-phone-as-a-microphone) · [How it works](#how-it-works) · [Quality](#quality) · [Build](#build-from-source) · [What's new](#whats-new) · [Limits](#known-limits)

</div>

---

## What is it?

Stillwave sits between your microphone and your call app. It cleans your voice with
[DeepFilterNet 3](https://github.com/Rikorose/DeepFilterNet), a neural noise suppressor, and shows up as a virtual
microphone that you select in Zoom, Meet, Discord, Teams, OBS and anything else that takes a mic.

- **Runs locally.** Audio never leaves your PC.
- **Low latency.** About 30 ms from mic to call app.
- **Windows, macOS and Linux.** Apple Silicon and Intel Macs both have a build.
- **Phone as a microphone and speaker.** Scan a QR code and your phone's mic is cleaned too, and it can play your computer's sound as a wireless headset. No app on the phone.
- **Updates itself.** Stillwave tells you when a new version is out and installs it with one click.
- **Lives in the tray.** One click to toggle, switch mic or quit.
- **Installs everything it needs.** The Windows installer sets up the virtual microphone for you.

## Install

Downloads are on the [Releases](../../releases) page. Every OS needs a virtual microphone, because that is the only
way an app can appear as a mic.

| OS | Virtual microphone | Pick this mic in your call app |
|---|---|---|
| Windows 10 / 11 | VB-Cable, installed for you by the installer | `CABLE Output` |
| macOS | BlackHole 2ch (`brew install blackhole-2ch`) | `BlackHole 2ch` |
| Linux | Created by Stillwave itself via PipeWire/PulseAudio, no driver | `Stillwave Mic` |

| OS | File on the [Releases](../../releases) page |
|---|---|
| Windows 10 / 11 | `Stillwave_<version>_x64-setup.exe` |
| macOS, Apple Silicon (M1 and later) | `Stillwave_<version>_aarch64.dmg` |
| macOS, Intel | `Stillwave_<version>_x64.dmg` |
| Linux | `Stillwave_<version>_amd64.deb` or `Stillwave_<version>_amd64.AppImage` |

### Windows

1. Download `Stillwave_<version>_x64-setup.exe` and run it. SmartScreen warns because it is unsigned: **More info → Run anyway**.
2. Accept the administrator prompt. If VB-Cable is missing, the installer downloads it from vb-audio.com, verifies
   its signature and installs it (needs internet; a reboot may be needed).
3. Open **Stillwave** and choose your **real** microphone. While noise removal is on, Stillwave makes `CABLE Output`
   the Windows default mic, so apps set to **Default** need no setup; in apps where you picked a specific mic, choose
   `CABLE Output`. Your previous default comes back when you turn noise removal off or quit. You can switch this off
   in Settings.

### macOS

1. Run `brew install blackhole-2ch`, then log out and in.
2. Open the `.dmg` (`aarch64` for Apple Silicon, `x64` for Intel Macs) and drag Stillwave to Applications. It is unsigned: right-click it and choose **Open** the first time.
3. Allow microphone access, pick your real mic in Stillwave and `BlackHole 2ch` in your call app.

### Linux

1. Needs PipeWire with `pipewire-pulse` (default on current Fedora, Ubuntu and Debian) or PulseAudio, plus `pactl`.
2. Install the `.deb` (`sudo apt install ./Stillwave_*.deb`) or run the `.AppImage`.
3. Pick your real mic in Stillwave and `Stillwave Mic` in your call app.

Closing the window keeps Stillwave running in the tray. On GNOME the tray icon needs the AppIndicator extension.

### Updates

Stillwave checks for a new version shortly after it starts and every few hours. When one is out, a banner appears with
**Install and restart**. You can also check by hand under **Settings → Check for updates**. Updates are downloaded from
the GitHub release and verified against a signature before they are installed.

Linux `.deb` installs are updated by your package manager; the AppImage, Windows and macOS builds update themselves.

## Use your phone as a microphone

No app needed on the phone, and it works with Android and iPhone. The phone and the computer must be on the same Wi-Fi.

1. In Stillwave click **Use a phone as microphone → Connect a phone** (or run `stillwave run --phone`).
2. Scan the QR code with the phone's camera and open the link. The browser warns about the certificate because the
   link is local to your network: continue anyway.
3. Tap **Start microphone** and allow access. Stillwave switches to the phone, cleans it, and sends it to the virtual
   microphone like any other mic. **Stop** puts your own microphone back.
4. Optional: tick **Also play my computer's sound on this phone** before you start. Whatever the computer plays, such as
   the other people in a call, is sent to the phone's speaker or headphones. Use headphones, or the phone's microphone
   will pick up its own speaker. The sound arrives roughly 100-300 ms late.

On Windows and Linux the computer's sound is captured without any extra software. On macOS it needs a loopback device:
`brew install blackhole-16ch`, then create a Multi-Output device in Audio MIDI Setup that includes your speakers and
BlackHole 16ch, and use it as the sound output.

The link carries a one-time random token, only works while the feature is switched on, and the phone's audio never leaves
your network. Keep the phone's screen on while it streams. The Windows installer adds a firewall rule that allows the
connection on private networks only.

```mermaid
flowchart LR
    P["Phone browser<br/>(microphone)"] -- "Wi-Fi, HTTPS + WebSocket" --> S["Stillwave on the computer"]
    S --> C["DeepFilterNet 3"] --> V[Virtual microphone] --> A[Zoom / Meet / Discord]
```

## How it works

```mermaid
flowchart LR
    A[Real microphone] --> B[Audio capture]
    B --> C["DeepFilterNet 3<br/>low-latency"]
    C --> D[Virtual mic input]
    D --> E[Virtual mic output]
    E --> F[Zoom / Meet / Discord]
```

| Part | What it does |
|---|---|
| `stillwave-core` | Audio I/O (cpal: WASAPI, CoreAudio, ALSA/PulseAudio), ring buffers, the engine, DeepFilterNet 3 via the `deep_filter` crate (tract runtime) |
| `stillwave-phone` | Small HTTPS + WebSocket server and the phone web page that stream a phone's microphone to the engine, and the computer's sound back to the phone |
| `stillwave-cli` | `devices`, `denoise` and `run` commands for testing and scripting |
| `stillwave-app` | Tauri 2 tray app with a small vanilla-JS UI, autostart, single-instance and the phone pairing panel |
| `eval/` | Python harness scoring DNSMOS, PESQ and STOI |

Settings are saved in the app config folder (on Windows `%APPDATA%\dev.stillwave.app\settings.json`). Stillwave never captures the virtual mic itself,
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

Requirements: Rust (pinned in `rust-toolchain.toml`), Node.js, Python 3 for the eval harness.

```powershell
cargo build --release                          # core, CLI and app
cargo install tauri-cli --version "^2" --locked
cd crates/stillwave-app; cargo tauri build     # installer in target/release/bundle/<nsis|deb|appimage|dmg>
scripts/ci.ps1                                 # tests, build, UI tests, eval regression if data exists
```

```powershell
stillwave devices                       # list audio devices
stillwave denoise in.wav out.wav        # offline denoise
stillwave run                           # live: mic -> virtual microphone
stillwave run --phone                   # live, using a phone as the mic (prints a link and QR code)
```

GitHub Actions (`.github/workflows/build.yml`) builds and tests on Windows, Linux and macOS for every push. Pushing a
`v*` tag builds the installers (including the Intel Mac one, cross-compiled), signs the update files and attaches
everything, plus the `latest.json` the app reads to find new versions, to the release. The signing key is the
`TAURI_SIGNING_PRIVATE_KEY` repository secret; the matching public key is in `crates/stillwave-app/tauri.conf.json`.

<details>
<summary>Evaluation data</summary>

The data is not in the repo. Fetch it with `python scripts/fetch_eval_data.py`, build the set with
`eval/build_set.py`, then score with `eval/run_eval.py`.

</details>

## What's new

| Version | Changes |
|---|---|
| **1.1.1** | Fixes noise removal pausing on some Windows PCs with "the computer cannot keep up". Windows releases are built on the maintainer's PC for now. |
| **1.1.0** | Redesigned window and phone page with a live before/after trace. Windows now switches your default microphone for you while noise removal is on, and restores it when you turn it off or quit. |
| **1.0.0** | The phone can also play the computer's sound (plain playback, no cleaning), so it works as a wireless headset. |
| **0.5.0** | Automatic updates: an in-app banner and **Check for updates**, signed update files published with each release. |
| **0.4.0** | Use a phone as a microphone (QR pairing, no phone app, Android and iPhone). `stillwave run --phone`. Intel Mac build. Windows firewall rule for the phone feature. |
| **0.3.0** | Windows, macOS and Linux. A virtual microphone per OS (VB-Cable, BlackHole, or one Stillwave creates itself on Linux). CI builds and tests all three. |
| **0.2.0** | The Windows installer downloads and installs VB-Cable for you. README with logo. |
| **0.1.0** | First build: DeepFilterNet 3 (low-latency by default) with tuned parameters, tray app, CLI, evaluation harness. |

## Known limits

- Installers are unsigned (SmartScreen, Gatekeeper). Signing costs money.
- Windows and macOS rely on a third-party virtual mic (VB-Cable, BlackHole). Our own driver would need a Microsoft-signed
  or Apple-notarised driver, which is not free. Linux needs none.
- On Linux the mic list shows ALSA device names, and the virtual mic is created with `pactl`.
- The phone feature needs the phone and the computer on the same network (some guest Wi-Fi networks block this), and the
  browser shows a one-time certificate warning because the link is local.
- The intensity slider only changes the wet/dry mix.
- Pauses between words are not hard-muted, so faint residual noise can be audible in gaps.

## Docs

[Design spec](docs/superpowers/specs/2026-12-01-noise-cancelling-app-design.md) ·
[Manual test checklist](docs/manual-checklist.md) · [Model licence notes](docs/model-license.md) ·
[Krisp comparison plan](docs/krisp-comparison.md)

## Licence and credits

Stillwave's own licence is not chosen yet. Built on [DeepFilterNet](https://github.com/Rikorose/DeepFilterNet)
(MIT / Apache-2.0; see [model-license](docs/model-license.md) for the weights). The virtual microphone is
[VB-Cable](https://vb-audio.com/Cable/) by VB-Audio, which is not redistributed here.

<div align="center">

<sub>Stillwave · quiet in, clear out</sub>

</div>
