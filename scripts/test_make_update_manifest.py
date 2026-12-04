import datetime
import json
import tempfile
import unittest
from pathlib import Path

import make_update_manifest as m

NAMES = {
    "windows-x86_64": "Stillwave_0.5.0_x64-setup.exe",
    "linux-x86_64": "Stillwave_0.5.0_amd64.AppImage",
    "darwin-aarch64": "Stillwave_0.5.0_aarch64.app.tar.gz",
    "darwin-x86_64": "Stillwave_0.5.0_x64.app.tar.gz",
}


def populate(root: Path, skip=(), nosig=()):
    for key, name in NAMES.items():
        if key in skip:
            continue
        d = root / f"stillwave-{key}"
        d.mkdir(parents=True, exist_ok=True)
        (d / name).write_bytes(b"binary")
        if key not in nosig:
            (d / (name + ".sig")).write_text(f"sig-{key}\n")


class Manifest(unittest.TestCase):
    def test_all_platforms(self):
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            populate(root)
            now = datetime.datetime(2026, 12, 4, 1, 2, 3, tzinfo=datetime.timezone.utc)
            out = m.build("v0.5.0", "o/r", root, "notes", now)
        self.assertEqual(out["version"], "0.5.0")
        self.assertEqual(out["pub_date"], "2026-12-04T01:02:03Z")
        self.assertEqual(set(out["platforms"]), set(NAMES))
        w = out["platforms"]["windows-x86_64"]
        self.assertEqual(w["signature"], "sig-windows-x86_64")
        self.assertEqual(w["url"], "https://github.com/o/r/releases/download/v0.5.0/Stillwave_0.5.0_x64-setup.exe")
        json.dumps(out)

    def test_x64_and_aarch64_mac_files_do_not_mix(self):
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            populate(root)
            out = m.build("v0.5.0", "o/r", root)
        self.assertTrue(out["platforms"]["darwin-x86_64"]["url"].endswith("_x64.app.tar.gz"))
        self.assertTrue(out["platforms"]["darwin-aarch64"]["url"].endswith("_aarch64.app.tar.gz"))

    def test_missing_platform_is_an_error(self):
        with tempfile.TemporaryDirectory() as t:
            populate(Path(t), skip=("linux-x86_64",))
            with self.assertRaises(SystemExit) as e:
                m.build("v0.5.0", "o/r", Path(t))
        self.assertIn("linux-x86_64", str(e.exception))

    def test_missing_signature_is_an_error(self):
        with tempfile.TemporaryDirectory() as t:
            populate(Path(t), nosig=("windows-x86_64",))
            with self.assertRaises(SystemExit) as e:
                m.build("v0.5.0", "o/r", Path(t))
        self.assertIn(".sig", str(e.exception))


if __name__ == "__main__":
    unittest.main()
