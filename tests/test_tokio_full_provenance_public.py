"""Full strict dependency/provenance acceptance for pinned Tokio.

Resolves the exact Tokio workspace twice with independent Cargo homes, freezes
the first resolution as the reviewed acceptance snapshot, and asks Composer's
Rust provenance verifier to validate every package in the second resolution.
No Tokio dependency code is built or executed by this test.
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
import tomllib
from pathlib import Path

from test_pinned_public_multifile import ROOT, clone_exact

REPO = "https://github.com/tokio-rs/tokio.git"
SHA = "0dfdc6ac20029a0c0271626379504318d4f1c7f2"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
# Fresh Cargo 1.100.1 resolution of the pinned Tokio commit on 2026-11-29.
# Two isolated CARGO_HOME resolutions below must still agree byte-for-byte.
EXPECTED_LOCK_PACKAGES = 211
EXPECTED_LOCAL_PACKAGES = 10


def run_env(*args: str, cwd: Path = ROOT, env: dict[str, str] | None = None,
            timeout: int = 600, require_success: bool = True) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        list(args), cwd=cwd, env=env, text=True, capture_output=True,
        encoding="utf-8", errors="replace", timeout=timeout,
    )
    if require_success and result.returncode != 0:
        raise RuntimeError(
            f"Exit {result.returncode}: {args}\n"
            f"stdout: {result.stdout[-4000:]}\n"
            f"stderr: {result.stderr[-6000:]}"
        )
    return result


def resolve(source: Path, root: Path, label: str):
    checkout = root / label
    shutil.copytree(source, checkout, ignore=shutil.ignore_patterns(".git", "target"))
    cargo_home = root / f"{label}-cargo-home"
    cargo_home.mkdir()
    env = os.environ.copy()
    env["CARGO_HOME"] = str(cargo_home)

    run_env("cargo", "fetch", "--manifest-path", str(checkout / "Cargo.toml"),
            cwd=checkout, env=env, timeout=600)
    run_env("cargo", "metadata", "--locked", "--format-version", "1",
            "--manifest-path", str(checkout / "Cargo.toml"),
            cwd=checkout, env=env, timeout=600)

    lock = checkout / "Cargo.lock"
    assert lock.is_file(), "Tokio resolution did not produce Cargo.lock"
    parsed = tomllib.loads(lock.read_text(encoding="utf-8"))
    packages = parsed["package"]
    pins: dict[str, str] = {}
    local: set[str] = set()
    unsupported = []
    for package in packages:
        source_kind = package.get("source")
        if source_kind is None:
            local.add(package["name"])
            continue
        if source_kind != CRATES_IO:
            unsupported.append((package["name"], package["version"], source_kind))
            continue
        checksum = package.get("checksum")
        assert isinstance(checksum, str) and len(checksum) == 64
        key = f'{package["name"]}@{package["version"]}'
        assert key not in pins, f"duplicate package identity: {key}"
        pins[key] = checksum

    assert not unsupported, f"unexpected non-registry dependency sources: {unsupported}"
    assert len(packages) == EXPECTED_LOCK_PACKAGES, (
        f"pinned Tokio closure changed: {len(packages)} != {EXPECTED_LOCK_PACKAGES}"
    )
    assert len(local) == EXPECTED_LOCAL_PACKAGES, local
    assert {"tokio", "tokio-macros", "tokio-stream", "tokio-test", "tokio-util"} <= local
    assert len(pins) + len(local) == len(packages)
    assert (cargo_home / "registry" / "cache").is_dir()
    assert (cargo_home / "registry" / "src").is_dir()
    return lock, cargo_home / "registry", pins, local


def main():
    with tempfile.TemporaryDirectory(prefix="composer-tokio-full-provenance-") as temp:
        root = Path(temp)
        source = root / "tokio-source"
        clone_exact(REPO, SHA, source)
        assert run_env("git", "-C", str(source), "status", "--porcelain").stdout.strip() == ""

        lock1, _registry1, pins1, locals1 = resolve(source, root, "resolution-one")
        lock2, registry2, pins2, locals2 = resolve(source, root, "resolution-two")

        assert lock1.read_bytes() == lock2.read_bytes(), "independent Tokio lock resolutions differ"
        assert pins1 == pins2, "independent registry checksum maps differ"
        assert locals1 == locals2, "independent local package sets differ"

        pins_path = root / "tokio-pins.json"
        locals_path = root / "tokio-locals.json"
        evidence_path = root / "tokio-provenance-evidence.json"
        pins_path.write_text(json.dumps(pins1, sort_keys=True), encoding="utf-8")
        locals_path.write_text(json.dumps(sorted(locals1)), encoding="utf-8")

        env = os.environ.copy()
        env.update({
            "COMPOSER_TOKIO_LOCK": str(lock2),
            "COMPOSER_TOKIO_REGISTRY": str(registry2),
            "COMPOSER_TOKIO_PINS": str(pins_path),
            "COMPOSER_TOKIO_LOCALS": str(locals_path),
            "COMPOSER_TOKIO_EXPECTED_PACKAGES": str(EXPECTED_LOCK_PACKAGES),
            "COMPOSER_TOKIO_EVIDENCE": str(evidence_path),
        })
        positive = run_env(
            "cargo", "test", "--locked", "-p", "composer-integration",
            "pinned_tokio_full_lock_closure", "--", "--ignored", "--nocapture",
            env=env, timeout=1200,
        )
        print(positive.stdout, flush=True)
        assert evidence_path.is_file(), "Rust verifier did not emit Tokio evidence"
        evidence = json.loads(evidence_path.read_text(encoding="utf-8"))
        registry_packages = evidence["registry_packages"]
        assert evidence["lock_package_count"] == EXPECTED_LOCK_PACKAGES
        assert evidence["local_roots"] == EXPECTED_LOCAL_PACKAGES
        assert len(registry_packages) == EXPECTED_LOCK_PACKAGES - EXPECTED_LOCAL_PACKAGES
        assert not evidence["git_packages"]
        matched_files = sum(row["matched_files"] for row in registry_packages)
        assert matched_files > len(registry_packages)

        bad_pins = dict(pins1)
        victim = sorted(bad_pins)[0]
        bad_pins[victim] = "0" * 64
        bad_path = root / "tokio-bad-pins.json"
        bad_path.write_text(json.dumps(bad_pins, sort_keys=True), encoding="utf-8")
        bad_env = dict(env)
        bad_env["COMPOSER_TOKIO_PINS"] = str(bad_path)
        bad_env.pop("COMPOSER_TOKIO_EVIDENCE", None)
        negative = run_env(
            "cargo", "test", "--locked", "-p", "composer-integration",
            "pinned_tokio_full_lock_closure", "--", "--ignored", "--nocapture",
            env=bad_env, timeout=1200, require_success=False,
        )
        combined = negative.stdout + "\n" + negative.stderr
        assert negative.returncode != 0, "tampered dependency pin was accepted"
        assert (
            "resolved dependency checksum differs" in combined
            or "archive SHA-256 differs" in combined
        ), combined[-5000:]

        assert run_env("git", "-C", str(source), "status", "--porcelain").stdout.strip() == ""
        print("EVIDENCE_JSON " + json.dumps({
            "target": "tokio-rs/tokio",
            "target_sha": SHA,
            "lock_packages": EXPECTED_LOCK_PACKAGES,
            "local_packages": EXPECTED_LOCAL_PACKAGES,
            "registry_packages": len(registry_packages),
            "registry_archive_files_matched": matched_files,
            "independent_lock_resolutions_identical": True,
            "all_registry_archives_sha256_verified": True,
            "extracted_source_trees_match_archives": True,
            "tampered_pin_rejected": True,
            "original_checkout_unchanged": True,
            "third_party_code_executed": False,
        }, sort_keys=True), flush=True)


if __name__ == "__main__":
    main()
