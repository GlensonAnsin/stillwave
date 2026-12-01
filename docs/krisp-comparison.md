# Informal Krisp comparison

Goal: score Krisp's output with the same harness that scores Stillwave, on the same noisy clips.
This is informal. Check Krisp's terms of service first. Recordings are never committed (`eval/data/` is gitignored).

## Procedure

1. Install Krisp and VB-Cable (plus a second virtual cable, e.g. VB-Cable A+B, to feed Krisp).
2. Build the test set: `eval/build_set.py` (see eval README steps in the plan, Task 6/7).
3. For each `eval/data/set/noisy/<id>.wav`: play it into the second virtual cable, which is set as
   Krisp's microphone input, and record Krisp's virtual microphone output at 48 kHz mono into
   `eval/data/krisp/<id>.wav` (Audacity with WASAPI). Keep the file names identical to the noisy clips.
4. Score: `PYTHONPATH=eval eval/.venv/Scripts/python eval/run_eval.py --enhanced-dir eval/data/krisp --out eval/out_krisp`
   (`metrics.align` removes Krisp's unknown latency by cross-correlation, up to 100 ms.)
5. Compare `eval/out/results.json` (Stillwave) with `eval/out_krisp/results.json` per noise category.

## If Stillwave trails Krisp

In order: (1) tune lookahead, post-filter (`--post-filter`) and intensity mix; (2) fine-tune on the weak noise
categories on a GPU; (3) add a voice-activity gate.

Expectation from the design spec: close to Krisp on common noise; possible gaps on rare noise such as loud
music or multiple voices.
