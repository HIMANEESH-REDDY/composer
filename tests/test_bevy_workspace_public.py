"""Pinned Bevy workspace-topology acceptance for Composer.

This verifies workspace discovery/admission only. Bevy does not commit a root
Cargo.lock at this revision, so this test does not claim full dependency
resolution or compilation of Bevy.
"""
from __future__ import annotations

import json
import os
import subprocess
import tempfile
from pathlib import Path

from test_pinned_public_multifile import ROOT, clone_exact

REPO = "https://github.com/bevyengine/bevy.git"
SHA = "5c485c424a0834de2a701c85af364ec72367bb22"
EXPECTED_MEMBERS = 101


def run(*args: str, cwd: Path = ROOT, env: dict[str, str] | None = None,
        timeout: int = 900) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        list(args), cwd=cwd, env=env, text=True, capture_output=True,
        encoding="utf-8", errors="replace", timeout=timeout,
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"Exit {result.returncode}: {args}\n"
            f"stdout: {result.stdout[-6000:]}\n"
            f"stderr: {result.stderr[-8000:]}"
        )
    return result


def main() -> None:
    with tempfile.TemporaryDirectory(prefix="composer-bevy-topology-") as temp:
        root = Path(temp)
        bevy = root / "bevy"
        clone_exact(REPO, SHA, bevy)
        assert run("git", "-C", str(bevy), "rev-parse", "HEAD").stdout.strip() == SHA
        assert run("git", "-C", str(bevy), "status", "--porcelain").stdout.strip() == ""

        cargo_home = root / "cargo-home"
        cargo_home.mkdir()
        env = os.environ.copy()
        env["CARGO_HOME"] = str(cargo_home)
        metadata_result = run(
            "cargo", "metadata", "--offline", "--no-deps", "--format-version", "1",
            "--manifest-path", str(bevy / "Cargo.toml"),
            cwd=bevy, env=env,
        )
        metadata = json.loads(metadata_result.stdout)
        member_ids = metadata["workspace_members"]
        assert len(member_ids) == EXPECTED_MEMBERS, (
            f"pinned Bevy workspace changed: {len(member_ids)} != {EXPECTED_MEMBERS}"
        )
        packages = {package["id"]: package for package in metadata["packages"]}
        manifests = {
            Path(packages[member]["manifest_path"]).resolve().relative_to(bevy.resolve()).as_posix()
            for member in member_ids
        }
        assert "Cargo.toml" in manifests
        assert "crates/bevy_ecs/fuzz/Cargo.toml" not in manifests
        assert "tests-integration/Cargo.toml" not in manifests

        generated_lock = bevy / "Cargo.lock"
        if generated_lock.exists():
            generated_lock.unlink()
        assert run("git", "-C", str(bevy), "status", "--porcelain").stdout.strip() == ""

        metadata_path = root / "bevy.metadata.json"
        metadata_path.write_text(json.dumps(metadata), encoding="utf-8")
        test_env = os.environ.copy()
        test_env.update({
            "COMPOSER_BEVY_ROOT": str(bevy.resolve()),
            "COMPOSER_BEVY_METADATA": str(metadata_path.resolve()),
            "CARGO_BUILD_JOBS": "1",
        })

        evidence_lines: list[str] = []
        for trial in range(1, 4):
            result = run(
                "cargo", "test", "--locked", "-p", "composer-integration", "--lib",
                "pinned_bevy_workspace_matches_cargo", "--", "--ignored", "--nocapture",
                env=test_env, timeout=1200,
            )
            print(result.stdout, flush=True)
            evidence = [
                line for line in result.stdout.splitlines()
                if "BEVY_TOPOLOGY_EVIDENCE " in line
            ]
            assert len(evidence) == 1, result.stdout[-4000:]
            evidence_lines.append(evidence[0])
            print(f"BEVY_TRIAL_{trial}=PASS", flush=True)

        assert len(set(evidence_lines)) == 1
        assert run("git", "-C", str(bevy), "status", "--porcelain").stdout.strip() == ""
        print("EVIDENCE_JSON " + json.dumps({
            "target": "bevyengine/bevy",
            "target_sha": SHA,
            "workspace_members": EXPECTED_MEMBERS,
            "cargo_metadata_agrees": True,
            "root_package_included": True,
            "excluded_fuzz_rejected": True,
            "excluded_integration_tests_rejected": True,
            "repetitions": 3,
            "original_checkout_unchanged": True,
            "dependency_resolution_claimed": False,
            "bevy_compilation_claimed": False,
        }, sort_keys=True), flush=True)


if __name__ == "__main__":
    main()
