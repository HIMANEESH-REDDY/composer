from __future__ import annotations

import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import syn_verifier_export as export


def git(args: list[str], cwd: Path | None = None) -> str:
    result = subprocess.run(
        ["git", *args], cwd=cwd, text=True, encoding="utf-8",
        errors="replace", capture_output=True, check=True,
    )
    return result.stdout.strip()


class SynVerifierExportTests(unittest.TestCase):
    def test_sparse_index_path_supports_hyphenated_crate_names(self):
        self.assertEqual(export.index_relative_path("syn"), Path("3/s/syn"))
        self.assertEqual(export.index_relative_path("proc-macro2"), Path("pr/oc/proc-macro2"))
        self.assertEqual(export.index_relative_path("cfg-if"), Path("cf/g-/cfg-if"))

    def test_sparse_index_path_rejects_path_injection(self):
        for value in ("../escape", "a/b", "", "name space", "C:drive"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                export.index_relative_path(value)

    def test_workspace_package_names_include_declared_members_only(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "member-a").mkdir()
            (root / "fixture").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "root-package"\nversion = "0.1.0"\n'
                '[workspace]\nmembers = ["member-*"]\n',
                encoding="utf-8",
            )
            (root / "member-a" / "Cargo.toml").write_text(
                '[package]\nname = "member-a"\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            (root / "fixture" / "Cargo.toml").write_text(
                '[package]\nname = "not-a-member"\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            self.assertEqual(
                export.local_workspace_package_names(root),
                {"root-package", "member-a"},
            )

    def test_deterministic_tar_normalizes_file_times_and_order(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "source"
            source.mkdir()
            (source / "b.txt").write_text("second", encoding="utf-8")
            (source / "a.txt").write_text("first", encoding="utf-8")
            first = root / "first.tar.gz"
            second = root / "second.tar.gz"
            export.create_deterministic_tar(source, first, "payload")
            os.utime(source / "a.txt", (1_700_000_000, 1_700_000_000))
            os.utime(source / "b.txt", (1_600_000_000, 1_600_000_000))
            export.create_deterministic_tar(source, second, "payload")
            self.assertEqual(export.sha256_file(first), export.sha256_file(second))

    def test_file_manifest_rejects_tampering(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "Cargo.lock").write_text("lock", encoding="utf-8")
            expected = export.file_manifest(root)
            export.verify_file_manifest(root, expected)
            (root / "Cargo.lock").write_text("changed", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "manifest mismatch"):
                export.verify_file_manifest(root, expected)

    def test_deterministic_tar_and_extractor_preserve_contained_symlink(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "source"
            (source / "dir").mkdir(parents=True)
            (source / "target.txt").write_text("payload", encoding="utf-8")
            try:
                os.symlink("../target.txt", source / "dir" / "link.txt")
            except (OSError, NotImplementedError):
                self.skipTest("symlink creation unavailable")
            archive = root / "payload.tar.gz"
            export.create_deterministic_tar(source, archive, "payload")
            extracted = root / "extracted"
            export.extract_safe_tar(archive, extracted)
            self.assertEqual(
                (extracted / "payload" / "dir" / "link.txt").read_text(encoding="utf-8"),
                "payload",
            )

    def test_deterministic_tar_refuses_escaping_symlink(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "source"
            root.mkdir()
            try:
                os.symlink("../../outside", root / "escape")
            except (OSError, NotImplementedError):
                self.skipTest("symlink creation unavailable")
            with self.assertRaisesRegex(ValueError, "escapes bundle root"):
                export.file_manifest(root)

    def test_extractor_rejects_tar_path_traversal(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            archive_path = root / "malicious.tar.gz"
            payload = b"nope"
            with tarfile.open(archive_path, "w:gz") as archive:
                info = tarfile.TarInfo("../escape.txt")
                info.size = len(payload)
                archive.addfile(info, io.BytesIO(payload))
            with self.assertRaisesRegex(ValueError, "path traversal"):
                export.extract_safe_tar(archive_path, root / "out")
            self.assertFalse((root / "escape.txt").exists())

    def test_docker_save_config_and_uncompressed_layer_digests_are_bound(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            labels = {
                "org.opencontainers.image.revision": "a" * 40,
                "org.composer.verifier.profile": export.PROFILE,
            }
            layer = b"test uncompressed layer bytes"
            layer_digest = "sha256:" + hashlib.sha256(layer).hexdigest()
            config = json.dumps({
                "config": {"Labels": labels},
                "rootfs": {"type": "layers", "diff_ids": [layer_digest]},
            }, sort_keys=True).encode()
            image_id = "sha256:" + hashlib.sha256(config).hexdigest()
            archive_path = root / "image.tar"
            with tarfile.open(archive_path, "w") as archive:
                manifest = [{
                    "Config": "config.json",
                    "RepoTags": [export.IMAGE_TAG],
                    "Layers": ["layer.tar"],
                }]
                for name, raw in (
                    ("manifest.json", json.dumps(manifest).encode()),
                    ("config.json", config),
                    ("layer.tar", layer),
                ):
                    info = tarfile.TarInfo(name)
                    info.size = len(raw)
                    archive.addfile(info, io.BytesIO(raw))
            observed = export.validate_docker_save(
                archive_path, image_id, export.IMAGE_TAG, labels
            )
            self.assertEqual(observed["image_id"], image_id)
            self.assertEqual(observed["layer_diff_ids"], [layer_digest])
            # Docker 29's containerd image store exposes an OCI manifest
            # descriptor digest, distinct from the config blob digest.
            descriptor_digest = "sha256:" + hashlib.sha256(b"OCI manifest").hexdigest()
            observed_oci = export.validate_docker_save(
                archive_path, descriptor_digest, export.IMAGE_TAG, labels,
                expected_config_digest=image_id,
                expected_layer_diff_ids=[layer_digest],
            )
            self.assertEqual(observed_oci["image_id"], descriptor_digest)
            self.assertEqual(observed_oci["config_sha256"], image_id.removeprefix("sha256:"))
            with self.assertRaisesRegex(ValueError, "config digest mismatch"):
                export.validate_docker_save(
                    archive_path, "sha256:" + "0" * 64, export.IMAGE_TAG, labels
                )

    def test_docker_oci_compressed_layer_blob_binds_blob_and_uncompressed_diff_id(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            labels = {
                "org.opencontainers.image.revision": "a" * 40,
                "org.composer.verifier.profile": export.PROFILE,
            }
            raw_layer = b"OCI compressed layer fixture"
            compressed_layer = gzip.compress(raw_layer, mtime=0)
            blob_sha = hashlib.sha256(compressed_layer).hexdigest()
            diff_id = "sha256:" + hashlib.sha256(raw_layer).hexdigest()
            config = json.dumps({
                "config": {"Labels": labels},
                "rootfs": {"type": "layers", "diff_ids": [diff_id]},
            }, sort_keys=True).encode()
            config_sha = hashlib.sha256(config).hexdigest()
            descriptor_digest = "sha256:" + hashlib.sha256(b"OCI descriptor").hexdigest()
            archive_path = root / "oci-image.tar"
            with tarfile.open(archive_path, "w") as archive:
                manifest = [{
                    "Config": f"blobs/sha256/{config_sha}",
                    "RepoTags": [export.IMAGE_TAG],
                    "Layers": [f"blobs/sha256/{blob_sha}"],
                }]
                for name, raw in (
                    ("manifest.json", json.dumps(manifest).encode()),
                    (f"blobs/sha256/{config_sha}", config),
                    (f"blobs/sha256/{blob_sha}", compressed_layer),
                ):
                    info = tarfile.TarInfo(name)
                    info.size = len(raw)
                    archive.addfile(info, io.BytesIO(raw))
            observed = export.validate_docker_save(
                archive_path, descriptor_digest, export.IMAGE_TAG, labels,
                expected_config_digest="sha256:" + config_sha,
                expected_layer_diff_ids=[diff_id],
            )
            self.assertEqual(observed["config_sha256"], config_sha)
            self.assertEqual(observed["layer_diff_ids"], [diff_id])
            self.assertEqual(observed["image_id"], descriptor_digest)

    def test_cargo_lock_registry_checksums_and_git_revision_are_enforced(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            cargo = root / "cargo"
            registry = cargo / "registry"
            cache = registry / "cache" / "index.test"
            index = registry / "index" / "index.test" / ".cache" / "pr" / "oc"
            cache.mkdir(parents=True)
            index.mkdir(parents=True)
            archive_bytes = b"test crate archive"
            checksum = hashlib.sha256(archive_bytes).hexdigest()
            (cache / "proc-macro2-1.0.0.crate").write_bytes(archive_bytes)
            index_record = json.dumps({
                "name": "proc-macro2", "vers": "1.0.0", "cksum": checksum,
            }).encode("utf-8")
            (index / "proc-macro2").write_bytes(
                b"\x03\x02\x00\x00\x00etag: \"fixture\"\x00"
                + b"1.0.0\x00" + index_record + b"\x00"
            )

            db_root = cargo / "git" / "db"
            checkout_root = cargo / "git" / "checkouts"
            db_root.mkdir(parents=True)
            checkout_root.mkdir(parents=True)
            source = root / "source"
            source.mkdir()
            git(["init", str(source)])
            (source / "Cargo.toml").write_text(
                '[package]\nname = "the_algorithms_rust"\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            git(["add", "Cargo.toml"], cwd=source)
            git([
                "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                "commit", "-m", "fixture",
            ], cwd=source)
            commit = git(["rev-parse", "HEAD"], cwd=source)
            bare = db_root / "upstream"
            git(["clone", "--bare", str(source), str(bare)])
            git(["-C", str(bare), "remote", "set-url", "origin", export.UPSTREAM_URL])
            checkout = checkout_root / "upstream" / commit[:7]
            checkout.mkdir(parents=True)
            (checkout / "Cargo.toml").write_text(
                '[package]\nname = "the_algorithms_rust"\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            lock = root / "Cargo.lock"
            lock.write_text(
                'version = 4\n\n'
                '[[package]]\nname = "syn"\nversion = "2.0.0"\n\n'
                '[[package]]\nname = "proc-macro2"\nversion = "1.0.0"\n'
                f'source = "{export.CRATES_IO_SOURCE}"\n'
                f'checksum = "{checksum}"\n\n'
                '[[package]]\nname = "the_algorithms_rust"\nversion = "0.1.0"\n'
                f'source = "git+{export.UPSTREAM_URL}?rev={commit}#{commit}"\n',
                encoding="utf-8",
            )
            inventory = export.validate_cargo_inputs(
                cargo, lock, {"syn"}, expected_git_commit=commit
            )
            self.assertEqual(inventory["registry_package_count"], 1)
            self.assertEqual(inventory["git_dependency"]["commit"], commit)
            (cache / "proc-macro2-1.0.0.crate").write_bytes(b"tampered")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                export.validate_cargo_inputs(
                    cargo, lock, {"syn"}, expected_git_commit=commit
                )

    def test_sparse_index_entry_binds_exact_locked_version_and_checksum(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "syn"
            checksum = "a" * 64
            record = json.dumps({
                "name": "syn", "vers": "2.0.0", "cksum": checksum,
            }).encode("utf-8")
            path.write_bytes(
                b"\x03\x02\x00\x00\x00etag: \"fixture\"\x00"
                + b"2.0.0\x00" + record + b"\x00"
            )
            result = export.validate_sparse_index_entry(path, "syn", "2.0.0", checksum)
            self.assertEqual(result["checksum"], checksum)
            self.assertEqual(result["version"], "2.0.0")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                export.validate_sparse_index_entry(path, "syn", "2.0.0", "b" * 64)
            with self.assertRaisesRegex(ValueError, "version missing or ambiguous"):
                export.validate_sparse_index_entry(path, "syn", "2.0.1", checksum)

    def test_sparse_index_entry_rejects_malformed_cache_and_record_identity(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "syn"
            path.write_bytes(b"not-a-cargo-cache")
            with self.assertRaisesRegex(ValueError, "cache framing"):
                export.validate_sparse_index_entry(path, "syn", "2.0.0", "a" * 64)
            record = json.dumps({
                "name": "not-syn", "vers": "2.0.0", "cksum": "a" * 64,
            }).encode("utf-8")
            path.write_bytes(
                b"\x03\x02\x00\x00\x00etag: \"fixture\"\x00"
                + b"2.0.0\x00" + record + b"\x00"
            )
            with self.assertRaisesRegex(ValueError, "record identity mismatch"):
                export.validate_sparse_index_entry(path, "syn", "2.0.0", "a" * 64)

    def test_unapproved_git_dependency_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            cargo = root / "cargo"
            (cargo / "registry" / "cache" / "test").mkdir(parents=True)
            (cargo / "registry" / "index" / "test").mkdir(parents=True)
            lock = root / "Cargo.lock"
            lock.write_text(
                'version = 4\n\n'
                '[[package]]\nname = "other"\nversion = "0.1.0"\n'
                'source = "git+https://example.invalid/other?rev='
                + "a" * 40 + "#" + "a" * 40 + '"\n',
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "unapproved Git dependency"):
                export.validate_cargo_inputs(cargo, lock)

    def test_committed_syn_lockfile_seed_is_pinned_and_reviewable(self):
        seed = ROOT / "tests" / "fixtures" / "syn-verifier.Cargo.lock"
        raw = seed.read_bytes()
        self.assertEqual(
            hashlib.sha256(raw).hexdigest(),
            "cd428ce42a0c0c0941df05229c59fd56f31addf038f995dd32c78d502329aa33",
        )
        lock = tomllib.loads(raw.decode("utf-8"))
        git_packages = [
            package for package in lock["package"]
            if package.get("name") == export.UPSTREAM_PACKAGE
            and package.get("source", "").startswith("git+")
        ]
        self.assertEqual(len(git_packages), 1)
        self.assertTrue(git_packages[0]["source"].endswith("#" + export.UPSTREAM_COMMIT))
        workflow = (ROOT / ".github" / "workflows" /
                    "heldout30-syn-verifier-export.yml").read_text(encoding="utf-8")
        self.assertIn("toolchain: 1.100.1", workflow)
        self.assertIn("--lockfile-seed tests/fixtures/syn-verifier.Cargo.lock", workflow)

    def test_local_export_mode_is_explicitly_unattested(self):
        creator = (ROOT / "scripts" / "create_syn_verifier_export.py").read_text(
            encoding="utf-8"
        )
        verifier = (ROOT / "scripts" / "verify_syn_verifier_export.py").read_text(
            encoding="utf-8"
        )
        self.assertIn('"--local-unattested"', creator)
        self.assertIn('"local/unattested"', creator)
        self.assertIn('"build_mode": "local-unattested"', creator)
        self.assertIn('build_mode == "local-unattested"', verifier)
        self.assertIn("local-unattested exports cannot claim GitHub attestation", verifier)
        self.assertIn("Sigstore attestation is only valid for GitHub Actions exports", verifier)

    def test_manual_export_workflow_is_main_only_and_attested(self):
        workflow = (ROOT / ".github" / "workflows" /
                    "heldout30-syn-verifier-export.yml").read_text(encoding="utf-8")
        self.assertIn("workflow_dispatch:", workflow)
        self.assertNotIn("pull_request:", workflow)
        self.assertIn("github.repository == 'HIMANEESH-REDDY/composer'", workflow)
        self.assertIn("github.ref == 'refs/heads/main'", workflow)
        self.assertIn("persist-credentials: false", workflow)
        self.assertIn("actions/attest@", workflow)
        self.assertIn("gh attestation verify", workflow)
        self.assertIn("actions/upload-artifact@", workflow)

    def test_rustc_dev_image_verifies_actual_upstream_git_tree(self):
        dockerfile = (ROOT / "scripts" / "Dockerfile.rustc-dev-verifier").read_text(
            encoding="utf-8"
        )
        self.assertIn("fetch --quiet --depth=1 origin", dockerfile)
        self.assertIn("rev-parse 'HEAD^{tree}'", dockerfile)
        self.assertIn("status --porcelain --untracked-files=all", dockerfile)
        self.assertIn("rust_source_tree_oid", dockerfile)
        self.assertNotIn("codeload.github.com", dockerfile)
        creator = (ROOT / "scripts" / "create_syn_verifier_export.py").read_text()
        self.assertIn("Dockerfile.rustc-dev-verifier", creator)
        self.assertIn("{{json .Descriptor}}", creator)
        self.assertIn("config.digest", creator)
        self.assertIn("expected_layer_diff_ids=inspected_layers", creator)

    def test_extended_prefetch_keeps_gungraun_build_contract(self):
        script = (ROOT / "scripts" / "prefetch-extended-rust-verifier.sh").read_text(
            encoding="utf-8"
        )
        self.assertIn("nightly-gungraun-0.20.1", script)
        self.assertIn("docker build --pull=false --platform=linux/amd64 --file", script)
        self.assertIn("profile=gungraun", script)
        self.assertIn("profile=rustc-dev", script)


if __name__ == "__main__":
    unittest.main()
