import argparse, csv, glob, os
from math import gcd
import numpy as np, soundfile as sf
from scipy.signal import resample_poly
from stillwave_eval.mix import mix_at_snr

def load48(path):
    x, sr = sf.read(path, dtype="float32")
    if x.ndim > 1:
        x = x.mean(axis=1)
    if sr != 48000:
        g = gcd(sr, 48000)
        x = resample_poly(x, 48000 // g, sr // g).astype(np.float32)
    return x

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--speech", default="eval/data/speech")
    ap.add_argument("--noise", default="eval/data/noise")
    ap.add_argument("--out", default="eval/data/set")
    ap.add_argument("--snrs", type=float, nargs="+", default=[-5, 0, 5, 10, 15])
    ap.add_argument("--clips", type=int, default=10, help="speech clips per (category, snr)")
    ap.add_argument("--seed", type=int, default=1234)
    a = ap.parse_args()

    rng = np.random.default_rng(a.seed)
    speech_files = sorted(glob.glob(os.path.join(a.speech, "*.wav")) + glob.glob(os.path.join(a.speech, "*.flac")))
    cats = sorted(d for d in os.listdir(a.noise) if os.path.isdir(os.path.join(a.noise, d)))
    assert speech_files, f"no speech in {a.speech}"
    assert cats, f"no noise categories in {a.noise}"
    for sub in ("clean", "noisy"):
        os.makedirs(os.path.join(a.out, sub), exist_ok=True)

    rows = []
    for cat in cats:
        noise_files = sorted(glob.glob(os.path.join(a.noise, cat, "*.wav")) + glob.glob(os.path.join(a.noise, cat, "*.flac")))
        for snr in a.snrs:
            picks = rng.choice(len(speech_files), size=min(a.clips, len(speech_files)), replace=False)
            for k, si in enumerate(picks):
                clean = load48(speech_files[si])[: 48000 * 10]
                noise = load48(noise_files[int(rng.integers(len(noise_files)))])
                ref, noisy = mix_at_snr(clean, noise, snr, rng)
                cid = f"{cat}_snr{int(snr)}_{k:02d}"
                sf.write(os.path.join(a.out, "clean", cid + ".wav"), ref, 48000, subtype="FLOAT")
                sf.write(os.path.join(a.out, "noisy", cid + ".wav"), noisy, 48000, subtype="FLOAT")
                rows.append([cid, cat, snr, f"clean/{cid}.wav", f"noisy/{cid}.wav"])
    with open(os.path.join(a.out, "manifest.csv"), "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["id", "category", "snr", "clean", "noisy"])
        w.writerows(rows)
    print(f"wrote {len(rows)} clips to {a.out}")

if __name__ == "__main__":
    main()
