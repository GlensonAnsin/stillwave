# Evaluation results

Reproduce: `python scripts/fetch_eval_data.py`, then `PYTHONPATH=eval eval/.venv/Scripts/python eval/build_set.py --clips 4`,
then `eval/run_eval.py` once per variant (`--enhanced-dir eval/data/set/noisy` scores the unprocessed input).
Data and outputs live in gitignored `eval/data` and `eval/out`.

## Set (2026-12-02)

- Speech: 30 LibriSpeech dev-clean utterances from 15 speakers (CC BY 4.0), first 10 s each.
- Noise: ESC-50 (CC BY-NC 4.0), 10 clips per class: keyboard_typing, vacuum_cleaner, dog, engine, washing_machine, siren.
  Noise classes are not the spec's DEMAND/MUSAN set (Zenodo refuses automated downloads); no babble or traffic yet.
- 120 mixes: 6 classes x 5 SNRs (-5, 0, 5, 10, 15 dB) x 4 clips. Scores are means per class.
- Metrics: DNSMOS (OVRL, no reference), PESQ wb, STOI against the clean reference. Offline path, post-filter 0.

## Results

| Class | Noisy input<br>DNSMOS / PESQ / STOI | DFN3 standard (30 ms) | DFN3 low-latency (10 ms) |
|---|---|---|---|
| all | 2.12 / 1.46 / 0.845 | 2.42 / 1.65 / 0.866 | **2.67 / 1.84 / 0.914** |
| dog | 2.81 / 2.07 / 0.884 | 2.53 / 2.02 / 0.864 | **2.88 / 2.42 / 0.939** |
| engine | 2.12 / 1.48 / 0.873 | 2.54 / 1.62 / 0.883 | **2.64 / 1.78 / 0.920** |
| keyboard_typing | 2.22 / 1.23 / 0.812 | 2.30 / 1.58 / 0.845 | **2.89 / 1.94 / 0.925** |
| siren | 1.78 / 1.40 / 0.870 | 2.47 / 1.61 / 0.889 | **2.60 / 1.74 / 0.931** |
| vacuum_cleaner | 1.68 / 1.19 / 0.807 | 2.37 / 1.52 / 0.860 | **2.58 / 1.54 / 0.885** |
| washing_machine | 2.11 / 1.37 / 0.822 | 2.29 / 1.55 / 0.854 | **2.43 / 1.60 / 0.884** |

## Reading

- Both models improve on the noisy input in most classes. Exception: the standard model scores below the unprocessed
  input on `dog` (sparse, short noise), i.e. it damages the speech there.
- The low-latency model scores higher than the standard one in every class on this set, which is the opposite of what
  the model's documentation suggests. Checked: both outputs line up with the reference at lag 0, and the cargo features
  embed `DeepFilterNet3_onnx` vs `DeepFilterNet3_ll_onnx` as expected. Not checked: whether this holds on babble,
  traffic or real recordings of your own room, and whether the gap comes from default runtime parameters
  (attenuation limit, thresholds) suiting one model better.
- Small sample (120 mixes, 30 utterances): treat as indicative, not conclusive. The low-latency model also meets the
  50 ms latency target (29.8 ms end to end); the standard one does not (50.0 ms).
- No Krisp comparison yet (needs Krisp installed and recordings; see `docs/krisp-comparison.md`).
