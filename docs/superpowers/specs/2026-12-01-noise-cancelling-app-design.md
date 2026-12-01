# Stillwave: Real-time Noise-Cancelling App (Windows) — Design

Status: approved design, pending written-spec review.
Project name: **Stillwave** (chosen over Hush, Quillo, ClearMic). Trademark and domain availability not yet checked.

## Goal
A Krisp-style app that removes background noise from the user's microphone in real time and exposes the cleaned voice as a microphone for Zoom, Meet, Discord and similar apps.

## Scope (v1)
- Platform: Windows 11 only. macOS later.
- Audio path: microphone (outgoing) only. Speaker/incoming denoising is out of scope but the interfaces must not block it.
- Audience: personal / learning project. A test-signed driver is acceptable; no code-signing certificate needed.
- Out of scope: echo cancellation, accent conversion, transcription, accounts, cloud sync, telemetry.

## Approach
Phase 1 uses an existing virtual audio cable (VB-Cable) as the virtual microphone and builds our own denoiser around it. A custom virtual audio driver replaces the cable in a later phase, behind the `sink` interface, with no change to other modules.

Rejected: Audio Processing Object (fragile on Windows 11, bypassed by exclusive-mode apps, awkward install). Custom driver first: too slow and risky for the first working build.

Stack: Rust core (WASAPI I/O, lock-free ring buffers, ONNX Runtime inference of DeepFilterNet 3) and a Tauri system-tray UI.

## Architecture

```
Real mic -> capture (WASAPI) -> 48 kHz mono -> ring buffer
  -> 10 ms frames (480 samples) -> denoiser (DeepFilterNet via ONNX)
  -> intensity mix -> ring buffer -> sink (WASAPI render to virtual cable)
```

Modules, each with one purpose:
- `capture`: opens the selected mic in shared mode, converts to 48 kHz mono float, pushes frames to a ring buffer.
- `denoiser`: frame in, cleaned frame out. Wraps the model; knows nothing about devices; testable on WAV files.
- `sink`: interface to the virtual device. v1 implementation writes to VB-Cable.
- `engine`: runs capture, denoiser and sink on separate real-time threads; corrects clock drift between devices by slight resampling.

Error handling:
- Mic unplugged or default device changed: engine reconnects/follows and notifies the UI.
- Model cannot keep real-time: fall back to passthrough instead of glitching.
- Buffer underrun: insert silence and count it in the stats panel.

Latency target: under 50 ms end to end. DeepFilterNet 3's algorithmic latency is about 40 ms by default; it can be trimmed later by reducing lookahead at some quality cost.

## Model and quality plan
- Start from pretrained DeepFilterNet 3 exported to ONNX. Verify the checkpoint's license before building on it.
- Evaluation harness runs any denoiser over a fixed test set: clean speech (LibriSpeech or VCTK) mixed with noise (DEMAND, MUSAN, FSD50K) at several SNRs, covering keyboard, fan, traffic, babble, dogs.
- Metrics: DNSMOS (no reference needed); PESQ and STOI on synthetic mixes; per-frame latency and CPU.
- Krisp comparison: the same noisy clips played through Krisp's virtual mic and recorded, scored by the same harness. Informal only; check Krisp's terms.
- If scores trail Krisp: (1) tune lookahead, post-filter and mix; (2) fine-tune on weak noise types on a GPU; (3) add a voice-activity gate.
- Expectation: close to Krisp on common noise; possible gaps on rare noise such as loud music or multiple voices.

## UI and settings
Tauri tray app; closing the window keeps the engine running in the tray.

Main window (single screen): power toggle (off = passthrough); microphone picker; virtual-device status with install guidance if VB-Cable is missing and a hint to set the call app's mic to "CABLE Output"; intensity slider (wet/dry mix and post-filter strength); live input vs. cleaned level meter; stats strip (latency ms, CPU %, underruns).

Tray menu: toggle, mic selection, open window, quit.

Settings drawer: start with Windows, remember last mic and intensity, model variant (one in v1), buffer size under "advanced".

Settings are stored in a local JSON file. No network calls, no telemetry; audio never leaves the machine.

## Testing
- Denoiser unit tests on WAV files, no hardware: frame size and sample rate, silence in gives silence out, score regression against the harness fails the build.
- Pipeline tests with fake capture and sink: threading, ring buffers, drift correction, passthrough fallback, forced underruns, slow model.
- Latency test: a click through the full chain must come out in under 50 ms.
- Manual checklist: real calls in Zoom, Meet, Discord; mic hot-plug; sleep/resume; one-hour soak for leaks and drift; keyboard, fan and second-voice noise.

## Build phases
1. Offline denoiser CLI plus evaluation harness (hear quality and compare with Krisp immediately; measure CPU/latency early).
2. Live engine: WASAPI capture, ring buffers, VB-Cable sink, command-line use in real calls.
3. Tray app: Tauri UI, settings, installer.
4. Quality push: fine-tuning and latency trimming driven by harness results.
5. Later: own virtual audio driver behind `sink`, then macOS.

## Risks
- Model latency and CPU on weaker laptops (measured in phase 1).
- Clock drift between the real mic and the virtual cable (drift correction in `engine`).
- VB-Cable is donationware: fine for personal use, not redistributable; revisit at the commercial stage.
