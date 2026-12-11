"""Opt-in real application replay with manifest-derived Python import roots.

Only the trusted first-party test bootstrap changes. The authorized workload,
source snapshots, wheel identities, isolation and independent oracle are
otherwise unchanged. Does not approve new upstream code or discover a source.
"""
import argparse
import json
from pathlib import Path
import sys
import tempfile

from reassemble_reviewed_runtime import checked_bytes, relative, sha
from run_cross_registry_remaining import cache_digest, read_owner_authorization
from run_langgraph_runtime_parity import (
    CASE, WORKER, compare_variant, docker, inputs, require,
)
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from python_package_roots import detect_roots

OLD_BOOTSTRAP = (
    '    for package in ("langgraph", "checkpoint", "checkpoint-sqlite", "sdk-py", "prebuilt"):\n'
    '        sys.path.insert(0, "/app/libs/" + package)\n'
)
REPO = Path(__file__).resolve().parents[1]


def plan(root, packet):
    raw = checked_bytes(root, relative("source-preflight.json"))
    require(sha(raw) == packet["evidence_sha256"]["source-preflight.json"], "inventory digest mismatch")
    inventory = json.loads(raw)
    require(inventory["upstream_revision"] == packet["source_revision"], "revision mismatch")
    manifests = set()
    for capsule in inventory["capsules"]:
        name = relative(capsule["name"])
        require(len(name.parts) == 1, "invalid capsule name")
        manifest = checked_bytes(root.parent / name, relative("manifest.json"))
        require(sha(manifest) == capsule["manifest_sha256"], "manifest digest mismatch")
        data = json.loads(manifest)
        require(data["source_commit_sha"] == packet["source_revision"], "capsule revision mismatch")
        for row in data["files"]:
            if row["file_kind"] == "dependency_manifest":
                payload = checked_bytes(root.parent / name, relative(row["capsule_path"]))
                require(sha(payload) == row["sha256"] and len(payload) == row["size_bytes"],
                        "dependency manifest integrity mismatch")
                manifests.add(relative(row["source_path"]).as_posix())
    return detect_roots(list(inventory["extracted_files"]), sorted(manifests))


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    for key in ("inputs", "reviews", "owner-authorization", "prior-trial", "output"):
        ap.add_argument("--" + key, type=Path, required=True)
    args = ap.parse_args()
    raw = args.reviews.read_bytes()
    packet = json.loads(raw)
    auth, _ = read_owner_authorization(args.owner_authorization, raw)
    require(auth["cache_sha256"] == {CASE: packet["snapshot_sha256"]},
            "owner attestation does not cover exact comparison snapshots")
    require(packet["execution_review_status"] == "reviewed_restricted_development",
            "artifact review not cleared")
    paths = inputs(args.inputs.resolve(), packet)
    roots = plan(args.inputs.resolve(), packet)
    reference = json.loads((REPO / "docs/validation/langgraph-automated-assembly-trial-04-20261206.json").read_text())
    require(reference["review_sha256"] == sha(raw), "reference review mismatch")
    prior = args.prior_trial
    result_bytes = (prior / "result.json").read_bytes()
    require(sha(result_bytes) == reference["result_sha256"], "prior result digest mismatch")
    result = json.loads(result_bytes)
    provisioned = json.loads((prior / "provisioning.json").read_bytes())
    image = reference["runtime_image"]
    require(image == result["runtime_image"] == provisioned["runtime_image_id"], "runtime mismatch")
    require(provisioned["base_image_id"] == packet["base_image"]
            and provisioned["installation_exit_code"] == 0
            and provisioned["network_disabled_during_installation"], "runtime provenance mismatch")
    require({x["name"].lower().replace("_", "-"): x["sha256"] for x in provisioned["resolution"]["packages"]}
            == packet["wheel_sha256"], "wheel closure mismatch")
    inspect = docker("image", "inspect", image, "--format", "{{.Id}}")
    require(inspect.returncode == 0 and inspect.stdout.strip() == image, "runtime image unavailable")
    original = WORKER.read_bytes()
    require(sha(original) == packet["workload_sha256"], "workload digest mismatch")
    source = original.decode("utf-8").replace("\r\n", "\n")
    require(source.count(OLD_BOOTSTRAP) == 1, "unexpected test bootstrap")
    # All roots are derived from verified relative manifest/source identities.
    # Preserve the original dependency directory precedence and all business logic.
    mount_roots = ["/app" if p == "." else "/app/" + p for p in roots]
    bootstrap = "    for package_root in " + repr(mount_roots) + ":\n        sys.path.insert(0, package_root)\n"
    worker_bytes = source.replace(OLD_BOOTSTRAP, bootstrap).encode("utf-8")
    args.output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="root-replay-", dir=args.output.resolve()) as tmp:
        temp = Path(tmp)
        app = temp / "app"
        require(cache_digest(paths["extracted"], snapshot=app) == packet["snapshot_sha256"]["extracted"],
                "source changed during snapshot")
        work = temp / "work"
        work.mkdir()
        (work / WORKER.name).write_bytes(worker_bytes)
        print("DETECTED_PACKAGE_ROOTS", roots, flush=True)
        observed = compare_variant("extracted", app, image, work, args.output.resolve())
        require(observed == result["observations"]["upstream"], "upstream behavior mismatch")
        (args.output / "result.json").write_text(json.dumps({
            "status": "automatic_root_replay_passed",
            "package_roots": roots,
            "runtime_image": image,
            "original_workload_sha256": sha(original),
            "derived_workload_sha256": sha(worker_bytes),
            "snapshot_sha256": packet["snapshot_sha256"]["extracted"],
            "observations": observed,
            "independent_release_certified": False,
            "unfamiliar_source_acceptance_credit": 0,
        }, indent=2), encoding="utf-8")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, RuntimeError) as exc:
        raise SystemExit("Automatic roots replay refused/failed: " + str(exc))
