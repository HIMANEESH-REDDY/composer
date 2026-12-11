"""Opt-in diagnostic of generated unary process adapters, not a requirements-only benchmark."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

REPO = "TheAlgorithms/Python"
COMMIT = "a6831c898a12e568c2e611d457dd71bd89488ce2"
FILES = [
    ("strings/reverse_words.py", "pkg/reverse_words.py", "504c1c2089dd5cfbeac5e561061fa07e83c847f5"),
    ("LICENSE.md", "LICENSE.md", "3b7951527ab346eaae8bc8498a4741a8b9792c55"),
]

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--reviewed-cache", type=Path, required=True)
    parser.add_argument("--wheelhouse", type=Path, required=True)
    parser.add_argument("--python-image", required=True)
    parser.add_argument("--rust-image", required=True)
    args = parser.parse_args()
    cache = args.reviewed_cache.resolve(strict=True)
    wheels = args.wheelhouse.resolve(strict=True)
    if wheels.parent != cache.parent or not wheels.is_dir():
        raise ValueError("wheelhouse must be reviewed sibling of Cargo cache")
    for image in (args.python_image, args.rust_image):
        if not re.fullmatch("sha256:[0-9a-f]{64}", image):
            raise ValueError("exact reviewed image ID required")
    root = Path(__file__).resolve().parents[1]
    fixture = Path(tempfile.mkdtemp(prefix="composer-unary-live-"))
    print("Retained diagnostic fixture:", fixture, flush=True)
    py, rust = fixture / "python", fixture / "rust"
    (py / "pkg").mkdir(parents=True)
    (rust / "src").mkdir(parents=True)
    for name, dest, pin in FILES:
        response = json.loads(subprocess.check_output(
            ["gh", "api", f"repos/{REPO}/contents/{name}?ref={COMMIT}"], timeout=25))
        if response["type"] != "file" or response["encoding"] != "base64":
            raise ValueError("unexpected upstream artifact")
        blob = base64.b64decode(response["content"])
        observed = hashlib.sha1(b"blob " + str(len(blob)).encode() + b"\0" + blob).hexdigest()
        if len(blob) >= 131072 or observed != pin or response["sha"] != pin:
            raise ValueError("upstream blob mismatch")
        (py / dest).write_bytes(blob)
    (py / "pkg/__init__.py").write_text("# fixture package initializer\n", encoding="utf-8")
    (py / "pkg/entry.py").write_text("from .reverse_words import reverse_words\nfrom requests.utils import unquote\ndef reverse(text):\n    return reverse_words(unquote(text))\n", encoding="utf-8")
    (py / "pyproject.toml").write_text('[project]\nname="composer-reverse-fixture"\nversion="0.1.0"\ndependencies=["requests==2.32.5"]\n', encoding="utf-8")
    (rust / "Cargo.toml").write_text(
        '[package]\nname="composer-length-fixture"\nversion="0.1.0"\nedition="2021"\n[dependencies]\nserde={version="=1.0.229",features=["alloc"],default-features=false,optional=true}\n[features]\ndefault=["use-serde"]\nuse-serde=["dep:serde","serde?/alloc"]\n',
        encoding="utf-8")
    (rust / "src/lib.rs").write_text(
        "#[cfg(feature=\"use-serde\")]\npub fn length<T: AsRef<[u8]>>(input: T) -> i64 { input.as_ref().len() as i64 }\n", encoding="utf-8")
    (rust / "LICENSE-MIT").write_bytes((root / "LICENSE-MIT").read_bytes())
    env = os.environ.copy()
    env.update(COMPOSER_UNARY_LIBRARY_FIXTURE=str(fixture),
               COMPOSER_NATIVE_CACHE_ROOT=str(cache.parent),
               COMPOSER_CARGO_LOCAL_REGISTRY=str(cache),
               COMPOSER_UNARY_PYTHON_WHEELHOUSE=str(wheels),
               COMPOSER_NATIVE_PYTHON=sys.executable,
               COMPOSER_NATIVE_CARGO=subprocess.check_output(
                   ["rustup", "which", "cargo"], text=True).strip(),
               COMPOSER_PYTHON_IMAGE_ID=args.python_image,
               COMPOSER_RUST_IMAGE_ID=args.rust_image)
    return subprocess.run(["cargo", "test", "--offline", "--locked", "-j", "1",
                           "-p", "composer-orchestration", "--lib",
                           "live_generated_unary_library_pipeline", "--",
                           "--ignored", "--nocapture"], cwd=root, env=env, timeout=300).returncode

if __name__ == "__main__":
    raise SystemExit(main())
