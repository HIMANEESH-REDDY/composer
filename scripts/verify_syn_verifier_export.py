#!/usr/bin/env python3
"""Verify a frozen offline Syn verifier export and optional GitHub Sigstore attestation."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from syn_verifier_export import (  # noqa: E402
    BASE_IMAGE, EXPECTED_RUSTC, EXPECTED_CARGO_VERSION, IMAGE_TAG, PROFILE, REPOSITORY,
    RUST_SOURCE_COMMIT, WORKFLOW, GIT_SHA_RE, SHA256_RE,
    extract_safe_tar, sha256_file, validate_dependency_archive,
    validate_docker_save,
)

PREDICATE = "https://slsa.dev/provenance/v1"


def verify_attestation(path: Path, bundle: Path, provenance: dict) -> None:
    records = json.loads(path.read_text(encoding="utf-8"))
    if isinstance(records, dict):
        records = [records]
    expected_signer = (
        f"https://github.com/{REPOSITORY}/{WORKFLOW}@{provenance['source_ref']}"
    )
    expected_run = (
        f"https://github.com/{REPOSITORY}/actions/runs/"
        f"{provenance['run_id']}/attempts/{provenance['run_attempt']}"
    )
    bundle_sha = sha256_file(bundle)
    valid = False
    for record in records:
        result = record.get("verificationResult") or {}
        signature = result.get("signature") or {}
        certificate = signature.get("certificate") or {}
        statement = result.get("statement") or {}
        if certificate.get("issuer") != "https://token.actions.githubusercontent.com":
            continue
        if certificate.get("sourceRepositoryURI") != f"https://github.com/{REPOSITORY}":
            continue
        if certificate.get("githubWorkflowRepository") != REPOSITORY:
            continue
        if certificate.get("buildSignerURI") != expected_signer:
            continue
        if certificate.get("sourceRepositoryDigest") != provenance["source_commit"]:
            continue
        if certificate.get("buildSignerDigest") != provenance["source_commit"]:
            continue
        if certificate.get("sourceRepositoryRef") != provenance["source_ref"]:
            continue
        if certificate.get("runInvocationURI") != expected_run:
            continue
        if statement.get("predicateType") != PREDICATE:
            continue
        for subject in statement.get("subject") or []:
            if (
                subject.get("name") == bundle.name
                and (subject.get("digest") or {}).get("sha256") == bundle_sha
            ):
                valid = True
                break
        if valid:
            break
    if not valid:
        raise ValueError(
            "GitHub Sigstore attestation signer, workflow, run, source or bundle digest mismatch"
        )


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--attestation-json", type=Path)
    parser.add_argument("--expected-repository", default=REPOSITORY)
    parser.add_argument("--expected-commit")
    parser.add_argument("--expected-run-id")
    parser.add_argument("--expected-run-attempt")
    args = parser.parse_args()

    if args.expected_repository != REPOSITORY:
        raise ValueError("unexpected export repository")
    if not args.bundle.is_file():
        raise ValueError("export bundle is missing")
    sidecar = Path(str(args.bundle) + ".sha256")
    if sidecar.is_file():
        fields = sidecar.read_text(encoding="utf-8").strip().split()
        if len(fields) != 2 or fields[1] != args.bundle.name:
            raise ValueError("invalid bundle SHA-256 sidecar")
        if sha256_file(args.bundle) != fields[0]:
            raise ValueError("bundle SHA-256 sidecar mismatch")

    with tempfile.TemporaryDirectory(prefix="composer-syn-bundle-") as temp:
        root = Path(temp) / "bundle"
        extract_safe_tar(args.bundle, root)
        package = root / "syn-verifier-export"
        provenance_path = package / "provenance.json"
        if not provenance_path.is_file():
            raise ValueError("export provenance is missing")
        provenance = json.loads(provenance_path.read_text(encoding="utf-8"))
        if provenance.get("schema_version") != 1:
            raise ValueError("unsupported export provenance schema")
        for key, expected in (
            ("repository", REPOSITORY),
            ("workflow", WORKFLOW),
        ):
            if provenance.get(key) != expected:
                raise ValueError(f"export provenance mismatch: {key}")
        build_mode = provenance.get("build_mode")
        if build_mode == "github-actions":
            if provenance.get("source_ref") != "refs/heads/main":
                raise ValueError("GitHub export source ref must be main")
            if provenance.get("source_worktree_clean") is not True:
                raise ValueError("GitHub export source worktree must be clean")
            if not str(provenance.get("run_id", "")).isdigit() or not str(
                provenance.get("run_attempt", "")
            ).isdigit():
                raise ValueError("invalid GitHub export run identity")
        elif build_mode == "local-unattested":
            if provenance.get("source_ref") != "local/unattested":
                raise ValueError("local export source ref marker mismatch")
            if provenance.get("run_id") != "0" or provenance.get("run_attempt") != "0":
                raise ValueError("local export must use the explicit zero run identity")
            if args.attestation_json:
                raise ValueError("local-unattested exports cannot claim GitHub attestation")
        else:
            raise ValueError("unknown export build mode")
        source_commit = provenance.get("source_commit", "")
        if GIT_SHA_RE.fullmatch(source_commit) is None:
            raise ValueError("export source commit is not a full Git SHA")
        if args.expected_commit and source_commit != args.expected_commit:
            raise ValueError("export source commit does not match expected commit")
        if args.expected_run_id and provenance.get("run_id") != args.expected_run_id:
            raise ValueError("export run ID mismatch")
        if (
            args.expected_run_attempt
            and provenance.get("run_attempt") != args.expected_run_attempt
        ):
            raise ValueError("export run attempt mismatch")

        sums = {}
        for line in (package / "SHA256SUMS").read_text(encoding="utf-8").splitlines():
            digest, name = line.split("  ", 1)
            if name in sums or SHA256_RE.fullmatch(digest) is None:
                raise ValueError("invalid SHA256SUMS entry")
            sums[name] = digest
        expected_names = {
            "verifier-image.tar",
            "syn-dependencies.tar.gz",
            "image-provenance.json",
            "dependency-summary.json",
            "provenance.json",
            "Dockerfile.rustc-dev-verifier",
        }
        if set(sums) != expected_names:
            raise ValueError("bundle SHA256SUMS file set mismatch")
        for name, digest in sums.items():
            if sha256_file(package / name) != digest:
                raise ValueError(f"bundle file checksum mismatch: {name}")

        image = provenance["image"]
        dependencies = provenance["dependencies"]
        if image.get("tag") != IMAGE_TAG:
            raise ValueError("unexpected verifier image tag")
        if image.get("archive") != "verifier-image.tar":
            raise ValueError("unexpected verifier image archive path")
        if image.get("dockerfile") != "Dockerfile.rustc-dev-verifier":
            raise ValueError("unexpected verifier Dockerfile path")
        if dependencies.get("archive") != "syn-dependencies.tar.gz":
            raise ValueError("unexpected dependency archive path")
        if dependencies.get("summary") != "dependency-summary.json":
            raise ValueError("unexpected dependency summary path")
        if sha256_file(package / "Dockerfile.rustc-dev-verifier") != image["dockerfile_sha256"]:
            raise ValueError("exported Dockerfile digest mismatch")
        if sha256_file(package / image["archive"]) != image["archive_sha256"]:
            raise ValueError("verifier image archive digest mismatch")
        if package.joinpath(image["archive"]).stat().st_size != image["archive_bytes"]:
            raise ValueError("verifier image archive byte count mismatch")
        if sha256_file(package / dependencies["archive"]) != dependencies["archive_sha256"]:
            raise ValueError("dependency archive digest mismatch")
        if package.joinpath(dependencies["archive"]).stat().st_size != dependencies["archive_bytes"]:
            raise ValueError("dependency archive byte count mismatch")

        embedded_path = package / "image-provenance.json"
        embedded = json.loads(embedded_path.read_text(encoding="utf-8"))
        if embedded != image["embedded_provenance"]:
            raise ValueError("embedded image provenance differs from bundle provenance")
        if sha256_file(embedded_path) != image["embedded_provenance_sha256"]:
            raise ValueError("embedded image provenance digest mismatch")
        expected_embedded = {
            "schema_version": 1,
            "repository": REPOSITORY,
            "source_commit": source_commit,
            "profile": PROFILE,
            "base_image": BASE_IMAGE,
            "dockerfile_sha256": image["dockerfile_sha256"],
            "rust_source_commit": RUST_SOURCE_COMMIT,
            "rustc_version": EXPECTED_RUSTC,
        }
        for key, expected in expected_embedded.items():
            if embedded.get(key) != expected:
                raise ValueError(f"embedded image provenance mismatch: {key}")
        if GIT_SHA_RE.fullmatch(embedded.get("rust_source_tree_oid", "")) is None:
            raise ValueError("embedded Rust source Git tree OID invalid")
        for key in ("rust_source_tree_sha256", "rust_source_symlink_tree_sha256"):
            if SHA256_RE.fullmatch(embedded.get(key, "")) is None:
                raise ValueError(f"embedded Rust source digest invalid: {key}")

        labels = image["labels"]
        expected_labels = {
            "org.opencontainers.image.source": f"https://github.com/{REPOSITORY}",
            "org.opencontainers.image.revision": source_commit,
            "org.composer.verifier.profile": PROFILE,
            "org.composer.verifier.base": BASE_IMAGE,
            "org.composer.verifier.dockerfile.sha256": image["dockerfile_sha256"],
            "org.composer.verifier.rust-source.commit": RUST_SOURCE_COMMIT,
        }
        if labels != expected_labels:
            raise ValueError("image label provenance does not match expected build identity")
        descriptor = image.get("descriptor") or {}
        if descriptor.get("digest") != image.get("image_id"):
            raise ValueError("Docker image descriptor digest mismatch")
        if descriptor.get("media_type") not in {
            "application/vnd.oci.image.manifest.v1+json",
            "application/vnd.docker.distribution.manifest.v2+json",
        }:
            raise ValueError("unsupported Docker image descriptor media type")
        if not isinstance(descriptor.get("size"), int) or descriptor["size"] <= 0:
            raise ValueError("invalid Docker image descriptor size")
        config_digest = descriptor.get("config_digest", "")
        if not config_digest.startswith("sha256:") or SHA256_RE.fullmatch(
            config_digest.removeprefix("sha256:")
        ) is None:
            raise ValueError("invalid Docker image descriptor config digest")
        if SHA256_RE.fullmatch(image.get("config_sha256", "")) is None:
            raise ValueError("invalid Docker config fingerprint")
        image_identity = validate_docker_save(
            package / image["archive"], image["image_id"], IMAGE_TAG, labels,
            expected_config_digest=config_digest,
            expected_layer_diff_ids=image["layer_diff_ids"],
        )
        if image_identity["config_sha256"] != image["config_sha256"]:
            raise ValueError("Docker config fingerprint mismatch")
        if image_identity["layer_diff_ids"] != image["layer_diff_ids"]:
            raise ValueError("Docker layer fingerprints mismatch")

        summary_path = package / dependencies["summary"]
        if sha256_file(summary_path) != dependencies["summary_sha256"]:
            raise ValueError("dependency summary digest mismatch")
        summary = json.loads(summary_path.read_text(encoding="utf-8"))
        if summary.get("archive_sha256") != dependencies["archive_sha256"]:
            raise ValueError("dependency summary archive digest mismatch")
        if summary.get("manifest_sha256") != dependencies["manifest_sha256"]:
            raise ValueError("dependency manifest digest mismatch")
        if summary.get("cargo_lock_sha256") != dependencies["cargo_lock_sha256"]:
            raise ValueError("dependency lockfile fingerprint mismatch")
        if summary.get("lockfile_seed_sha256") != dependencies["lockfile_seed_sha256"]:
            raise ValueError("reviewed lockfile seed fingerprint mismatch")
        if summary.get("cargo_version", "").split()[1:2] != [EXPECTED_CARGO_VERSION]:
            raise ValueError("dependency summary Cargo version mismatch")
        if dependencies.get("cargo_version") != summary.get("cargo_version"):
            raise ValueError("dependency Cargo version provenance mismatch")
        if summary.get("lockfile_seed_sha256") != dependencies["lockfile_seed_sha256"]:
            raise ValueError("reviewed lockfile seed fingerprint mismatch")
        if summary.get("cargo_version", "").split()[1:2] != [EXPECTED_CARGO_VERSION]:
            raise ValueError("dependency summary Cargo version mismatch")
        if dependencies.get("cargo_version") != summary.get("cargo_version"):
            raise ValueError("dependency Cargo version provenance mismatch")
        if summary.get("cargo_version", "").split()[1:2] != [EXPECTED_CARGO_VERSION]:
            raise ValueError("dependency summary Cargo version mismatch")
        if dependencies.get("cargo_version") != summary.get("cargo_version"):
            raise ValueError("dependency Cargo version provenance mismatch")
        if summary.get("lockfile_seed_sha256") != dependencies["lockfile_seed_sha256"]:
            raise ValueError("reviewed lockfile seed fingerprint mismatch")
        if summary.get("cargo_version", "").split()[1:2] != [EXPECTED_CARGO_VERSION]:
            raise ValueError("dependency summary Cargo version mismatch")
        if dependencies.get("cargo_version") != summary.get("cargo_version"):
            raise ValueError("dependency Cargo version provenance mismatch")
        if summary.get("cargo_version", "").split()[1:2] != [EXPECTED_CARGO_VERSION]:
            raise ValueError("dependency summary Cargo version mismatch")
        if dependencies.get("cargo_version") != summary.get("cargo_version"):
            raise ValueError("dependency Cargo version provenance mismatch")
        if summary.get("cargo_version", "").split()[1:2] != [EXPECTED_CARGO_VERSION]:
            raise ValueError("dependency summary Cargo version mismatch")
        if dependencies.get("cargo_version") != summary.get("cargo_version"):
            raise ValueError("dependency Cargo version provenance mismatch")

        with tempfile.TemporaryDirectory(prefix="composer-syn-deps-") as temp_deps:
            dependency_manifest = validate_dependency_archive(
                package / dependencies["archive"], Path(temp_deps) / "extract"
            )
        if dependency_manifest["cargo"]["lockfile_sha256"] != dependencies["cargo_lock_sha256"]:
            raise ValueError("frozen Cargo.lock fingerprint mismatch")
        if dependency_manifest["lockfile_seed_sha256"] != dependencies["lockfile_seed_sha256"]:
            raise ValueError("reviewed lockfile seed fingerprint mismatch")
        if dependency_manifest["lockfile_seed_sha256"] != dependencies["lockfile_seed_sha256"]:
            raise ValueError("reviewed lockfile seed fingerprint mismatch")
        if dependency_manifest["lockfile_seed_sha256"] != dependencies["lockfile_seed_sha256"]:
            raise ValueError("reviewed lockfile seed fingerprint mismatch")
        if dependency_manifest["target"]["commit"] != dependencies["target_commit"]:
            raise ValueError("Syn source commit mismatch")
        if dependency_manifest["upstream"]["commit"] != dependencies["upstream_commit"]:
            raise ValueError("upstream source commit mismatch")
        if dependency_manifest["cargo"]["registry_package_count"] != dependencies["registry_packages"]:
            raise ValueError("Cargo registry package count mismatch")

        if args.attestation_json:
            if build_mode != "github-actions":
                raise ValueError("Sigstore attestation is only valid for GitHub Actions exports")
            verify_attestation(args.attestation_json, args.bundle, provenance)

        print("PASS bundle paths, checksums, source pins, Cargo lock and Git caches verified")
        print("PASS Docker config digest, layer diff IDs, pinned nightly and embedded provenance verified")
        if args.attestation_json:
            print("PASS GitHub Sigstore attestation signer, workflow, run and subject digest verified")
        elif build_mode == "local-unattested":
            print("NOTE local-unattested build; no GitHub Actions or Sigstore claim is made")
        else:
            print("NOTE GitHub Sigstore attestation not supplied; bundle integrity only")
        print(json.dumps({
            "bundle_sha256": sha256_file(args.bundle),
            "image_id": image["image_id"],
            "cargo_lock_sha256": dependencies["cargo_lock_sha256"],
            "registry_packages": dependencies["registry_packages"],
            "source_commit": source_commit,
            "build_mode": build_mode,
            "source_worktree_clean": provenance["source_worktree_clean"],
            "run_id": provenance["run_id"],
            "run_attempt": provenance["run_attempt"],
        }, sort_keys=True))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"ERROR {type(error).__name__}: {error}", file=sys.stderr)
        raise
