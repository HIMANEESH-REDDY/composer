#!/usr/bin/env python3
"""Integrity primitives for Composer's pinned Syn offline verifier export.

This module validates downloaded source and dependency bytes. It never builds
or executes target code, build scripts, procedural macros, or benchmarks.
"""
from __future__ import annotations

import gzip
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import tarfile
import tomllib
from typing import Iterable

CRATES_IO_SOURCE = "registry+https://github.com/rust-lang/crates.io-index"
UPSTREAM_PACKAGE = "the_algorithms_rust"
UPSTREAM_COMMIT = "976f1cdcdab3fab85301c38b28c28e6c5c503e9a"
UPSTREAM_URL = "https://github.com/TheAlgorithms/Rust.git"
TARGET_REPOSITORY = "dtolnay/syn"
TARGET_URL = "https://github.com/dtolnay/syn.git"
TARGET_COMMIT = "0e5da63adb976a8b6abe9aa23c20b2eac43af239"
IMAGE_TAG = "composer-verifier-rustc-dev:nightly-2026-11-25"
BASE_IMAGE = "docker.io/rustlang/rust@sha256:eb59a92b7f3abf22b62141998ad2f2b477425ccd2f796a1dd87e79bc78beccab"
RUST_SOURCE_COMMIT = "b6839f4d0e2bd63b960bbff8619c6fdea27d81e5"
EXPECTED_RUSTC = "rustc 1.102.0-nightly (739adecd4 2026-11-24)"
EXPECTED_CARGO_VERSION = "1.100.1"
PROFILE = "nightly-rustc-dev-2026-11-25"
REPOSITORY = "HIMANEESH-REDDY/composer"
WORKFLOW = ".github/workflows/heldout30-syn-verifier-export.yml"
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
GIT_SHA_RE = re.compile(r"^[0-9a-f]{40}$")


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def index_relative_path(package_name: str) -> Path:
    name = package_name.lower()
    require(
        bool(re.fullmatch(r"[a-z0-9][a-z0-9_-]*", name)),
        "invalid Cargo package name",
    )
    if len(name) == 1:
        return Path("1") / name
    if len(name) == 2:
        return Path("2") / name
    if len(name) == 3:
        return Path("3") / name[0] / name
    return Path(name[:2]) / name[2:4] / name


def validate_sparse_index_entry(
    path: Path, expected_name: str, expected_version: str, expected_checksum: str
) -> dict:
    """Validate Cargo's binary sparse-index cache and the exact locked crate record."""
    require(path.is_file() and not path.is_symlink(), "Cargo sparse index entry is missing")
    raw = path.read_bytes()
    parts = raw.split(b"\0")
    require(
        len(parts) >= 7 and parts[0] == b"\x03\x02"
        and parts[1] == b"" and parts[2] == b""
        and parts[3].startswith(b"etag: ") and parts[-1] == b""
        and (len(parts) - 5) % 2 == 0,
        f"invalid Cargo sparse index cache framing: {path.name}",
    )
    matches = []
    for offset in range(4, len(parts) - 1, 2):
        version_bytes, record_bytes = parts[offset], parts[offset + 1]
        require(version_bytes, f"empty Cargo sparse index version: {path.name}")
        try:
            version = version_bytes.decode("utf-8")
            record = json.loads(record_bytes.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError) as error:
            raise ValueError(f"invalid Cargo sparse index record: {path.name}") from error
        require(
            isinstance(record, dict) and record.get("name") == expected_name
            and record.get("vers") == version,
            f"Cargo sparse index record identity mismatch: {path.name}",
        )
        if version == expected_version:
            matches.append(record)
    require(
        len(matches) == 1,
        f"Cargo sparse index version missing or ambiguous: {expected_name} {expected_version}",
    )
    checksum = matches[0].get("cksum")
    require(
        isinstance(checksum, str) and SHA256_RE.fullmatch(checksum) is not None
        and checksum == expected_checksum,
        f"Cargo sparse index checksum mismatch: {expected_name} {expected_version}",
    )
    return {
        "name": expected_name, "version": expected_version, "checksum": checksum,
        "etag": parts[3][6:].decode("utf-8", errors="replace"),
        "entry_sha256": sha256_bytes(raw),
    }


def local_workspace_package_names(target_root: Path) -> set[str]:
    """Find package names declared by the pinned target's root/workspace members."""
    root_manifest = target_root / "Cargo.toml"
    require(root_manifest.is_file(), "pinned target Cargo.toml missing")
    root_data = tomllib.loads(root_manifest.read_text(encoding="utf-8"))
    names: set[str] = set()
    root_package = root_data.get("package", {}).get("name")
    if root_package:
        names.add(root_package)
    workspace = root_data.get("workspace", {})
    for pattern in workspace.get("members", []):
        matches = sorted(target_root.glob(pattern))
        for member in matches:
            manifest = member / "Cargo.toml"
            if manifest.is_file() and not manifest.is_symlink():
                data = tomllib.loads(manifest.read_text(encoding="utf-8"))
                name = data.get("package", {}).get("name")
                if name:
                    names.add(name)
    return names


def _git(root: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", "-C", str(root), *args],
        text=True,
        encoding="utf-8",
        errors="replace",
        capture_output=True,
        timeout=45,
    )
    require(
        result.returncode == 0,
        f"Git validation failed for {root.name}: {result.stderr[-800:]}",
    )
    return result.stdout.strip()


def _normalize_git_url(url: str) -> str:
    return url.removesuffix(".git").rstrip("/")


def verify_git_checkout(path: Path, expected_commit: str, expected_url: str) -> None:
    require(path.is_dir() and not path.is_symlink(), f"missing regular Git checkout: {path}")
    observed = _git(path, "rev-parse", "HEAD")
    require(observed == expected_commit, f"Git checkout commit mismatch: {observed}")
    status = _git(path, "status", "--porcelain", "--untracked-files=all")
    require(not status, f"Git checkout is dirty: {path}")
    remote = _git(path, "remote", "get-url", "origin")
    require(
        _normalize_git_url(remote) == _normalize_git_url(expected_url),
        f"Git checkout origin mismatch: {remote}",
    )


def validate_cargo_inputs(
    cargo_root: Path,
    lock_path: Path,
    local_package_names: Iterable[str] = (),
    expected_git_commit: str = UPSTREAM_COMMIT,
) -> dict:
    """Verify every locked registry archive and the one approved Git dependency."""
    require(cargo_root.is_dir() and not cargo_root.is_symlink(), "Cargo cache root missing")
    require(lock_path.is_file() and not lock_path.is_symlink(), "Cargo.lock missing")
    require(GIT_SHA_RE.fullmatch(expected_git_commit) is not None, "invalid expected Git commit")
    local_names = set(local_package_names)
    lock_bytes = lock_path.read_bytes()
    lock = tomllib.loads(lock_bytes.decode("utf-8"))
    registry = cargo_root / "registry"
    cache_roots = sorted(
        path for path in (registry / "cache").glob("*")
        if path.is_dir() and not path.is_symlink()
    )
    index_roots = sorted(
        path for path in (registry / "index").glob("*")
        if path.is_dir() and not path.is_symlink()
    )
    require(cache_roots and index_roots, "Cargo registry cache or index is missing")
    packages = []
    missing = []
    git_packages = []

    for package in sorted(
        lock.get("package", []),
        key=lambda item: (item["name"], item["version"]),
    ):
        name = package["name"]
        source = package.get("source")
        if source is None:
            require(name in local_names, f"unapproved local/path package in Cargo.lock: {name}")
            continue

        if source.startswith("registry+"):
            require(source == CRATES_IO_SOURCE, f"unapproved registry source: {source}")
            checksum = package.get("checksum", "")
            require(
                SHA256_RE.fullmatch(checksum) is not None,
                f"missing registry checksum: {name}",
            )
            filename = f"{name}-{package['version']}.crate"
            candidates = [
                root / filename for root in cache_roots
                if (root / filename).is_file() and not (root / filename).is_symlink()
            ]
            if len(candidates) != 1:
                missing.append(filename)
                continue
            archive = candidates[0]
            observed = sha256_file(archive)
            require(observed == checksum, f"Cargo archive checksum mismatch: {filename}")
            relative_index = index_relative_path(name)
            matching_indexes = [
                root / ".cache" / relative_index
                for root in index_roots
                if (root / ".cache" / relative_index).is_file()
                and not (root / ".cache" / relative_index).is_symlink()
            ]
            require(
                len(matching_indexes) == 1,
                f"Cargo sparse index entry missing/ambiguous: {name}",
            )
            index_record = validate_sparse_index_entry(
                matching_indexes[0], name, package["version"], checksum
            )
            packages.append({
                "name": name,
                "version": package["version"],
                "source": source,
                "checksum": checksum,
                "archive": archive.relative_to(cargo_root).as_posix(),
                "archive_bytes": archive.stat().st_size,
                "archive_sha256": observed,
                "index_entry": matching_indexes[0].relative_to(cargo_root).as_posix(),
                "index_entry_sha256": index_record["entry_sha256"],
                "index_etag": index_record["etag"],
            })
            continue

        if source.startswith("git+"):
            require(name == UPSTREAM_PACKAGE, f"unapproved Git dependency: {name} ({source})")
            git_source = source[4:]
            url_part, separator, fragment = git_source.partition("#")
            base_url, query_separator, query = url_part.partition("?")
            require(separator and query_separator, "Git dependency lock source lacks query/commit")
            require(
                _normalize_git_url(base_url) == _normalize_git_url(UPSTREAM_URL),
                f"unexpected Git dependency repository: {base_url}",
            )
            require(query == "rev=" + expected_git_commit, "Git dependency revision query mismatch")
            require(fragment == expected_git_commit, "Git dependency lock commit mismatch")
            git_packages.append(package)
            continue

        raise ValueError(f"unrecognized Cargo source for {name}: {source}")

    require(not missing, "missing locked Cargo archives: " + ", ".join(missing[:20]))
    require(len(git_packages) == 1, "expected exactly one pinned upstream Git package")

    db_root = cargo_root / "git" / "db"
    checkout_root = cargo_root / "git" / "checkouts"
    require(db_root.is_dir() and checkout_root.is_dir(), "Cargo Git cache is incomplete")
    matching_db = []
    for database in sorted(db_root.iterdir()):
        if not database.is_dir() or database.is_symlink():
            continue
        result = subprocess.run(
            ["git", "-C", str(database), "cat-file", "-e", f"{expected_git_commit}^{{commit}}"],
            capture_output=True,
            timeout=45,
        )
        if result.returncode == 0:
            # Cargo's bare Git database intentionally has no Git remote. Its
            # cache key is shared with the matching checkout directory; bind
            # that key to the exact URL in Cargo.lock and the full commit SHA.
            matching_db.append(database)
    require(
        len(matching_db) == 1,
        "pinned upstream commit is absent from one unambiguous Cargo Git database",
    )

    matching_checkout = []
    expected_version = git_packages[0]["version"]
    for manifest in checkout_root.rglob("Cargo.toml"):
        if manifest.is_symlink() or any(part.startswith(".") for part in manifest.parts):
            continue
        try:
            data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        except (OSError, tomllib.TOMLDecodeError):
            continue
        package_data = data.get("package", {})
        if (
            package_data.get("name") == UPSTREAM_PACKAGE
            and package_data.get("version") == expected_version
        ):
            matching_checkout.append(manifest.parent)
    require(
        len(matching_checkout) == 1,
        "pinned upstream Cargo Git checkout is missing or ambiguous",
    )
    checkout = matching_checkout[0]
    require(
        checkout.parent.name == matching_db[0].name,
        "Cargo Git database and checkout cache keys do not match",
    )
    require(
        expected_git_commit.startswith(checkout.name),
        "Cargo Git checkout directory does not identify the pinned commit",
    )

    return {
        "lockfile_sha256": sha256_bytes(lock_bytes),
        "lockfile_bytes": len(lock_bytes),
        "lockfile_version": lock.get("version"),
        "local_packages": sorted(local_names),
        "registry_package_count": len(packages),
        "registry_archive_bytes": sum(item["archive_bytes"] for item in packages),
        "registry_packages": packages,
        "git_dependency": {
            "package": UPSTREAM_PACKAGE,
            "repository": UPSTREAM_URL,
            "commit": expected_git_commit,
            "version": expected_version,
            "database": matching_db[0].relative_to(cargo_root).as_posix(),
            "checkout": matching_checkout[0].relative_to(cargo_root).as_posix(),
        },
    }


def _safe_symlink(root: Path, path: Path) -> str:
    target = os.readlink(path)
    target_path = PurePosixPath(target)
    require(
        not target_path.is_absolute()
        and "\\" not in target
        and "\x00" not in target
        and (not target_path.parts or ":" not in target_path.parts[0]),
        f"absolute or platform-specific symlink is forbidden: {path}",
    )
    resolved = (path.parent / target).resolve(strict=False)
    require(
        resolved == root.resolve() or root.resolve() in resolved.parents,
        f"symlink escapes bundle root: {path}",
    )
    return target


def file_manifest(root: Path, exclude: Iterable[str] = ()) -> list[dict]:
    excluded = set(exclude)
    rows = []
    for path in sorted(root.rglob("*"), key=lambda item: item.relative_to(root).as_posix()):
        relative = path.relative_to(root).as_posix()
        if relative in excluded:
            continue
        require(
            not Path(relative).is_absolute()
            and "\\" not in relative
            and ".." not in PurePosixPath(relative).parts,
            "unsafe path in bundle",
        )
        if path.is_symlink():
            rows.append({"path": relative, "type": "symlink", "target": _safe_symlink(root, path)})
        elif path.is_file():
            rows.append({
                "path": relative,
                "type": "file",
                "bytes": path.stat().st_size,
                "sha256": sha256_file(path),
            })
        elif path.is_dir():
            continue
        else:
            raise ValueError(f"unsupported filesystem entry: {relative}")
    return rows


def verify_file_manifest(
    root: Path,
    expected: list[dict],
    exclude: Iterable[str] = (),
) -> None:
    observed = file_manifest(root, exclude=exclude)
    require(observed == expected, "dependency file manifest mismatch")


def create_deterministic_tar(root: Path, destination: Path, prefix: str) -> None:
    """Create a gzip/tar with normalized timestamps, ownership and ordering."""
    require(root.is_dir() and not root.is_symlink(), "archive root must be a regular directory")
    require(prefix and "/" not in prefix and "\\" not in prefix and prefix not in (".", ".."),
            "invalid archive prefix")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with destination.open("xb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0, compresslevel=6) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.PAX_FORMAT) as archive:
                entries = [root, *sorted(root.rglob("*"), key=lambda item: item.relative_to(root).as_posix())]
                for path in entries:
                    relative = "" if path == root else path.relative_to(root).as_posix()
                    require("\\" not in relative, "platform-specific path in archive")
                    name = prefix if not relative else f"{prefix}/{relative}"
                    info = tarfile.TarInfo(
                        name + ("/" if path.is_dir() and not path.is_symlink() else "")
                    )
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    info.mtime = 0
                    if path.is_symlink():
                        info.type = tarfile.SYMTYPE
                        info.linkname = _safe_symlink(root, path)
                        info.mode = 0o777
                        archive.addfile(info)
                    elif path.is_dir():
                        info.type = tarfile.DIRTYPE
                        info.mode = 0o755
                        archive.addfile(info)
                    elif path.is_file():
                        info.type = tarfile.REGTYPE
                        info.size = path.stat().st_size
                        info.mode = 0o755 if path.stat().st_mode & 0o111 else 0o644
                        with path.open("rb") as stream:
                            archive.addfile(info, stream)
                    else:
                        raise ValueError(f"unsupported archive entry: {path}")


def _validate_archive_path(name: str) -> PurePosixPath:
    require(
        bool(name) and "\x00" not in name and "\\" not in name,
        "invalid archive member path",
    )
    path = PurePosixPath(name)
    require(
        not path.is_absolute()
        and ".." not in path.parts
        and (not path.parts or ":" not in path.parts[0]),
        f"archive path traversal rejected: {name}",
    )
    return path


def extract_safe_tar(
    source: Path,
    destination: Path,
    max_members: int = 1_000_000,
    max_total_bytes: int = 16 * 1024**3,
) -> None:
    """Extract only contained regular files, directories and relative symlinks."""
    destination.mkdir(parents=True, exist_ok=False)
    seen = set()
    total_bytes = 0
    with tarfile.open(source, "r:gz") as archive:
        for index, member in enumerate(archive):
            require(index < max_members, "archive contains too many members")
            relative = _validate_archive_path(member.name)
            parts = tuple(part for part in relative.parts if part not in ("", "."))
            if not parts:
                continue
            key = "/".join(parts)
            require(key not in seen, f"duplicate archive path: {key}")
            seen.add(key)
            target = destination.joinpath(*parts)
            current = destination
            for part in parts[:-1]:
                current = current / part
                require(not current.is_symlink(), "archive writes through a symlink")
            if member.isdir():
                target.mkdir(parents=True, exist_ok=False)
            elif member.isfile():
                require(member.size >= 0, "negative archive file size")
                total_bytes += member.size
                require(total_bytes <= max_total_bytes, "archive exceeds extraction size limit")
                target.parent.mkdir(parents=True, exist_ok=True)
                require(not target.exists() and not target.is_symlink(), "archive file collision")
                source_stream = archive.extractfile(member)
                require(source_stream is not None, "archive regular file has no content")
                with source_stream, target.open("xb") as output:
                    shutil.copyfileobj(source_stream, output)
                target.chmod(member.mode & 0o755)
            elif member.issym():
                link = PurePosixPath(member.linkname)
                require(
                    not link.is_absolute()
                    and "\\" not in member.linkname
                    and "\x00" not in member.linkname
                    and (not link.parts or ":" not in link.parts[0]),
                    "absolute or platform-specific archive symlink rejected",
                )
                resolved_parts = list(parts[:-1])
                for part in link.parts:
                    if part in ("", "."):
                        continue
                    if part == "..":
                        require(resolved_parts, "archive symlink escapes root")
                        resolved_parts.pop()
                    else:
                        resolved_parts.append(part)
                target.parent.mkdir(parents=True, exist_ok=True)
                require(not target.exists() and not target.is_symlink(), "archive symlink collision")
                os.symlink(member.linkname, target)
            else:
                raise ValueError(f"unsupported archive member type: {member.name}")


def validate_docker_save(
    image_archive: Path,
    expected_image_id: str,
    expected_tag: str,
    expected_labels: dict[str, str],
    expected_config_digest: str | None = None,
    expected_layer_diff_ids: list[str] | None = None,
) -> dict:
    require(
        expected_image_id.startswith("sha256:") and len(expected_image_id) == 71,
        "invalid expected Docker image ID",
    )
    if expected_config_digest is None:
        # Compatibility for classic Docker image IDs, which are config digests.
        expected_config_digest = expected_image_id
    require(
        re.fullmatch(r"sha256:[0-9a-f]{64}", expected_config_digest) is not None,
        "invalid expected Docker config digest",
    )
    with tarfile.open(image_archive, "r:") as archive:
        members = archive.getmembers()
        names = [member.name for member in members]
        require(len(names) == len(set(names)), "duplicate Docker archive member path")
        member_by_name = {}
        for member in members:
            safe_name = _validate_archive_path(member.name)
            require(member.isfile() or member.isdir(), "unsupported Docker archive member type")
            member_by_name[str(safe_name)] = member
        require("manifest.json" in member_by_name, "Docker save manifest missing")
        manifest_stream = archive.extractfile(member_by_name["manifest.json"])
        require(manifest_stream is not None, "Docker save manifest is unreadable")
        manifest = json.load(manifest_stream)
        matches = [row for row in manifest if expected_tag in (row.get("RepoTags") or [])]
        require(len(matches) == 1, "Docker save archive does not contain exactly one expected tag")
        config_name = str(_validate_archive_path(matches[0]["Config"]))
        require(config_name in member_by_name, "Docker image config is missing")
        config_member = member_by_name[config_name]
        require(config_member.isfile(), "Docker image config is not a regular file")
        config_stream = archive.extractfile(config_member)
        require(config_stream is not None, "Docker image config is unreadable")
        config_bytes = config_stream.read()
        config_sha = sha256_bytes(config_bytes)
        require(
            "sha256:" + config_sha == expected_config_digest,
            "Docker image config digest mismatch",
        )
        config = json.loads(config_bytes)
        labels = config.get("config", {}).get("Labels") or {}
        for key, value in expected_labels.items():
            require(labels.get(key) == value, f"Docker image label mismatch: {key}")

        layer_names = [str(_validate_archive_path(name)) for name in matches[0].get("Layers", [])]
        diff_ids = config.get("rootfs", {}).get("diff_ids", [])
        require(layer_names and len(layer_names) == len(diff_ids),
                "Docker layer list does not match image rootfs diff IDs")
        if expected_layer_diff_ids is not None:
            require(
                diff_ids == expected_layer_diff_ids,
                "Docker saved image layers differ from the inspected image descriptor",
            )
        layer_hashes = []
        for name, diff_id in zip(layer_names, diff_ids):
            require(name in member_by_name, f"Docker image layer missing: {name}")
            layer_member = member_by_name[name]
            require(layer_member.isfile(), f"Docker image layer is not a regular file: {name}")
            layer_stream = archive.extractfile(layer_member)
            require(layer_stream is not None, f"Docker image layer unreadable: {name}")
            blob_path = PurePosixPath(name)
            is_content_addressed_blob = (
                len(blob_path.parts) == 3
                and blob_path.parts[0] == "blobs"
                and blob_path.parts[1] == "sha256"
                and SHA256_RE.fullmatch(blob_path.parts[2]) is not None
            )
            if is_content_addressed_blob:
                compressed_digest = hashlib.sha256()
                for chunk in iter(lambda: layer_stream.read(1024 * 1024), b""):
                    compressed_digest.update(chunk)
                require(
                    compressed_digest.hexdigest() == blob_path.parts[2],
                    f"Docker compressed layer blob digest mismatch: {name}",
                )
                layer_stream = archive.extractfile(layer_member)
                require(layer_stream is not None, f"Docker image layer unreadable: {name}")
                magic = layer_stream.read(2)
                layer_stream.seek(0)
                if magic == bytes((31, 139)):
                    uncompressed_stream = gzip.GzipFile(fileobj=layer_stream, mode="rb")
                else:
                    uncompressed_stream = layer_stream
            else:
                uncompressed_stream = layer_stream
            digest = hashlib.sha256()
            with uncompressed_stream:
                for chunk in iter(lambda: uncompressed_stream.read(1024 * 1024), b""):
                    digest.update(chunk)
            observed = "sha256:" + digest.hexdigest()
            require(observed == diff_id, f"Docker image layer diff ID mismatch: {name}")
            layer_hashes.append(observed)

    return {
        "image_id": expected_image_id,
        "config_sha256": config_sha,
        "repo_tags": matches[0].get("RepoTags") or [],
        "layer_count": len(layer_names),
        "layer_diff_ids": layer_hashes,
        "labels": labels,
    }


def validate_dependency_archive(archive_path: Path, destination: Path) -> dict:
    extract_safe_tar(archive_path, destination)
    root = destination / "syn-dependencies"
    require(root.is_dir(), "dependency archive root missing")
    manifest_path = root / "manifest.json"
    require(manifest_path.is_file(), "dependency manifest missing")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    verify_file_manifest(root, manifest["files"], exclude=("manifest.json",))
    cargo_version = manifest.get("cargo_version", "").split()
    require(
        len(cargo_version) >= 2 and cargo_version[1] == EXPECTED_CARGO_VERSION,
        "dependency lockfile was not produced by the pinned Cargo version",
    )
    rustc_version = manifest.get("rustc_version", "").split()
    require(
        len(rustc_version) >= 2 and rustc_version[1] == EXPECTED_CARGO_VERSION,
        "dependency lockfile was not prepared by the pinned rustc version",
    )
    require(manifest["target"]["repository"] == TARGET_REPOSITORY, "target repository mismatch")
    require(manifest["target"]["commit"] == TARGET_COMMIT, "target commit mismatch")
    require(manifest["upstream"]["repository"] == UPSTREAM_URL, "upstream repository mismatch")
    require(manifest["upstream"]["commit"] == UPSTREAM_COMMIT, "upstream commit mismatch")
    require(
        sha256_file(root / "prefetch-Cargo.toml") == manifest["prefetch_manifest_sha256"],
        "prefetch Cargo.toml fingerprint mismatch",
    )
    verify_git_checkout(root / "target-checkout", TARGET_COMMIT, TARGET_URL)
    verify_git_checkout(root / "upstream-checkout", UPSTREAM_COMMIT, UPSTREAM_URL)
    local_names = set(manifest["cargo"].get("local_packages", []))
    cargo = validate_cargo_inputs(root / "cargo", root / "Cargo.lock", local_names)
    require(
        cargo["lockfile_sha256"] == manifest["cargo"]["lockfile_sha256"],
        "Cargo.lock fingerprint mismatch",
    )
    require(
        manifest.get("lockfile_seed_sha256") == cargo["lockfile_sha256"],
        "reviewed lockfile seed fingerprint mismatch",
    )
    require(
        cargo["registry_package_count"] == manifest["cargo"]["registry_package_count"],
        "Cargo registry package count mismatch",
    )
    return manifest
