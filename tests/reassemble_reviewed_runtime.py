"""Reassemble the already-authorized parity input tree from verified capsules.

This is an opt-in benchmark staging utility, not an autonomous discovery or
production installer. No third-party code is imported or executed here.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import tempfile

from run_cross_registry_remaining import _regular, cache_digest, read_owner_authorization

CASE = "langgraph-runtime-parity"
MAX_FILE = 16 * 1024 * 1024


def require(ok, message):
    if not ok:
        raise ValueError(message)


def relative(value):
    value = value.replace("\\", "/")
    parts = value.split("/")
    require(all(re.fullmatch(r"[A-Za-z0-9_.-]+", p) and p not in (".", "..")
                and not p.endswith(".") for p in parts), "unsafe relative path")
    require(all(p.split(".")[0].upper() not in {
        "CON", "PRN", "AUX", "NUL", *[f"COM{i}" for i in range(1, 10)],
        *[f"LPT{i}" for i in range(1, 10)]} for p in parts), "reserved path")
    return PurePosixPath(value)


def checked_bytes(root, rel, limit=MAX_FILE):
    require(_regular(root, True), "unsafe artifact directory")
    path = root
    for i, part in enumerate(rel.parts):
        path = path / part
        require(_regular(path, i != len(rel.parts) - 1), "unsafe artifact path")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    require(len(data) <= limit, "oversized artifact")
    return data


def sha(data):
    return hashlib.sha256(data).hexdigest()


def copy_exact(source, target, expected):
    require(cache_digest(source, snapshot=target) == expected, "snapshot digest mismatch")


def assemble(inputs, reviews, authorization, output):
    raw = reviews.read_bytes()
    packet = json.loads(raw)
    auth, _ = read_owner_authorization(authorization, raw)
    require(auth["cache_sha256"] == {CASE: packet["snapshot_sha256"]},
            "owner attestation does not cover exact comparison snapshots")
    require(packet["execution_review_status"] == "reviewed_restricted_development",
            "artifact review not cleared")
    # Windows directory rename is no-clobber. Fail closed elsewhere rather than
    # silently replacing an existing publication.
    require(os.name == "nt", "atomic no-clobber staging currently Windows-only")
    require(not os.path.lexists(output) and _regular(output.parent, True), "fresh output required")
    raw_inventory = checked_bytes(inputs, relative("source-preflight.json"))
    require(sha(raw_inventory) == packet["evidence_sha256"]["source-preflight.json"],
            "source inventory digest mismatch")
    inv = json.loads(raw_inventory)
    require(inv["upstream_revision"] == packet["source_revision"], "source revision mismatch")
    with tempfile.TemporaryDirectory(prefix=".reviewed-runtime-", dir=output.parent) as tmp:
        stage = Path(tmp) / "inputs"
        stage.mkdir()
        snaps = stage / "parity-snapshots"
        snaps.mkdir()
        copy_exact(inputs / "wheelhouse", stage / "wheelhouse", packet["snapshot_sha256"]["wheelhouse"])
        copy_exact(inputs / "parity-snapshots/upstream", snaps / "upstream",
                   packet["snapshot_sha256"]["upstream"])
        target = snaps / "extracted"
        target.mkdir()
        seen = {}
        folded = {}
        total = 0
        require(0 < len(inv["capsules"]) <= 16, "invalid capsule count")
        for capsule in inv["capsules"]:
            name = relative(capsule["name"])
            require(len(name.parts) == 1, "invalid capsule name")
            root = inputs.parent / name
            manifest_bytes = checked_bytes(root, relative("manifest.json"))
            require(sha(manifest_bytes) == capsule["manifest_sha256"], "capsule manifest digest mismatch")
            manifest = json.loads(manifest_bytes)
            require(manifest["schema_version"] == 1 and manifest["source_commit_sha"] == packet["source_revision"],
                    "capsule source mismatch")
            require(len(manifest["files"]) <= 512, "capsule file limit exceeded")
            for row in manifest["files"]:
                rel = relative(row["capsule_path"])
                data = checked_bytes(root, rel)
                digest = sha(data)
                require(len(data) == row["size_bytes"] and digest == row["sha256"],
                        "capsule artifact digest mismatch")
                if row["file_kind"] != "source":
                    continue
                dest = relative(row["source_path"])
                key = dest.as_posix()
                require(key in inv["extracted_files"] and digest == inv["extracted_files"][key]["sha256"],
                        "unexpected source artifact")
                require(folded.setdefault(key.casefold(), key) == key, "case-insensitive source collision")
                if key in seen:
                    require(seen[key] == digest, "conflicting overlapping capsules")
                    continue
                total += len(data)
                require(len(seen) < 512 and total <= 32 * 1024 * 1024, "source budget exceeded")
                q = target / dest
                q.parent.mkdir(parents=True, exist_ok=True)
                q.write_bytes(data)
                seen[key] = digest
        require(seen == {k: v["sha256"] for k, v in inv["extracted_files"].items()},
                "incomplete source union")
        for key, digest in inv["licenses"].items():
            rel = relative(key)
            data = checked_bytes(snaps / "upstream", rel)
            require(sha(data) == digest, "license digest mismatch")
            require(key.casefold() not in folded, "license/source collision")
            q = target / rel
            q.parent.mkdir(parents=True, exist_ok=True)
            with q.open("xb") as f:
                f.write(data)
        actual = cache_digest(target)
        require(actual == packet["snapshot_sha256"]["extracted"], "assembled snapshot digest mismatch")
        stage.rename(output)
    return {"status": "authorized_inputs_reassembled", "source_files": len(seen),
            "extracted_snapshot_sha256": actual, "behavior_verified": False}


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    for key in ("inputs", "reviews", "owner-authorization", "output"):
        ap.add_argument("--" + key, type=Path, required=True)
    args = ap.parse_args()
    try:
        print(json.dumps(assemble(args.inputs.absolute(), args.reviews, args.owner_authorization,
                                  args.output.absolute())))
    except (ValueError, OSError, KeyError, TypeError) as e:
        raise SystemExit("Assembly refused: " + str(e))


if __name__ == "__main__":
    main()
