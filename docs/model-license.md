# Model and dependency licenses

## DeepFilterNet 3 (via `deep_filter` crate)

- Source: https://github.com/Rikorose/DeepFilterNet, pinned at tag `v0.5.6` (commit 978576a).
- Checked: 2026-12-01.
- Repo README: "All code in this repository is dual-licensed under either MIT or Apache-2.0, at your option."
  `LICENSE-MIT` and `LICENSE-APACHE` are present.
- **Open point:** the README covers "code"; it does not separately state the license of the pretrained
  weights (`models/DeepFilterNet3_onnx.tar.gz`, embedded in the crate via the `default-model` feature).
  They are shipped in the same repository and the crate, so MIT/Apache-2.0 is the reasonable reading, but it
  is not stated explicitly. Resolve before any distribution beyond personal use.

## Test fixture

`crates/stillwave-core/tests/fixtures/speech_48k.wav` is **gitignored**. The repo's sample
`clean_freesound_33711.wav` is CC BY-NC 3.0 and must not be committed. Current local file is a stand-in cut from
that clip; replace it with a 3-5 s recording of your own voice (mono, 48 kHz, ending in ~0.5 s of silence).

## Measurements

- 2026-12-01, AMD Ryzen 7 1700 (release build): `stillwave denoise` on 4.8 s speech = 0.19 s, **RTF 0.041** (about 4% of one core-equivalent real time; large headroom).
- DeepFilterNet 3 measured algorithmic latency: **1440 samples = 30 ms** (spec assumed ~40 ms).
