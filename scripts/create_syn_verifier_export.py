#!/usr/bin/env python3
"""Create a content-addressed, offline Syn verifier bundle from pinned inputs."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from syn_verifier_export import (  # noqa: E402
    BASE_IMAGE, EXPECTED_RUSTC, IMAGE_TAG, PROFILE, REPOSITORY,
    RUST_SOURCE_COMMIT, WORKFLOW, create_deterministic_tar,
    sha256_file, validate_dependency_archive, validate_docker_save,
    SHA256_RE, GIT_SHA_RE,
)


def run(args: list[str], timeout: int = 600) -> str:
    result = subprocess.run(
        args, text=True, encoding="utf-8", errors="replace",
        capture_output=True, timeout=timeout,
    )
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {args}\n"
            f"stdout: {result.stdout[-2000:]}\nstderr: {result.stderr[-3500:]}"
        )
    return result.stdout.strip()


def required_env(name: str) -> str:
    value = os.environ.get(name, "")
    if not value:
        raise RuntimeError(f"missing required GitHub Actions environment: {name}")
    return value


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--dependency-archive", type=Path, required=True)
    parser.add_argument("--dependency-summary", type=Path, required=True)
    parser.add_argument(
        "--local-unattested",
        action="store_true",
        help="Create an explicitly local, unsigned qualification bundle; never a GitHub attestation.",
    )
    args = parser.parse_args()

    if args.local_unattested:
        repository = REPOSITORY
        source_commit = run(["git", "-C", str(ROOT), "rev-parse", "HEAD"])
        source_ref = "local/unattested"
        run_id = "0"
        run_attempt = "0"
        source_worktree_clean = not bool(run([
            "git", "-C", str(ROOT), "status", "--porcelain", "--untracked-files=all"
        ]))
    else:
        repository = required_env("GITHUB_REPOSITORY")
        source_commit = required_env("GITHUB_SHA")
        source_ref = required_env("GITHUB_REF")
        run_id = required_env("GITHUB_RUN_ID")
        run_attempt = required_env("GITHUB_RUN_ATTEMPT")
        if repository != REPOSITORY or source_ref != "refs/heads/main":
            raise RuntimeError("export is authorized only for HIMANEESH-REDDY/composer main")
        if GIT_SHA_RE.fullmatch(source_commit) is None:
            raise RuntimeError("GITHUB_SHA must be a full lowercase Git commit SHA")
        if not run_id.isdigit() or not run_attempt.isdigit():
            raise RuntimeError("invalid GitHub run identity")
        source_worktree_clean = not bool(run([
            "git", "-C", str(ROOT), "status", "--porcelain", "--untracked-files=all"
        ]))
        if not source_worktree_clean:
            raise RuntimeError("GitHub export requires a clean source worktree")

    output = args.output_dir.resolve()
    dependency_archive = args.dependency_archive.resolve()
    dependency_summary_path = args.dependency_summary.resolve()
    if output.exists() and any(output.iterdir()):
        raise RuntimeError("output directory must be empty")
    if (
        not dependency_archive.is_file() or dependency_archive.is_symlink()
        or not dependency_summary_path.is_file() or dependency_summary_path.is_symlink()
    ):
        raise RuntimeError("verified dependency archive or summary is missing/unsafe")
    output.mkdir(parents=True, exist_ok=True)

    dockerfile = ROOT / "scripts" / "Dockerfile.rustc-dev-verifier"
    dockerfile_sha = sha256_file(dockerfile)
    image_id = run(["docker", "image", "inspect", "--format", "{{.Id}}", IMAGE_TAG])
    if not image_id.startswith("sha256:") or len(image_id) != 71:
        raise RuntimeError("Docker returned an invalid image content ID")
    labels_text = run([
        "docker", "image", "inspect",
        "--format", "{{json .Config.Labels}}", IMAGE_TAG,
    ])
    labels = json.loads(labels_text)
    expected_labels = {
        "org.opencontainers.image.source": f"https://github.com/{REPOSITORY}",
        "org.opencontainers.image.revision": source_commit,
        "org.composer.verifier.profile": PROFILE,
        "org.composer.verifier.base": BASE_IMAGE,
        "org.composer.verifier.dockerfile.sha256": dockerfile_sha,
        "org.composer.verifier.rust-source.commit": RUST_SOURCE_COMMIT,
    }
    for key, value in expected_labels.items():
        if labels.get(key) != value:
            raise RuntimeError(f"built image label mismatch: {key}")

    descriptor = json.loads(run([
        "docker", "image", "inspect",
        "--format", "{{json .Descriptor}}", IMAGE_TAG,
    ]))
    descriptor_config_digest = (descriptor.get("annotations") or {}).get("config.digest")
    descriptor_digest = descriptor.get("digest")
    descriptor_media_type = descriptor.get("mediaType")
    descriptor_size = descriptor.get("size")
    if descriptor_digest != image_id:
        raise RuntimeError("Docker image descriptor digest differs from inspected image ID")
    if descriptor_media_type not in {
        "application/vnd.oci.image.manifest.v1+json",
        "application/vnd.docker.distribution.manifest.v2+json",
    }:
        raise RuntimeError(f"unsupported Docker image descriptor media type: {descriptor_media_type}")
    if SHA256_RE.fullmatch(descriptor_config_digest.removeprefix("sha256:")) is None:
        raise RuntimeError("Docker image descriptor config digest is invalid")
    if not isinstance(descriptor_size, int) or descriptor_size <= 0:
        raise RuntimeError("Docker image descriptor size is invalid")
    inspected_layers = json.loads(run([
        "docker", "image", "inspect",
        "--format", "{{json .RootFS.Layers}}", IMAGE_TAG,
    ]))
    if not isinstance(inspected_layers, list) or not inspected_layers:
        raise RuntimeError("Docker image inspection returned no rootfs layers")

    image_archive = output / "verifier-image.tar"
    run(["docker", "save", "--output", str(image_archive), IMAGE_TAG], timeout=1200)
    image_identity = validate_docker_save(
        image_archive, image_id, IMAGE_TAG, expected_labels,
        expected_config_digest=descriptor_config_digest,
        expected_layer_diff_ids=inspected_layers,
    )

    # Inspect embedded metadata without starting the image or running its
    # entrypoint. The temporary container is never started.
    container_name = f"composer-export-{run_id}-{run_attempt}"
    container_id = run([
        "docker", "create", "--name", container_name,
        "--entrypoint", "/bin/true", IMAGE_TAG,
    ])
    embedded_path = output / "image-provenance.json"
    try:
        run([
            "docker", "cp",
            f"{container_id}:/opt/composer-verifier-provenance.json",
            str(embedded_path),
        ])
    finally:
        subprocess.run(
            ["docker", "rm", container_id],
            capture_output=True, text=True, timeout=45,
        )

    embedded = json.loads(embedded_path.read_text(encoding="utf-8"))
    expected_embedded = {
        "schema_version": 1,
        "repository": REPOSITORY,
        "source_commit": source_commit,
        "profile": PROFILE,
        "base_image": BASE_IMAGE,
        "dockerfile_sha256": dockerfile_sha,
        "rust_source_commit": RUST_SOURCE_COMMIT,
        "rustc_version": EXPECTED_RUSTC,
    }
    for key, value in expected_embedded.items():
        if embedded.get(key) != value:
            raise RuntimeError(f"embedded image provenance mismatch: {key}")
    if GIT_SHA_RE.fullmatch(embedded.get("rust_source_tree_oid", "")) is None:
        raise RuntimeError("embedded Rust source Git tree OID invalid")
    for key in ("rust_source_tree_sha256", "rust_source_symlink_tree_sha256"):
        if SHA256_RE.fullmatch(embedded.get(key, "")) is None:
            raise RuntimeError(f"embedded Rust source digest invalid: {key}")

    dependency_summary = json.loads(
        dependency_summary_path.read_text(encoding="utf-8")
    )
    dependency_sha = sha256_file(dependency_archive)
    if dependency_summary.get("archive_sha256") != dependency_sha:
        raise RuntimeError("dependency archive does not match its export summary")
    if dependency_summary.get("archive_bytes") != dependency_archive.stat().st_size:
        raise RuntimeError("dependency archive byte count mismatch")
    with tempfile.TemporaryDirectory(prefix="composer-syn-export-verify-") as temp:
        dependency_root = Path(temp) / "extracted"
        dependency_manifest = validate_dependency_archive(
            dependency_archive, dependency_root
        )
        actual_manifest_sha = sha256_file(
            dependency_root / "syn-dependencies" / "manifest.json"
        )
    if dependency_summary.get("manifest_sha256") != actual_manifest_sha:
        raise RuntimeError("dependency manifest does not match its export summary")
    if dependency_summary.get("cargo_lock_sha256") != dependency_manifest["cargo"]["lockfile_sha256"]:
        raise RuntimeError("dependency summary Cargo.lock fingerprint mismatch")
    if dependency_summary.get("lockfile_seed_sha256") != dependency_manifest["lockfile_seed_sha256"]:
        raise RuntimeError("dependency summary lockfile seed fingerprint mismatch")
    if dependency_summary.get("cargo_version") != dependency_manifest["cargo_version"]:
        raise RuntimeError("dependency summary Cargo version mismatch")

    shutil.copy2(dependency_archive, output / "syn-dependencies.tar.gz")
    shutil.copy2(dependency_summary_path, output / "dependency-summary.json")
    shutil.copy2(dockerfile, output / "Dockerfile.rustc-dev-verifier")
    provenance = {
        "schema_version": 1,
        "repository": repository,
        "workflow": WORKFLOW,
        "source_commit": source_commit,
        "source_ref": source_ref,
        "run_id": run_id,
        "run_attempt": run_attempt,
        "build_mode": "local-unattested" if args.local_unattested else "github-actions",
        "source_worktree_clean": source_worktree_clean,
        "image": {
            "tag": IMAGE_TAG,
            "image_id": image_id,
            "descriptor": {
                "digest": descriptor_digest,
                "media_type": descriptor_media_type,
                "size": descriptor_size,
                "config_digest": descriptor_config_digest,
            },
            "config_sha256": image_identity["config_sha256"],
            "layer_diff_ids": image_identity["layer_diff_ids"],
            "archive": "verifier-image.tar",
            "archive_bytes": image_archive.stat().st_size,
            "archive_sha256": sha256_file(image_archive),
            "dockerfile": "Dockerfile.rustc-dev-verifier",
            "dockerfile_sha256": dockerfile_sha,
            "embedded_provenance_sha256": sha256_file(embedded_path),
            "embedded_provenance": embedded,
            "labels": expected_labels,
        },
        "dependencies": {
            "archive": "syn-dependencies.tar.gz",
            "archive_bytes": dependency_archive.stat().st_size,
            "archive_sha256": dependency_sha,
            "summary": "dependency-summary.json",
            "summary_sha256": sha256_file(dependency_summary_path),
            "manifest_sha256": dependency_summary["manifest_sha256"],
            "cargo_lock_sha256": dependency_summary["cargo_lock_sha256"],
            "lockfile_seed_sha256": dependency_manifest["lockfile_seed_sha256"],
            "cargo_version": dependency_manifest["cargo_version"],
            "target_commit": dependency_manifest["target"]["commit"],
            "upstream_commit": dependency_manifest["upstream"]["commit"],
            "registry_packages": dependency_manifest["cargo"]["registry_package_count"],
        },
        "sandbox_contract": {
            "runtime_network": "none",
            "runtime_image_pull": "never",
            "filesystem": (
                "read-only except bounded private tmpfs and explicitly mounted "
                "inputs/results"
            ),
            "capabilities": "all dropped",
            "no_new_privileges": True,
            "provider_access_guard": (
                "unchanged; this export workflow does not launch Composer discovery"
            ),
        },
    }
    (output / "provenance.json").write_text(
        json.dumps(provenance, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )

    names = (
        "verifier-image.tar",
        "syn-dependencies.tar.gz",
        "image-provenance.json",
        "dependency-summary.json",
        "provenance.json",
        "Dockerfile.rustc-dev-verifier",
    )
    (output / "SHA256SUMS").write_text(
        "".join(f"{sha256_file(output / name)}  {name}\n" for name in names),
        encoding="utf-8",
    )

    bundle = output.parent / "syn-verifier-export.tar.gz"
    create_deterministic_tar(output, bundle, "syn-verifier-export")
    sidecar = output.parent / "syn-verifier-export.tar.gz.sha256"
    with sidecar.open("x", encoding="utf-8", newline="\n") as stream:
        stream.write(f"{sha256_file(bundle)}  {bundle.name}\n")
    print("PASS immutable image config, labels, layer digests and embedded provenance verified", flush=True)
    print("PASS dependency archive and every pinned Cargo/Git input verified", flush=True)
    print("SYN_VERIFIER_EXPORT " + json.dumps({
        "bundle": str(bundle),
        "bytes": bundle.stat().st_size,
        "sha256": sha256_file(bundle),
        "image_id": image_id,
        "dependency_archive_sha256": dependency_sha,
        "cargo_lock_sha256": dependency_summary["cargo_lock_sha256"],
        "run_id": run_id,
        "run_attempt": run_attempt,
    }, sort_keys=True), flush=True)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"ERROR {type(error).__name__}: {error}", file=sys.stderr)
        raise
