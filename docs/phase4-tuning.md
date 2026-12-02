# Phase 4: parameter tuning (2026-12-02)

Spec step (1) of "if scores trail Krisp": tune post-filter, attenuation and thresholds against the harness.
There is no Krisp comparison yet (needs Krisp installed), so this tunes against the harness itself, not against Krisp.

## Method

- Set: 130 mixes = 13 noise classes x 5 SNRs (-5..15 dB) x 2 clips. Speech: 30 LibriSpeech dev-clean utterances.
  Noise: ESC-50 (keyboard_typing, mouse_click, vacuum_cleaner, washing_machine, dog, engine, siren, car_horn, rain,
  wind, crying_baby, train) plus synthetic babble (5 different LibriSpeech speakers summed, speakers not used as targets).
  Rebuild with `scripts/fetch_eval_data.py` and `eval/build_set.py --clips 2`.
- Model: DeepFilterNet 3 low-latency. Offline path, `stillwave denoise` with flags, scored by `eval/run_eval.py --args "..."`.
- Metrics: DNSMOS OVRL, PESQ wb, STOI (means over all 130 mixes).
- Caveat: one set, one seed, tuned and measured on the same data. Gains of a few hundredths are noise; the large
  ones below are not. A listening check in real calls is still needed.

## Findings (mean over all mixes)

| Config | DNSMOS | PESQ | STOI |
|---|---|---|---|
| Noisy input | 2.018 | 1.389 | 0.821 |
| Upstream defaults (atten 100, min -10, df 20) | 2.609 | 1.739 | 0.886 |
| `--post-filter` 0.02 / 0.05 / 0.1 | 2.625 / 2.627 / 2.625 | 1.728 / 1.715 / 1.700 | 0.883 / 0.881 / 0.878 |
| `--atten-lim` 12 / 20 / 30 | 2.554 / 2.734 / 2.815 | 1.734 / 1.913 / 1.962 | 0.874 / 0.886 / 0.889 |
| atten 30 + `--min-db-thresh` -15 (and -20, -25, -30, -50: identical) | 2.890 | 2.231 | 0.902 |
| atten 30, min -20, `--max-db-df-thresh` 25 / 30 | 2.901 / 2.903 | 2.334 / 2.379 | 0.905 / 0.906 |
| atten 40 / 50 / 60, min -20, df 30 | 2.952 / 2.971 / 2.981 | 2.457 / 2.462 / 2.456 | 0.9075 / 0.9073 / 0.9071 |
| atten 40, min -20, df 30, post-filter 0.02 | 2.963 | 2.387 | 0.904 |
| atten 40, min -20, df 30, `--max-db-erb-thresh` 40 | 2.953 | 2.455 | 0.9074 |

What moved the scores:
1. Capping noise reduction (attenuation limit) at 30-40 dB: unlimited suppression leaves artifacts; 12 dB removes too
   little. Beyond 40 dB the gain is within noise, so 40 was chosen as the conservative end of the plateau.
2. Not muting "no speech" frames (`min_db_thresh` down from -10): saturates at -15 (never triggers below that).
3. Always running the second (deep filtering) stage (`max_db_df_thresh` 20 -> 30).
4. Post-filter: no benefit, slightly lower PESQ and STOI. `POST_FILTER_MAX` is 0 as a result.

## Chosen defaults (`deepfilter::TUNED`)

`atten_lim_db 40, min_db_thresh -20, max_db_erb_thresh 30, max_db_df_thresh 30, post-filter 0`.

| | Noisy | Upstream defaults | Tuned |
|---|---|---|---|
| DNSMOS | 2.018 | 2.609 | **2.952** |
| PESQ | 1.389 | 1.739 | **2.457** |
| STOI | 0.821 | 0.886 | **0.907** |

Every one of the 13 classes improved on every metric against the upstream defaults. Weakest class after tuning:
babble (DNSMOS 2.25, PESQ 1.50, STOI 0.767), as the spec predicted for competing voices. Rain, train and
washing machine are next.

## Behaviour change to listen for

With `min_db_thresh` lowered, pauses between words are no longer hard-muted: residual noise (up to the 40 dB cap)
can be audible in gaps, but speech onsets are cut less. The harness prefers this; confirm by ear.
Revert any knob with the CLI flags (`stillwave run --atten-lim 100 --min-db-thresh=-10 --max-db-df-thresh 20`).

## Not done

- Krisp comparison (needs Krisp and recordings; `docs/krisp-comparison.md`).
- Spec steps (2) fine-tuning on a GPU and (3) a voice-activity gate: only worth it after a Krisp or real-call
  comparison shows a gap. Babble is the first candidate (a gate cannot remove a competing voice, fine-tuning could).
- DEMAND/MUSAN noise (Zenodo refuses automated downloads) and recordings of the user's own room.
- Re-checking the standard (non-low-latency) model with these parameters.
