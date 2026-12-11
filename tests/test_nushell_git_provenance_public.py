"""Full strict dependency/provenance acceptance for pinned Nushell.

The pinned Nushell commit uses a mutable reedline branch override, but its
committed Cargo.lock freezes that dependency to a full Git commit. Composer
must verify that exact commit and an independently pinned tree before any
third-party build can execute.
"""
from __future__ import annotations

import json
import os
import subprocess
import tempfile
import tomllib
from pathlib import Path

from test_pinned_public_multifile import ROOT, clone_exact

REPO = "https://github.com/nushell/nushell.git"
SHA = "2141b6b6e14a43954914d61f981a02c183b1e10a"
REEDLINE_SOURCE = "git+https://github.com/nushell/reedline?branch=main#5004447cbc728b4de325e89aca298a5e528ec54d"
REEDLINE_COMMIT = "5004447cbc728b4de325e89aca298a5e528ec54d"
REEDLINE_TREE = "3e2e9362f840fd4ade44c0103e6b5fc493a96925"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
EXPECTED_PACKAGES = 1011
EXPECTED_REGISTRY = 964
EXPECTED_LOCAL = 46


def run_env(*args: str, cwd: Path = ROOT, env: dict[str, str] | None = None,
            timeout: int = 1800, require_success: bool = True) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        list(args), cwd=cwd, env=env, text=True, capture_output=True,
        encoding="utf-8", errors="replace", timeout=timeout,
    )
    if require_success and result.returncode != 0:
        raise RuntimeError(
            f"Exit {result.returncode}: {args}\n"
            f"stdout: {result.stdout[-5000:]}\n"
            f"stderr: {result.stderr[-8000:]}"
        )
    return result


def main():
    with tempfile.TemporaryDirectory(prefix="composer-nushell-provenance-") as temp:
        root = Path(temp)
        source = root / "nushell"
        clone_exact(REPO, SHA, source)
        original_lock = (source / "Cargo.lock").read_bytes()
        parsed = tomllib.loads(original_lock.decode())
        packages = parsed["package"]

        pins: dict[str, str] = {}
        local: set[str] = set()
        git_sources: list[str] = []
        for package in packages:
            source_kind = package.get("source")
            if source_kind is None:
                local.add(package["name"])
            elif source_kind == CRATES_IO:
                checksum = package.get("checksum")
                assert isinstance(checksum, str) and len(checksum) == 64
                key = f'{package["name"]}@{package["version"]}'
                assert key not in pins, key
                pins[key] = checksum
            elif source_kind.startswith("git+"):
                git_sources.append(source_kind)
            else:
                raise AssertionError(f"unsupported source: {source_kind}")

        assert len(packages) == EXPECTED_PACKAGES
        assert len(pins) == EXPECTED_REGISTRY
        assert len(local) == EXPECTED_LOCAL
        assert git_sources == [REEDLINE_SOURCE]

        cargo_home = root / "cargo-home"
        cargo_home.mkdir()
        env = os.environ.copy()
        env["CARGO_HOME"] = str(cargo_home)
        run_env(
            "cargo", "fetch", "--locked", "--manifest-path", str(source / "Cargo.toml"),
            cwd=source, env=env, timeout=1800,
        )
        metadata_result = run_env(
            "cargo", "metadata", "--locked", "--format-version", "1",
            "--manifest-path", str(source / "Cargo.toml"),
            cwd=source, env=env, timeout=1800,
        )
        metadata = json.loads(metadata_result.stdout)
        git_root = (cargo_home / "git" / "checkouts").resolve()
        reedline = [
            package for package in metadata["packages"]
            if package.get("name") == "reedline" and package.get("source") == REEDLINE_SOURCE
        ]
        assert len(reedline) == 1, reedline
        manifest = Path(reedline[0]["manifest_path"]).resolve()
        relative = manifest.relative_to(git_root)
        reedline[0]["manifest_path"] = "/tmp/cargo/git/checkouts/" + relative.as_posix()

        checkout = manifest.parent
        assert run_env("git", "-C", str(checkout), "rev-parse", "HEAD").stdout.strip() == REEDLINE_COMMIT
        assert run_env("git", "-C", str(checkout), "rev-parse", "HEAD^{tree}").stdout.strip() == REEDLINE_TREE
        assert (source / "Cargo.lock").read_bytes() == original_lock
        assert run_env("git", "-C", str(source), "status", "--porcelain").stdout.strip() == ""

        pins_path = root / "pins.json"
        locals_path = root / "locals.json"
        git_pins_path = root / "git-pins.json"
        metadata_path = root / "metadata.json"
        evidence_path = root / "evidence.json"
        pins_path.write_text(json.dumps(pins, sort_keys=True), encoding="utf-8")
        locals_path.write_text(json.dumps(sorted(local)), encoding="utf-8")
        git_pins_path.write_text(
            json.dumps({REEDLINE_SOURCE: REEDLINE_TREE}, sort_keys=True),
            encoding="utf-8",
        )
        metadata_path.write_text(json.dumps(metadata), encoding="utf-8")

        test_env = os.environ.copy()
        test_env.update({
            "COMPOSER_NUSHELL_LOCK": str(source / "Cargo.lock"),
            "COMPOSER_NUSHELL_REGISTRY": str(cargo_home / "registry"),
            "COMPOSER_NUSHELL_GIT_CACHE": str(cargo_home / "git"),
            "COMPOSER_NUSHELL_PINS": str(pins_path),
            "COMPOSER_NUSHELL_LOCALS": str(locals_path),
            "COMPOSER_NUSHELL_GIT_PINS": str(git_pins_path),
            "COMPOSER_NUSHELL_METADATA": str(metadata_path),
            "COMPOSER_NUSHELL_EVIDENCE": str(evidence_path),
        })
        positive = run_env(
            "cargo", "test", "--locked", "-p", "composer-integration",
            "pinned_nushell_full_lock_closure", "--", "--ignored", "--nocapture",
            env=test_env, timeout=2400,
        )
        print(positive.stdout, flush=True)
        evidence = json.loads(evidence_path.read_text(encoding="utf-8"))
        assert evidence["lock_package_count"] == EXPECTED_PACKAGES
        assert len(evidence["registry_packages"]) == EXPECTED_REGISTRY
        assert len(evidence["git_packages"]) == 1
        assert evidence["git_packages"][0]["commit"] == REEDLINE_COMMIT
        assert evidence["git_packages"][0]["reviewed_tree"] == REEDLINE_TREE
        assert evidence["git_packages"][0]["matched_files"] == 125
        assert evidence["git_packages"][0]["mutable_manifest_selector"] is True

        bad_git_pins = root / "bad-git-pins.json"
        bad_git_pins.write_text(
            json.dumps({REEDLINE_SOURCE: "0" * 40}), encoding="utf-8"
        )
        bad_env = dict(test_env)
        bad_env["COMPOSER_NUSHELL_GIT_PINS"] = str(bad_git_pins)
        bad_env.pop("COMPOSER_NUSHELL_EVIDENCE", None)
        negative = run_env(
            "cargo", "test", "--locked", "-p", "composer-integration",
            "pinned_nushell_full_lock_closure", "--", "--ignored", "--nocapture",
            env=bad_env, timeout=2400, require_success=False,
        )
        combined = negative.stdout + "\n" + negative.stderr
        assert negative.returncode != 0, "tampered reedline tree pin was accepted"
        assert "Git cache commit/tree differs" in combined, combined[-6000:]

        assert (source / "Cargo.lock").read_bytes() == original_lock
        assert run_env("git", "-C", str(source), "status", "--porcelain").stdout.strip() == ""
        print("EVIDENCE_JSON " + json.dumps({
            "target": "nushell/nushell",
            "target_sha": SHA,
            "lock_packages": EXPECTED_PACKAGES,
            "registry_packages": EXPECTED_REGISTRY,
            "local_packages": EXPECTED_LOCAL,
            "git_packages": 1,
            "reedline_locked_commit": REEDLINE_COMMIT,
            "reedline_reviewed_tree": REEDLINE_TREE,
            "reedline_tree_files_matched": 125,
            "mutable_branch_not_trusted_as_identity": True,
            "tampered_git_tree_rejected": True,
            "original_checkout_unchanged": True,
            "third_party_code_executed": False,
        }, sort_keys=True), flush=True)


if __name__ == "__main__":
    main()
