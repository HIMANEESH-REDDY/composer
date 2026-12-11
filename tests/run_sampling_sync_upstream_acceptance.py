"""One exact owner-authorized sampling construction trial; no manual candidate catalog."""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
import time

from run_cross_registry_remaining import (
    cache_digest, read_owner_authorization, retain_verified_bundle, split_stage_timing,
)
from run_retained_publication_audit import canonical, load, read, regular, require, sha

CASE = "sampling-sync"
REPO = Path(__file__).resolve().parents[1]
ORIGINAL = "tests/sampling_sync_unfamiliar_cases.json"
BOUNDARY = "tests/sampling_sync_numeric_boundary_cases.json"


def source_identity(row):
    return (row["repository"].lower(), row["commit"], row["entrypoint"])


def checked_fixture(packet):
    original = read(REPO, ORIGINAL)
    boundary = read(REPO, BOUNDARY)
    require(sha(original) == packet["original_fixture_sha256"], "original fixture mismatch")
    require(sha(boundary) == packet["additional_boundary_fixture_sha256"], "boundary fixture mismatch")
    request = json.loads(original)
    extra = json.loads(boundary)["cases"]
    require(len(request["slots"]) == 2 and len(request["graph_cases"]) == 6 and len(extra) == 9,
            "unexpected frozen case inventory")
    require([len(s["contract_cases"]) for s in request["slots"]] == [6, 6], "original contracts changed")
    for case in extra:
        request["slots"][0]["contract_cases"].append({
            "input": case["input"]["0"], "expected_output": case["expected_output"]["0"],
        })
        request["slots"][1]["contract_cases"].append({
            "input": case["expected_output"]["0"], "expected_output": case["expected_output"]["1"],
        })
    request["graph_cases"].extend(extra)
    for i, case in enumerate(request["graph_cases"]):
        a, b = (case["input"]["0"][key] for key in ("a", "b"))
        require(all(type(n) is int and 0 < n < 2**53 for n in (a, b)), "invalid reference input")
        g = math.gcd(a, b)
        expected = {"0": {"tick": g}, "1": {"binary": g.bit_count() == 1}}
        require(canonical(expected) == canonical(case["expected_output"]), "independent oracle mismatch")
        for j in range(2):
            contract = request["slots"][j]["contract_cases"][i]
            inp = case["input"]["0"] if j == 0 else expected["0"]
            require(canonical(contract) == canonical({"input": inp, "expected_output": expected[str(j)]}),
                    "component oracle mismatch")
    require(packet["graph_cases"] == 15 and packet["component_contracts"] == 30,
            "packet acceptance counts mismatch")
    return request


def check_inputs(args):
    raw = args.review_packet.read_bytes()
    packet = json.loads(raw)
    require(packet["case"] == CASE and packet["execution_authorized"] is False
            and packet["requested_construction_attempts"] == 1, "immutable preauthorization packet required")
    require(sha(Path(__file__).read_bytes()) == packet["runner_sha256"], "runner mismatch")
    require(sha(args.exe.read_bytes()) == packet["executor_sha256"], "executor mismatch")
    for path, digest in packet["helper_sha256"].items():
        require(sha(read(REPO, path)) == digest, "runner dependency mismatch")
    require(args.output.name == packet["report_directory"] and not args.output.exists(),
            "exact fresh report directory required")
    reviews_raw = args.reviews.read_bytes()
    require(sha(reviews_raw) == packet["reviews_sha256"], "review bytes mismatch")
    reviews = json.loads(reviews_raw)
    require(set(reviews) == {CASE}, "unexpected review case")
    review = reviews[CASE]
    require(set(review) == {"python_image_id", "node_image_id", "approved_sources", "manifest_provisioning"},
            "unexpected review fields")
    expected = [
        dict(repository=x["repository"], commit=x["commit"], entrypoint=x["entrypoint"], license_reviewed=True)
        for x in packet["sources"]
    ]
    require(len(expected) == 2 and review["approved_sources"] == expected,
            "exact entrypoint-scoped reviews required")
    for key in ("python_image_id", "node_image_id"):
        image = review[key]
        require(image == packet["runtime_images"][key], "runtime image mismatch")
        inspected = subprocess.check_output(["docker", "image", "inspect", "--format", "{{.Id}}", image],
                                            text=True, timeout=20).strip()
        require(inspected == image, "pinned image unavailable")
    require(set(review["manifest_provisioning"]) == {"python_cache", "npm_cache"}, "invalid review cache map")
    for key, path in review["manifest_provisioning"].items():
        require(cache_digest(path) == packet["cache_sha256"][key], "reviewed cache mismatch")
    request = checked_fixture(packet)
    qualification = load(REPO, packet["qualification_report"])
    require(sha(read(REPO, packet["qualification_report"])) == packet["qualification_report_sha256"]
            and qualification["status"] == "passed" and qualification["summary"]["cases_passed"] == 15
            and qualification["summary"]["node_outputs_passed"] == 30, "qualification report mismatch")
    require(len(qualification["source_reviews"]) == 2, "qualification source inventory mismatch")
    for source, qualified, wrapper in zip(packet["sources"], qualification["source_reviews"],
                                          qualification["qualification_wrappers"]):
        require(source["repository"] == qualified["repository"] and source["commit"] == qualified["commit"]
                and source["tree"] == qualified["tree"]
                and source["entrypoint"].endswith("/" + wrapper["staged_source"]),
                "qualification identity mismatch")
        files = {f["path"]: f for f in source["files"]}
        require(len(files) == len(source["files"]) and all(files.get(f["path"]) == f for f in qualified["files"]),
                "qualification source bytes mismatch")
    require(sha(read(REPO, packet["native_discovery_report"])) == packet["native_discovery_report_sha256"],
            "native discovery evidence mismatch")
    discovery = load(REPO, packet["native_discovery_report"])
    require(discovery["native_discovery"]["status"] == "passed"
            and discovery["native_discovery"]["qualified_identities_recovered"] == 2
            and discovery["native_discovery"]["executor_sha256"] == packet["executor_sha256"]
            and discovery["native_discovery"]["execution_authorized"] is False,
            "native discovery acceptance incomplete")
    return packet, sha(raw), reviews_raw, review, request


def verify_publication(request, result, output, packet):
    rt = result["runtime"]
    require(result["published"] is True and rt["polyglot_verified"] is True
            and rt["runtime_family_count"] == 2 and rt["component_count"] == 2
            and rt["graph_cases_passed"] == 15 and rt["all_graph_node_outputs_independently_verified"] is True,
            "native graph acceptance incomplete")
    model = load(output, "polyglot-graph-model.json")
    discovery = model["upstream_discovery"]
    require(discovery["manual_component_catalog_supplied"] is False
            and discovery["architecture_bound_before_discovery"] is True
            and discovery["automatic_license_clearance"] is False, "unexpected discovery mode")
    require([source_identity(x) for x in discovery["selected"]] ==
            [source_identity(x) for x in packet["sources"]], "selected entrypoint identities differ")
    require(discovery["exact_source_approvals"] == request["approved_sources"], "source approval mismatch")
    base = regular(output, "application/.composer/polyglot/components", True)
    evidence = load(output, "application/.composer/polyglot/evidence.json")
    require(canonical(evidence) == canonical(rt["graph_evidence"]), "native evidence mismatch")
    require([x["contract_cases_passed"] for x in evidence["components"]] == [15, 15],
            "component acceptance incomplete")
    proofs = discovery["manifest_provisioning"]
    require(len(proofs) == 2, "manifest provisioning missing")
    contracts, graphs, capsules = [], [], []
    for j, source in enumerate(packet["sources"]):
        component = regular(base, f"discovered-process-{j}", True)
        for i, contract in enumerate(request["slots"][j]["contract_cases"], 1):
            inp = load(component, f".contract-{i}-request/input.json")
            out = load(component, f"contract-{i}/output.json")
            require(canonical(inp) == canonical(contract["input"]) and
                    canonical(out) == canonical(contract["expected_output"]), "component output mismatch")
            contracts.append({"component": j, "case": i, "input": inp, "output": out})
        for i, case in enumerate(request["graph_cases"], 1):
            inp = load(component, f".graph-{i}-node-{j}-request/input.json")
            out = load(component, f"graph-{i}-node-{j}/output.json")
            expected_input = case["input"]["0"] if j == 0 else case["expected_output"]["0"]
            require(canonical(inp) == canonical(expected_input) and
                    canonical(out) == canonical(case["expected_output"][str(j)]), "graph output mismatch")
            graphs.append({"component": j, "case": i, "input": inp, "output": out})
        capsule = regular(component, "capsule", True)
        m = load(capsule, "manifest.json")
        require(m["source_repository_url"].lower() == source["repository"].lower()
                and m["source_commit_sha"] == source["commit"] and m["source_tree_sha"] == source["tree"],
                "capsule source provenance mismatch")
        require(m["capsule_id"] == evidence["components"][j]["capsule_id"], "capsule identity mismatch")
        image = request["python_image_id"] if j == 0 else request["node_image_id"]
        proof = proofs[j]
        require(proof["runtime_image_id"] == image == evidence["components"][j]["runtime_image_id"]
                and proof["dependency_requirements_inferred_from_static_manifest"] is True
                and proof["manifest_requirements"] == {}, "reviewed empty dependency closure mismatch")
        expected = {f["path"]: f for f in source["files"]}
        seen, seen_artifacts = set(), set()
        wrapper = "composer_library_process.py" if j == 0 else "composer_library_process.cjs"
        runtime = regular(component, "runtime", True)
        staged = set()
        for f in m["files"]:
            path = f["source_path"].replace("\\", "/")
            artifact = f["capsule_path"]
            require(path not in seen and artifact not in seen_artifacts, "duplicate source artifact")
            seen.add(path)
            seen_artifacts.add(artifact)
            b = read(capsule, artifact)
            require(len(b) == f["size_bytes"] and sha(b) == f["sha256"], "capsule integrity mismatch")
            if path == wrapper:
                require(f["file_kind"] == "source" and artifact == "source/" + wrapper,
                        "unexpected generated bridge")
            else:
                require(path in expected and sha(b) == expected[path]["sha256"]
                        and len(b) == expected[path]["bytes"], "unreviewed source artifact")
            if artifact.startswith("source/"):
                rel = artifact.removeprefix("source/")
            elif artifact.startswith("context/manifests/"):
                rel = artifact.removeprefix("context/manifests/")
            else:
                continue
            require(rel not in staged and read(runtime, rel) == b, "runtime staged bytes differ")
            staged.add(rel)
        require(seen == set(expected) | {wrapper}, "reviewed source closure differs")
        actual = {p.relative_to(runtime).as_posix() for p in runtime.rglob("*") if p.is_file()}
        require(actual == staged, "unexpected runtime files")
        capsules.append({"component": j, "source": source_identity(source),
                         "manifest_sha256": sha(read(capsule, "manifest.json")), "files_verified": len(seen)})
    require(len(contracts) == 30 and len(graphs) == 30, "incomplete independent acceptance")
    return model, contracts, graphs, capsules


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--reviews", type=Path, required=True)
    parser.add_argument("--review-packet", type=Path, required=True)
    parser.add_argument("--owner-authorization", type=Path)
    parser.add_argument("--check-only", action="store_true", help="Validate pinned inputs; never construct or consume consent")
    args = parser.parse_args()
    packet, packet_hash, review_bytes, review, request = check_inputs(args)
    if args.check_only:
        print("PACKET_PREFLIGHT_OK 15 graph cases 30 component contracts; no execution")
        return 0
    require(args.owner_authorization is not None, "explicit construction authorization required")
    auth, auth_hash = read_owner_authorization(args.owner_authorization, review_bytes)
    require(packet_hash in auth["evidence"], "owner receipt must identify the exact construction packet")
    require(auth["cache_sha256"].get(CASE) == packet["cache_sha256"], "authorized cache mismatch")
    args.output.mkdir(parents=True, exist_ok=False)
    marker = args.owner_authorization.with_name(args.owner_authorization.name + ".consumed")
    with marker.open("x", encoding="ascii") as out:
        out.write(auth_hash + "\n" + packet_hash + "\n")
    start = time.monotonic()
    report = {"status": "failed", "authorization_scope": auth["scope"], "packet_sha256": packet_hash,
              "owner_authorization_sha256": auth_hash, "construction_attempts": 1,
              "independent_release_certified": False}
    with tempfile.TemporaryDirectory(prefix="sampling-", dir=args.output.resolve()) as tmp:
        root = Path(tmp)
        output = root / "published"
        try:
            frozen = {}
            for key, path in review["manifest_provisioning"].items():
                dest = root / key
                require(cache_digest(path, dest) == packet["cache_sha256"][key], "cache snapshot mismatch")
                frozen[key] = str(dest)
            request.update(review)
            request.update(manifest_provisioning=frozen, excluded_owners=["KUNDURUHIMANEESHREDDY"])
            target = root / "target"
            target.mkdir()
            (target / "README.md").write_text(request["requirement"], encoding="utf-8")
            request.update(target_root=str(target), output_root=str(output))
            path = root / "request.json"
            path.write_text(json.dumps(request), encoding="utf-8")
            proc = subprocess.run([str(args.exe.resolve()), "construct", "qwen2.5:3b-instruct", str(path)],
                                  capture_output=True, timeout=1200,
                                  env={**os.environ, "COMPOSER_STAGE_TIMING": "1"})
            report["exit"] = proc.returncode
            report["stage_timing"], stderr = split_stage_timing(proc.stderr)
            (args.output / "construction.stderr.log").write_text(stderr[:262144], encoding="utf-8")
            require(proc.returncode == 0 and len(proc.stdout) <= 16*1024*1024, "native construction failed")
            result = json.loads(proc.stdout)
            model, contracts, graphs, capsules = verify_publication(request, result, output, packet)
            receipt = {"scope": auth["scope"], "owner": auth["owner"], "date": auth["date"],
                       "authorization_sha256": auth_hash, "reviews_sha256": auth["reviews_sha256"],
                       "packet_sha256": packet_hash, "independent_release_certified": False}
            with (output / "development-authorization.json").open("x", encoding="utf-8") as out:
                json.dump(receipt, out, indent=2)
            retained = retain_verified_bundle(output, args.output.resolve(), CASE)
            report.update(status="passed", retained_bundle=retained, model=model, proof={"result": result},
                          component_contracts=contracts, graph_nodes=graphs, capsules=capsules)
        except (ValueError, AssertionError, OSError, KeyError, TypeError, subprocess.TimeoutExpired) as exc:
            report.update(reason=str(exc)[:4000], native_publication_exists=output.exists())
    report["elapsed_seconds"] = round(time.monotonic() - start, 3)
    with (args.output / "sampling-sync.json").open("x", encoding="utf-8") as f:
        json.dump(report, f, indent=2)
    print(CASE, report["status"], report["elapsed_seconds"])
    return int(report["status"] != "passed")


if __name__ == "__main__":
    raise SystemExit(main())
