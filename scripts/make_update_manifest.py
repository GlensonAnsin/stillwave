"""Build latest.json for the Tauri updater from the signed installers CI produced.

Usage: python scripts/make_update_manifest.py --tag v0.5.0 --repo owner/name --dir artifacts [--notes-file notes.md] [--out latest.json]

`--dir` is searched recursively. Each platform needs the update file and its `.sig`; a missing one is an error, because
a manifest that silently leaves a platform out would strand those users.
"""
import argparse
import datetime
import json
import sys
from pathlib import Path

# platform key -> (suffix of the update file, suffix of its signature)
PLATFORMS = {
    "windows-x86_64": "_x64-setup.exe",
    "linux-x86_64": "_amd64.AppImage",
    "darwin-aarch64": "_aarch64.app.tar.gz",
    "darwin-x86_64": "_x64.app.tar.gz",
}


def find(root: Path, suffix: str):
    hits = [p for p in root.rglob("*") if p.is_file() and p.name.endswith(suffix) and not p.name.endswith(".sig")]
    return hits


def build(tag: str, repo: str, root: Path, notes: str = "", now: datetime.datetime | None = None) -> dict:
    version = tag[1:] if tag.startswith("v") else tag
    platforms, problems = {}, []
    for key, suffix in PLATFORMS.items():
        files = find(root, suffix)
        if len(files) != 1:
            problems.append(f"{key}: expected one *{suffix}, found {len(files)}")
            continue
        f = files[0]
        sig = f.with_name(f.name + ".sig")
        if not sig.is_file():
            problems.append(f"{key}: missing {sig.name}")
            continue
        platforms[key] = {
            "signature": sig.read_text(encoding="utf-8").strip(),
            "url": f"https://github.com/{repo}/releases/download/{tag}/{f.name}",
        }
    if problems:
        raise SystemExit("cannot build latest.json:\n  " + "\n  ".join(problems))
    stamp = (now or datetime.datetime.now(datetime.timezone.utc)).strftime("%Y-%m-%dT%H:%M:%SZ")
    return {"version": version, "notes": notes, "pub_date": stamp, "platforms": platforms}


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--tag", required=True)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--dir", required=True, type=Path)
    ap.add_argument("--notes-file", type=Path)
    ap.add_argument("--out", type=Path, default=Path("latest.json"))
    a = ap.parse_args(argv)
    notes = a.notes_file.read_text(encoding="utf-8") if a.notes_file and a.notes_file.is_file() else ""
    manifest = build(a.tag, a.repo, a.dir, notes)
    a.out.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {a.out}: {a.tag}, platforms {', '.join(manifest['platforms'])}")


if __name__ == "__main__":
    sys.exit(main())
