#!/usr/bin/env python3
"""Fetch pinned Syn inputs and export a hash-verified offline Cargo closure.

Only git clone/fetch and cargo fetch are run on the networked preparation host.
No target build script, procedural macro, test, benchmark, or package build runs.
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from syn_verifier_export import (  # noqa: E402
    UPSTREAM_COMMIT, UPSTREAM_PACKAGE, UPSTREAM_URL, TARGET_COMMIT,
    TARGET_REPOSITORY, TARGET_URL, EXPECTED_CARGO_VERSION,
    create_deterministic_tar, file_manifest, local_workspace_package_names,
    sha256_file, validate_cargo_inputs,
)

ALIAS = "composer_git_the_algorithms_rust"


def run(args: list[str], cwd: Path, env: dict[str, str], timeout: int = 240) -> str:
    result = subprocess.run(
        args, cwd=cwd, env=env, text=True, encoding="utf-8",
        errors="replace", capture_output=True, timeout=timeout,
    )
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {args}\n"
            f"stdout: {result.stdout[-2500:]}\nstderr: {result.stderr[-4500:]}"
        )
    return result.stdout


def clone_exact(url: str, commit: str, destination: Path, env: dict[str, str]) -> None:
    run(
        ["git", "clone", "--quiet", "--filter=blob:none", "--no-checkout",
         "--config", "core.autocrlf=false", "--config", "credential.helper=",
         url, str(destination)],
        ROOT, env, timeout=180,
    )
    run(
        ["git", "-C", str(destination), "fetch", "--quiet", "--depth", "1",
         "origin", commit],
        ROOT, env, timeout=240,
    )
    run(
        ["git", "-C", str(destination), "checkout", "--quiet", "--detach", commit],
        ROOT, env, timeout=180,
    )
    observed = run(
        ["git", "-C", str(destination), "rev-parse", "HEAD"], ROOT, env
    ).strip()
    if observed != commit:
        raise RuntimeError(f"pinned source mismatch: {observed} != {commit}")
    dirty = run(
        ["git", "-C", str(destination), "status", "--porcelain",
         "--untracked-files=all"],
        ROOT, env,
    )
    if dirty:
        raise RuntimeError(f"pinned source checkout is dirty: {destination}")


def copy_required(source: Path, destination: Path) -> None:
    if not source.is_dir() or source.is_symlink():
        raise RuntimeError(f"required Cargo cache directory missing: {source}")
    shutil.copytree(source, destination, symlinks=True)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--cargo-home", type=Path, required=True)
    parser.add_argument(
        "--lockfile-seed", type=Path,
        help="Reviewed Cargo.lock for the exact pinned Syn manifest plus Git dependency.",
    )
    parser.add_argument(
        "--write-lockfile-seed", type=Path,
        help="One-time bootstrap only: write the newly resolved lockfile to this new path.",
    )
    args = parser.parse_args()
    if args.lockfile_seed and args.write_lockfile_seed:
        raise RuntimeError("choose a lockfile seed or one-time seed generation, not both")

    output = args.output_dir.resolve()
    cargo_home = args.cargo_home.resolve()
    if output.exists() and any(output.iterdir()):
        raise RuntimeError("output directory must be empty")
    if cargo_home.exists() and any(cargo_home.iterdir()):
        raise RuntimeError("Cargo home must be fresh; refusing a mixed cache")
    output.mkdir(parents=True, exist_ok=True)
    cargo_home.mkdir(parents=True, exist_ok=True)

    env = dict(os.environ)
    cargo_version = run(["cargo", "--version"], ROOT, env)
    rustc_version = run(["rustc", "--version"], ROOT, env)
    if len(cargo_version.split()) < 2 or cargo_version.split()[1] != EXPECTED_CARGO_VERSION:
        raise RuntimeError(f"expected pinned Cargo {EXPECTED_CARGO_VERSION}, got: {cargo_version.strip()}")
    if len(rustc_version.split()) < 2 or rustc_version.split()[1] != EXPECTED_CARGO_VERSION:
        raise RuntimeError(f"expected pinned rustc {EXPECTED_CARGO_VERSION}, got: {rustc_version.strip()}")

    cargo_version = run(["cargo", "--version"], ROOT, env)
    rustc_version = run(["rustc", "--version"], ROOT, env)
    if len(cargo_version.split()) < 2 or cargo_version.split()[1] != EXPECTED_CARGO_VERSION:
        raise RuntimeError(f"expected pinned Cargo {EXPECTED_CARGO_VERSION}, got: {cargo_version.strip()}")
    if len(rustc_version.split()) < 2 or rustc_version.split()[1] != EXPECTED_CARGO_VERSION:
        raise RuntimeError(f"expected pinned rustc {EXPECTED_CARGO_VERSION}, got: {rustc_version.strip()}")

    cargo_version = run(["cargo", "--version"], ROOT, env)
    rustc_version = run(["rustc", "--version"], ROOT, env)
    if len(cargo_version.split()) < 2 or cargo_version.split()[1] != EXPECTED_CARGO_VERSION:
        raise RuntimeError(f"expected pinned Cargo {EXPECTED_CARGO_VERSION}, got: {cargo_version.strip()}")
    if len(rustc_version.split()) < 2 or rustc_version.split()[1] != EXPECTED_CARGO_VERSION:
        raise RuntimeError(f"expected pinned rustc {EXPECTED_CARGO_VERSION}, got: {rustc_version.strip()}")

    env.update({
        "CARGO_HOME": str(cargo_home),
        "CARGO_REGISTRIES_CRATES_IO_PROTOCOL": "sparse",
        "CARGO_NET_RETRY": "3",
        "CARGO_NET_OFFLINE": "false",
        "CARGO_NET_GIT_FETCH_WITH_CLI": "true",
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_ALLOW_PROTOCOL": "https",
    })

    with tempfile.TemporaryDirectory(prefix="composer-syn-export-") as temp:
        workspace = Path(temp)
        target = workspace / "target-checkout"
        upstream = workspace / "upstream-checkout"
        prefetch = workspace / "prefetch"

        clone_exact(TARGET_URL, TARGET_COMMIT, target, env)
        clone_exact(UPSTREAM_URL, UPSTREAM_COMMIT, upstream, env)

        original_manifest = target / "Cargo.toml"
        original_lock = target / "Cargo.lock"
        if not original_manifest.is_file():
            raise RuntimeError("pinned Syn source must contain Cargo.toml")
        original_lock_sha = sha256_file(original_lock) if original_lock.is_file() else None
        if args.lockfile_seed:
            seed = args.lockfile_seed.resolve()
            if not seed.is_file() or seed.is_symlink():
                raise RuntimeError("reviewed Cargo.lock seed is missing or not a regular file")
            if original_lock.is_file():
                raise RuntimeError(
                    "pinned target now contains Cargo.lock; reconcile it with the reviewed seed"
                )
            seed_sha = sha256_file(seed)
        else:
            seed = None
            seed_sha = None
            if not original_lock.is_file() and not args.write_lockfile_seed:
                raise RuntimeError(
                    "target has no Cargo.lock; supply a reviewed seed or explicitly "
                    "request one-time --write-lockfile-seed generation"
                )
            if args.write_lockfile_seed:
                seed_destination = args.write_lockfile_seed.resolve()
                if seed_destination.exists():
                    raise RuntimeError("refusing to overwrite an existing lockfile seed")

        local_names = local_workspace_package_names(target)
        shutil.copytree(target, prefetch, ignore=shutil.ignore_patterns(".git"))

        manifest = prefetch / "Cargo.toml"
        text = manifest.read_text(encoding="utf-8")
        if text.count("[dependencies]") > 1 or ALIAS in text:
            raise RuntimeError("unexpected Syn dependency manifest shape")
        dependency = (
            f'{ALIAS} = {{ package = "{UPSTREAM_PACKAGE}", '
            f'git = "{UPSTREAM_URL}", rev = "{UPSTREAM_COMMIT}" }}'
        )
        if "[dependencies]" in text:
            text = text.replace("[dependencies]", "[dependencies]\n" + dependency, 1)
        else:
            text += "\n[dependencies]\n" + dependency + "\n"
        manifest.write_text(text, encoding="utf-8", newline="\n")

        lock_path = prefetch / "Cargo.lock"
        if seed is not None:
            shutil.copy2(seed, lock_path)

        # Cargo fetch resolves/downloads only. The reviewed seed path is locked
        # from the first invocation; only the one-time bootstrap may resolve.
        if seed is not None or original_lock.is_file():
            fetch_command = ["cargo", "fetch", "--locked", "--manifest-path", str(manifest)]
            fetch_log = run(fetch_command, ROOT, env, timeout=900)
        else:
            fetch_command = ["cargo", "fetch", "--manifest-path", str(manifest)]
            fetch_log = run(fetch_command, ROOT, env, timeout=900)
        if not lock_path.is_file():
            raise RuntimeError("Cargo fetch did not produce a lockfile")
        locked_bytes = lock_path.read_bytes()
        run(
            ["cargo", "fetch", "--locked", "--manifest-path", str(manifest)],
            ROOT, env, timeout=900,
        )
        if lock_path.read_bytes() != locked_bytes:
            raise RuntimeError("Cargo.lock changed during the locked fetch")

        if args.write_lockfile_seed:
            seed_destination = args.write_lockfile_seed.resolve()
            seed_destination.parent.mkdir(parents=True, exist_ok=True)
            with seed_destination.open("xb") as stream:
                stream.write(locked_bytes)
            seed_sha = sha256_file(seed_destination)
            print(f"LOCKFILE_SEED_CREATED {seed_destination} sha256={seed_sha}", flush=True)
        else:
            seed_sha = sha256_file(lock_path)

        cargo_inventory = validate_cargo_inputs(
            cargo_home, lock_path, local_names, UPSTREAM_COMMIT
        )
        lock = tomllib.loads(lock_path.read_text(encoding="utf-8"))
        if not any(
            item.get("name") == UPSTREAM_PACKAGE
            and item.get("source", "").endswith("#" + UPSTREAM_COMMIT)
            for item in lock.get("package", [])
        ):
            raise RuntimeError("generated lockfile does not bind the reviewed Git dependency")

        stage = workspace / "syn-dependencies"
        stage.mkdir()
        shutil.copytree(target, stage / "target-checkout", symlinks=True)
        shutil.copytree(upstream, stage / "upstream-checkout", symlinks=True)
        shutil.copy2(lock_path, stage / "Cargo.lock")
        (stage / "prefetch-Cargo.toml").write_bytes(manifest.read_bytes())

        cargo_stage = stage / "cargo"
        (cargo_stage / "registry").mkdir(parents=True)
        (cargo_stage / "git").mkdir(parents=True)
        copy_required(cargo_home / "registry" / "cache",
                      cargo_stage / "registry" / "cache")
        copy_required(cargo_home / "registry" / "index",
                      cargo_stage / "registry" / "index")
        copy_required(cargo_home / "git" / "db",
                      cargo_stage / "git" / "db")
        copy_required(cargo_home / "git" / "checkouts",
                      cargo_stage / "git" / "checkouts")

        manifest_data = {
            "schema_version": 1,
            "target": {
                "repository": TARGET_REPOSITORY,
                "url": TARGET_URL,
                "commit": TARGET_COMMIT,
            },
            "upstream": {
                "repository": UPSTREAM_URL,
                "commit": UPSTREAM_COMMIT,
                "package": UPSTREAM_PACKAGE,
            },
            "cargo": cargo_inventory,
            "syn_original_lockfile_sha256": original_lock_sha,
            "lockfile_seed_sha256": seed_sha,
            "cargo_version": cargo_version.strip(),
            "rustc_version": rustc_version.strip(),
            "fetch_command": [
                "cargo", "fetch", "--locked", "--manifest-path", "prefetch/Cargo.toml"
            ],
            "prefetch_manifest_sha256": sha256_file(manifest),
            "network_policy": (
                "HTTPS permitted only for exact pinned source clones and cargo fetch; "
                "no target code, build script, proc macro, test or benchmark executed"
            ),
            "files": file_manifest(stage),
        }
        (stage / "manifest.json").write_text(
            json.dumps(manifest_data, indent=2, sort_keys=True) + "\n",
            encoding="utf-8",
        )

        archive = output / "syn-dependencies.tar.gz"
        create_deterministic_tar(stage, archive, "syn-dependencies")
        summary = {
            "schema_version": 1,
            "archive": archive.name,
            "archive_bytes": archive.stat().st_size,
            "archive_sha256": sha256_file(archive),
            "manifest_sha256": sha256_file(stage / "manifest.json"),
            "cargo_lock_sha256": cargo_inventory["lockfile_sha256"],
            "lockfile_seed_sha256": seed_sha,
            "cargo_version": cargo_version.strip(),
            "registry_packages": cargo_inventory["registry_package_count"],
            "registry_archive_bytes": cargo_inventory["registry_archive_bytes"],
            "target_commit": TARGET_COMMIT,
            "upstream_commit": UPSTREAM_COMMIT,
        }
        (output / "syn-dependencies.summary.json").write_text(
            json.dumps(summary, indent=2, sort_keys=True) + "\n",
            encoding="utf-8",
        )
        print("PASS exact pinned target and upstream Git checkouts verified", flush=True)
        print("PASS Cargo.lock and every registry archive/index entry verified", flush=True)
        print("PASS Cargo Git cache contains the exact upstream commit", flush=True)
        print("DEPENDENCY_EXPORT " + json.dumps(summary, sort_keys=True), flush=True)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"ERROR {type(error).__name__}: {error}", file=sys.stderr)
        raise
