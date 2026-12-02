import argparse, csv, json, os, shlex, subprocess
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
import numpy as np, soundfile as sf
from stillwave_eval.metrics import score

def load(path):
    x, sr = sf.read(path, dtype="float32")
    assert sr == 48000, f"{path} must be 48 kHz"
    return x.mean(axis=1) if x.ndim > 1 else x

def work(job):
    exe, extra, set_dir, enh_dir, r = job
    enh = os.path.join(enh_dir, r["id"] + ".wav")
    if exe:
        subprocess.run([exe, "denoise", os.path.join(set_dir, r["noisy"]), enh, *extra], check=True, capture_output=True)
    return r["id"], r["category"], score(load(os.path.join(set_dir, r["clean"])), load(enh))

def main():
    ap = argparse.ArgumentParser(description="Score a denoiser on the test set.")
    ap.add_argument("--set", default="eval/data/set")
    ap.add_argument("--out", default="eval/out")
    ap.add_argument("--args", default="", help="extra arguments for `stillwave denoise`, e.g. \"--post-filter 0.02\"")
    ap.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2))
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--exe", help="path to stillwave.exe; runs `denoise` on every noisy clip")
    g.add_argument("--enhanced-dir", help="directory with <id>.wav already-enhanced clips (e.g. Krisp recordings)")
    a = ap.parse_args()
    if a.exe:
        a.exe = os.path.abspath(a.exe)  # CreateProcess can't resolve relative paths with "/"
    os.makedirs(a.out, exist_ok=True)
    enh_dir = a.enhanced_dir or os.path.join(a.out, "enhanced")
    os.makedirs(enh_dir, exist_ok=True)
    extra = shlex.split(a.args)

    with open(os.path.join(a.set, "manifest.csv")) as f:
        rows = list(csv.DictReader(f))
    jobs = [(a.exe, extra, a.set, enh_dir, r) for r in rows]
    per = defaultdict(list)
    with ProcessPoolExecutor(max_workers=a.jobs) as ex:
        for cid, cat, s in ex.map(work, jobs):
            per[cat].append(s)
            per["all"].append(s)
            print(cid, {k: round(v, 3) for k, v in s.items()}, flush=True)

    summary = {c: {**{k: float(np.mean([s[k] for s in v])) for k in ("dnsmos", "pesq", "stoi")}, "n": len(v)} for c, v in per.items()}
    with open(os.path.join(a.out, "results.json"), "w") as f:
        json.dump(summary, f, indent=2)
    print(json.dumps(summary, indent=2))

if __name__ == "__main__":
    main()
