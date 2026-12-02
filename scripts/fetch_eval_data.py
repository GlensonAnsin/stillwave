"""Fetch a small evaluation corpus into eval/data (gitignored).

Speech: LibriSpeech dev-clean (CC BY 4.0), streamed; stops after N utterances from distinct speakers.
Noise:  ESC-50 (CC BY-NC 4.0, personal/learning use), selected categories, single files from GitHub.
Babble: synthetic crowd noise, several different LibriSpeech speakers (not used as the target speech) summed.

Usage: python scripts/fetch_eval_data.py [--utterances 30] [--noise-per-class 10]
"""
import argparse
import csv
import io
import os
import tarfile
import urllib.request

LIBRI = "https://www.openslr.org/resources/12/dev-clean.tar.gz"
ESC_RAW = "https://raw.githubusercontent.com/karolpiczak/ESC-50/master"
CLASSES = [
    "keyboard_typing", "vacuum_cleaner", "dog", "engine", "washing_machine", "siren",
    "mouse_click", "rain", "wind", "crying_baby", "car_horn", "train",
]


def get(url):
    with urllib.request.urlopen(url, timeout=60) as r:
        return r.read()


def fetch_speech(out_dir, n):
    os.makedirs(out_dir, exist_ok=True)
    seen, got = {}, 0
    with urllib.request.urlopen(LIBRI, timeout=60) as r, tarfile.open(fileobj=r, mode="r|gz") as tar:
        for m in tar:
            if not m.name.endswith(".flac"):
                continue
            speaker = os.path.basename(m.name).split("-")[0]
            if seen.get(speaker, 0) >= 2:
                continue
            data = tar.extractfile(m).read()
            with open(os.path.join(out_dir, os.path.basename(m.name)), "wb") as f:
                f.write(data)
            seen[speaker] = seen.get(speaker, 0) + 1
            got += 1
            if got >= n:
                break
    print(f"speech: {got} utterances from {len(seen)} speakers -> {out_dir}")


def fetch_babble(speech_dir, out_dir, clips, voices=5, seconds=12, seed=7):
    """Sum `voices` utterances from distinct speakers that are not in `speech_dir`."""
    import numpy as np
    import soundfile as sf

    used = {f.split("-")[0] for f in os.listdir(speech_dir)}
    pool, seen = [], {}
    with urllib.request.urlopen(LIBRI, timeout=60) as r, tarfile.open(fileobj=r, mode="r|gz") as tar:
        for m in tar:
            if not m.name.endswith(".flac"):
                continue
            speaker = os.path.basename(m.name).split("-")[0]
            if speaker in used or seen.get(speaker, 0) >= 2:
                continue
            x, sr = sf.read(io.BytesIO(tar.extractfile(m).read()), dtype="float32")
            pool.append((speaker, x))
            seen[speaker] = seen.get(speaker, 0) + 1
            if len(pool) >= 3 * clips + 10:
                break
    rng = np.random.default_rng(seed)
    d = os.path.join(out_dir, "babble")
    os.makedirs(d, exist_ok=True)
    n = 16000 * seconds
    for i in range(clips):
        picks, speakers = [], set()
        for j in rng.permutation(len(pool)):
            if pool[j][0] not in speakers:
                speakers.add(pool[j][0])
                picks.append(pool[j][1])
            if len(picks) == voices:
                break
        mix = np.zeros(n, dtype=np.float64)
        for x in picks:
            x = np.tile(x, int(np.ceil(n / len(x))) + 1)
            off = int(rng.integers(0, len(x) - n))
            seg = x[off: off + n].astype(np.float64)
            mix += seg / (np.sqrt(np.mean(seg ** 2)) + 1e-9)
        mix *= 0.1 / (np.max(np.abs(mix)) + 1e-9)
        sf.write(os.path.join(d, f"babble_{i:02d}.wav"), mix.astype(np.float32), 16000)
    print(f"noise: babble: {clips} clips ({voices} voices each) from {len(pool)} utterances")


def fetch_noise(out_dir, per_class):
    rows = list(csv.DictReader(io.StringIO(get(f"{ESC_RAW}/meta/esc50.csv").decode())))
    for cls in CLASSES:
        d = os.path.join(out_dir, cls)
        os.makedirs(d, exist_ok=True)
        files = [r["filename"] for r in rows if r["category"] == cls][:per_class]
        for fn in files:
            with open(os.path.join(d, fn), "wb") as f:
                f.write(get(f"{ESC_RAW}/audio/{fn}"))
        print(f"noise: {cls}: {len(files)} clips")


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--utterances", type=int, default=30)
    ap.add_argument("--noise-per-class", type=int, default=10)
    ap.add_argument("--speech-dir", default="eval/data/speech")
    ap.add_argument("--noise-dir", default="eval/data/noise")
    a = ap.parse_args()
    fetch_speech(a.speech_dir, a.utterances)
    fetch_noise(a.noise_dir, a.noise_per_class)
    fetch_babble(a.speech_dir, a.noise_dir, a.noise_per_class)
