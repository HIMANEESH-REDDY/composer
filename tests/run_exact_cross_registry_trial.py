"""Exact, one-use packet guard around the unchanged cross-registry runner.

No source approval is inferred. Check-only mode never executes upstream code.
Development acceptance is not independent production certification.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from run_cross_registry_remaining import cache_digest, read_owner_authorization
from run_retained_publication_audit import audit, canonical, load, read, regular


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def identity(source):
    return (source["repository"].lower(), source["commit"], source["entrypoint"])


def check_inputs(args, repo):
    packet = json.loads(args.packet.read_bytes())
    require(digest(args.packet) == args.packet_sha256, "packet hash mismatch")
    require(packet["requested_construction_attempts"] == 1
            and packet["execution_authorized"] is False
            and packet["independent_release_certified"] is False,
            "invalid development packet scope")
    require(args.output == Path.home() / packet["report_directory"]
            and Path(packet["report_directory"]).name == packet["report_directory"]
            and not args.output.exists(), "exact fresh home-relative output required")
    require(digest(args.exe) == packet["executor_sha256"], "executor mismatch")
    require(set(packet["repository_files_sha256"]) == {
        "tests/run_exact_cross_registry_trial.py",
        "tests/run_cross_registry_remaining.py",
        "tests/run_retained_publication_audit.py",
        "tests/test_live_discovered_dependency_graph.py",
        "tests/cross_registry_remaining_cases.json",
        "tests/cross_registry_remaining_component_edges.json",
        packet["prior_review_report"],
        packet["prior_success_report"],
    }, "bound repository inventory mismatch")
    for rel, expected in packet["repository_files_sha256"].items():
        require(digest(regular(repo, rel)) == expected, "bound repository file mismatch")
    require(digest(args.reviews) == packet["reviews_sha256"], "review bytes mismatch")
    reviews = json.loads(args.reviews.read_bytes())
    name = packet["case"]
    require(set(reviews) == {name}, "one reviewed workload required")
    review = reviews[name]
    require({identity(x) for x in review["approved_sources"]} ==
            {identity(x) for x in packet["sources"]}
            and len(review["approved_sources"]) == len(packet["sources"]) == 2
            and all(x["license_reviewed"] is True for x in review["approved_sources"]),
            "exact source approval mismatch")
    require({k: review[k] for k in ("python_image_id", "node_image_id")} ==
            packet["runtime_images"], "runtime identity mismatch")
    for k, path in review["manifest_provisioning"].items():
        require(cache_digest(path) == packet["cache_sha256"][k], "cache digest mismatch")
    require(set(review["manifest_provisioning"]) == set(packet["cache_sha256"]) ==
            {"python_cache", "npm_cache"}, "cache inventory mismatch")
    root_name = packet["review_root_temp_relative"]
    require(Path(root_name).name == root_name, "invalid review root")
    root = regular(Path(tempfile.gettempdir()), root_name, True)
    for item in packet["reviewed_local_files"]:
        require(digest(regular(root, item["path"])) == item["sha256"],
                "reviewed file mismatch")
    rows = load(repo, "tests/cross_registry_remaining_cases.json")
    fixture = [x for x in rows if x[0] == name]
    require(len(fixture) == 1, "exact fixture required")
    fixture = fixture[0]
    require(hashlib.sha256(canonical(fixture).encode()).hexdigest() ==
            packet["fixture_sha256"], "fixture digest mismatch")
    edges = load(repo, "tests/cross_registry_remaining_component_edges.json")
    _, _, _, _, fi, fo, si, so, samples = fixture
    contracts = [[{"input": {fi[0]: x}, "expected_output": {fo[0]: y}}
                  for x, y, z in samples[:3]],
                 [{"input": {si[0]: y}, "expected_output": {so[0]: z}}
                  for x, y, z in samples[:3]]]
    for group, extra in zip(contracts, edges.get(name, [[], []]), strict=True):
        group.extend(extra)
    require(hashlib.sha256(canonical(contracts).encode()).hexdigest() ==
            packet["component_contract_sha256"], "contract digest mismatch")
    require(len(samples) == 5 and sum(map(len, contracts)) == packet["component_contracts"],
            "acceptance inventory mismatch")
    return packet, fixture, edges


def verify_source_and_dependency_inventory(bundle, model, packet):
    """Compare literal retained source files and resolved archive identities."""
    base = regular(bundle, "application/.composer/polyglot/components", True)
    for j, expected in enumerate(packet["capsule_source_inventory"]):
        capsule = regular(base, f"discovered-process-{j}/capsule", True)
        manifest = load(capsule, "manifest.json")
        actual = {item["capsule_path"]: item["sha256"] for item in manifest["files"]
                  if item["capsule_path"] not in ("source/composer_library_process.py",
                                                  "source/composer_library_process.cjs")}
        require(actual == expected, "capsule source inventory mismatch")
        for rel, sha256 in actual.items():
            require(digest(regular(capsule, rel)) == sha256, "capsule source bytes mismatch")
    provisioned = model["manifest_provisioning"]
    require(len(provisioned) == 2, "provisioning inventory mismatch")
    for actual, expected in zip(provisioned, packet["provisioning_inventory"], strict=True):
        require(actual["ecosystem"] == expected["ecosystem"]
                and actual["manifest_requirements"] == expected["manifest_requirements"]
                and actual["manifest"]["sha256"] == expected["manifest_sha256"]
                and actual["installation_exit_code"] == 0,
                "manifest provisioning mismatch")
        if expected["ecosystem"] == "npm":
            require(actual["base_image_id"] == packet["runtime_images"]["node_image_id"]
                    and actual["network_disabled_during_installation"] is True
                    and actual["resolution"]["evidence"]["lifecycle_scripts_disabled"] is True
                    and actual["resolution"]["packages"] == expected["packages"]
                    and actual["resolution"]["evidence"]["lock_sha256"] == expected["lock_sha256"],
                    "reviewed npm resolution mismatch")
        else:
            require(actual["runtime_image_id"] == packet["runtime_images"]["python_image_id"]
                    and actual["no_runtime_dependencies_declared"] is True,
                    "reviewed Python dependency mismatch")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for field in ("exe", "output", "packet", "reviews"):
        p.add_argument("--" + field, required=True, type=Path)
    p.add_argument("--packet-sha256", required=True)
    p.add_argument("--owner-authorization", type=Path)
    p.add_argument("--check-only", action="store_true")
    args = p.parse_args()
    repo = Path(__file__).resolve().parent.parent
    try:
        packet, fixture, edges = check_inputs(args, repo)
        if args.check_only:
            print("EXACT_PACKET_PREFLIGHT_OK; no execution")
            return 0
        require(args.owner_authorization is not None, "explicit construction authorization required")
        auth, auth_hash = read_owner_authorization(args.owner_authorization, args.reviews.read_bytes())
        require(args.packet_sha256 in auth["evidence"], "receipt must identify exact packet")
        name = packet["case"]
        require(auth["cache_sha256"] == {name: packet["cache_sha256"]},
                "authorized cache mismatch")
        marker = args.owner_authorization.with_name(args.owner_authorization.name + ".consumed")
        # Reserve consent before launching the existing runner; never remove a marker.
        with marker.open("x", encoding="ascii") as f:
            f.write(auth_hash + "\n" + args.packet_sha256 + "\n")
        args.output.mkdir(exist_ok=False)
        result = subprocess.run(
            [sys.executable, "-B", str(repo / "tests/run_cross_registry_remaining.py"),
             str(args.exe), str(args.output), "--reviews", str(args.reviews),
             "--case", name, "--retain-bundles", "--owner-authorization",
             str(args.owner_authorization)], cwd=repo, timeout=660,
            env={**os.environ, "PYTHONDONTWRITEBYTECODE": "1"})
        raw = read(args.output, name + ".json")
        report = json.loads(raw)
        evidence = {"packet_sha256": args.packet_sha256,
                    "authorization_sha256": auth_hash,
                    "construction_attempts": 1, "runner_exit": result.returncode,
                    "raw_report_sha256": hashlib.sha256(raw).hexdigest(),
                    "status": "failed", "independent_release_certified": False}
        try:
            require(result.returncode == 0 and report["status"] == "passed",
                    "native acceptance failed")
            require(report["owner_authorization_sha256"] == auth_hash,
                    "authorization mismatch")
            observed = audit(args.output, name, {
                "raw_report_sha256": evidence["raw_report_sha256"],
                "fixture_sha256": packet["fixture_sha256"],
                "component_contract_sha256": packet["component_contract_sha256"],
            }, fixture, edges)
            model = report["model"]["upstream_discovery"]
            require([identity(x) for x in model["selected"]] ==
                    [identity(x) for x in packet["sources"]], "selected source mismatch")
            require(len(observed["component_outputs"]) == packet["component_contracts"]
                    and len(observed["node_outputs"]) == 10, "incomplete independent audit")
            bundle = regular(args.output, report["retained_bundle"], True)
            verify_source_and_dependency_inventory(bundle, model, packet)
            # All retained paths must open with ordinary path syntax, no links.
            files = []
            for path in sorted(bundle.rglob("*")):
                rel = path.relative_to(bundle)
                regular(bundle, rel, path.is_dir())
                if path.is_file():
                    files.append({"path": rel.as_posix(), "sha256": digest(path),
                                  "bytes": path.stat().st_size})
            require(files and max(len(str(bundle / x["path"]).encode("utf-16-le")) // 2
                                 for x in files) <= 240, "retained path budget exceeded")
            evidence.update(status="passed", audit=observed, file_inventory=files,
                            retained_bundle=report["retained_bundle"])
        except (ValueError, OSError, KeyError, TypeError) as exc:
            evidence["reason"] = str(exc)[:512]
        with (args.output / "exact-packet-acceptance.json").open("x", encoding="utf-8") as f:
            json.dump(evidence, f, indent=2)
        return int(evidence["status"] != "passed")
    except (ValueError, OSError, KeyError, TypeError, subprocess.TimeoutExpired) as exc:
        print(str(exc)[:512], file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
