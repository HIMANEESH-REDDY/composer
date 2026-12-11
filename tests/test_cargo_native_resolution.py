"""Opt-in real cached crates.io resolution; no package compilation."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "resolve-native-dependencies.py"
SPEC = importlib.util.spec_from_file_location("native_resolver", SCRIPT)
resolver = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(resolver)

def index_path(name):
    if len(name) <= 2:
        return Path(str(len(name))) / name
    if len(name) == 3:
        return Path("3") / name[0] / name
    return Path(name[:2]) / name[2:4] / name

def reviewed_fixture(source, dest):
    # Only copy explicitly named public package entries and matching archives.
    # Parse the local sparse-index cache, never invoke upstream source code.
    names = ("itoa", "serde_json", "serde", "serde_core", "serde_derive",
             "memchr", "zmij", "ryu", "proc-macro2", "quote", "syn", "unicode-ident")
    index = source / 'registry' / "index" / "index.crates.io-1949cf8c6b5b557f" / ".cache"
    archives = source / 'registry' / "cache" / "index.crates.io-1949cf8c6b5b557f"
    for name in names:
        path = index_path(name)
        if not (index / path).is_file():
            continue
        records = []
        for chunk in (index / path).read_bytes().split(b"\0"):
            if not chunk.startswith(b"{"):
                continue
            record = json.loads(chunk)
            archive = archives / f'{name}-{record["vers"]}.crate'
            if archive.is_file():
                if resolver.digest(archive) != record["cksum"]:
                    raise ValueError(f"cached archive checksum mismatch: {archive.name}")
                shutil.copyfile(archive, dest / archive.name)
                records.append(record)
        if records:
            target = dest / "index" / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text("\n".join(json.dumps(x) for x in records) + "\n", encoding="utf-8")

class CargoNativeAcceptance(unittest.TestCase):
    def test_unsafe_constraints(self):
        for req in ({"../itoa": "1"}, {"itoa": "{git='x'}"}, {"itoa": '1"\n[patch]'}):
            with self.subTest(req=req), self.assertRaises(ValueError):
                resolver.validate("cargo", req)

    def test_reviewed_feature_spec(self):
        value = '{"version":"=1.0.154","features":["alloc"],"default-features":false}'
        self.assertEqual(resolver.cargo_dependency(value)["features"], ["alloc"])
        resolver.validate("cargo", {"serde_json": value})
        for bad in ('{"version":"1","path":"../a"}','{"version":"1","git":"https://example.org"}',
                    '{"version":"1","optional":true}','{"version":"1","features":["a","a"]}',
                    '{"version":"1","version":"2"}','{"version":"1","default-features":"false"}'):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                resolver.validate("cargo", {"serde_json": bad})

    def test_unconfigured_tool(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.dict(
                os.environ, {"COMPOSER_NATIVE_CARGO": ""}):
            cache = Path(tmp)
            (cache / "index").mkdir()
            with self.assertRaisesRegex(ValueError, "COMPOSER_NATIVE_CARGO"):
                resolver.resolve("cargo", {"itoa": "1"}, cache)

    @unittest.skipUnless(os.getenv("COMPOSER_CARGO_FIXTURE_HOME") and
                         os.getenv("COMPOSER_NATIVE_CARGO"), "reviewed cargo fixture not configured")
    def test_real_cached_registry(self):
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp)
            reviewed_fixture(Path(os.environ["COMPOSER_CARGO_FIXTURE_HOME"]), cache)
            snapshot = lambda: {str(p.relative_to(cache)): resolver.digest(p)
                                for p in cache.rglob("*") if p.is_file()}
            before = snapshot()
            result = resolver.resolve("cargo", {"serde_json": "=1.0.154", "itoa": "=1.0.18"}, cache)
            names = {p["name"]: p["version"] for p in result["packages"]}
            self.assertEqual(names["serde_json"], "1.0.154")
            self.assertEqual(names["itoa"], "1.0.18")
            self.assertIn("serde_core", names)
            self.assertTrue(result["evidence"]["archive_checksums_verified"])
            self.assertFalse(result["behavior_verified"])
            self.assertEqual(before, snapshot())
            featured = resolver.resolve("cargo", {"serde_json": '{"version":"=1.0.154","features":["alloc"],"default-features":false}'}, cache)
            self.assertEqual(featured["packages"][0]["source"], "registry+https://github.com/rust-lang/crates.io-index")
            self.assertIn("serde_json", {p["name"] for p in featured["packages"]})
            self.assertEqual(before, snapshot())
            repeated = resolver.resolve("cargo", {"itoa": "=1.0.18", "serde_json": "=1.0.154"}, cache)
            self.assertEqual(result["evidence"]["cargo_lock_sha256"],
                             repeated["evidence"]["cargo_lock_sha256"])
            with self.assertRaises(RuntimeError):
                resolver.resolve("cargo", {"itoa": "=999.0.0"}, cache)
            archive = cache / "itoa-1.0.18.crate"
            archive.write_bytes(b"tampered")
            with self.assertRaisesRegex(ValueError, "mismatched Cargo archive"):
                resolver.resolve("cargo", {"itoa": "=1.0.18"}, cache)

if __name__ == "__main__":
    unittest.main(verbosity=2)
