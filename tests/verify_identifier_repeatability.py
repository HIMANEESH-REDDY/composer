"""Read-only repeatability auditor for the separately authorized identifier trials."""
import argparse
import json
from pathlib import Path
import copy

REPO = Path(__file__).resolve().parent.parent
import run_identifier_utf8_runtime_checked_acceptance as runner
from run_retained_publication_audit import audit, canonical, load, regular, require, sha

def packet_at(q, name, expected):
    packet = load(q, name)
    require(sha(canonical(packet["packet"]).encode()) == packet["packet_sha256"] == expected,
            "packet digest mismatch")
    return packet["packet"]

def observe(path, q, p, digest):
    receipt = load(q, "trial-receipt.json")
    report = load(path, runner.NAME + ".json")
    authorization = sha(regular(q, "owner-authorization.json").read_bytes())
    require(receipt["exit_code"] == 0 and receipt["consumed"] is True
            and receipt["additional_attempts_authorized"] is False
            and receipt["packet_sha256"] == report["packet_sha256"] == digest
            and receipt["authorization_sha256"] == report["owner_authorization_sha256"] == authorization,
            "trial receipt mismatch")
    require(regular(q, "owner-authorization.json.consumed").read_text().splitlines() == [authorization, digest],
            "consumption marker mismatch")
    require(sha(regular(q, "composer-discovered-graph.exe").read_bytes()) == p["executor_sha256"],
            "executor mismatch")
    require(sha(regular(q, "proposed-reviews.json").read_bytes()) == p["reviews_sha256"],
            "reviews mismatch")
    for filename, expected in p["bound_files"].items():
        require(sha(regular(REPO, filename).read_bytes()) == expected, "bound file mismatch: " + filename)
    evidence = load(REPO, runner.EVIDENCE)
    fixture, edges, _ = runner.fixture_request(evidence)
    result = audit(path, runner.NAME,
                   dict(p, raw_report_sha256=sha(regular(path, runner.NAME + ".json").read_bytes())),
                   fixture, edges)
    bundle = regular(path, report["retained_bundle"], True)
    runner.verify_provisioning(report["model"], evidence)
    runner.verify_capsule_sources(bundle, evidence)
    require(sorted(report["model"]["upstream_discovery"]["reviewed_offline_bundles"], key=runner.identity)
            == sorted(p["reviewed_bundles"], key=runner.identity), "reviewed bundles mismatch")
    base = regular(bundle, "application/.composer/polyglot/components", True)
    manifests = []
    for j, row in enumerate(result["capsules"]):
        cap = regular(base, f"discovered-process-{j}/capsule", True)
        m = load(cap, "manifest.json")
        manifests.append(dict(row, capsule_id=m["capsule_id"],
                              created_at_unix=m["created_at_unix"],
                              boundary_warnings=m["boundary_warnings"],
                              file_inventory=sorted(m["files"], key=lambda x:x["capsule_path"])))
    return {"manifests":manifests, "component_outputs":result["component_outputs"],
            "node_outputs":result["node_outputs"], "graph_cases":result["graph_cases"],
            "report_sha256":result["raw_report_sha256"],
            "publication_sha256":sha(regular(bundle, "composer-construction-evidence.json").read_bytes()),
            "authorization_sha256":authorization}

def compare(observed, spec):
    require(observed["graph_cases"] == spec["required_graph_cases"], "graph count mismatch")
    require(len(observed["component_outputs"]) == spec["required_component_contracts"], "component count mismatch")
    require(len(observed["node_outputs"]) == spec["required_node_outputs"], "node count mismatch")
    require(canonical(observed["component_outputs"]) == canonical(spec["baseline_component_outputs"]),
            "component outputs mismatch")
    require(canonical(observed["node_outputs"]) == canonical(spec["baseline_node_outputs"]),
            "node outputs mismatch")
    require(len(observed["manifests"]) == len(spec["baseline_manifests"]) == 2, "manifest count mismatch")
    for actual, expected in zip(observed["manifests"], spec["baseline_manifests"]):
        require(actual["manifest_sha256"] == expected["manifest_sha256"], "manifest bytes mismatch")
        require(canonical(actual) == canonical(expected), "manifest inventory or identity mismatch")

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--self-test", action="store_true")
    for name in ("baseline", "baseline-packet-dir", "candidate", "candidate-packet-dir"):
        p.add_argument("--"+name, type=Path, required=True)
    p.add_argument("--spec-sha256", required=True)
    p.add_argument("--packet-sha256", required=True)
    p.add_argument("--baseline-packet-name", default="packet-runtime-recovery.json")
    args = p.parse_args()
    Q = args.candidate_packet_dir.resolve()
    BASE = args.baseline.resolve()
    CANDIDATE = args.candidate.resolve()
    old_q = args.baseline_packet_dir.resolve()
    SPEC_SHA = args.spec_sha256
    PACKET_SHA = args.packet_sha256
    require(BASE != CANDIDATE and old_q != Q, "independent paths required")
    require(all(len(v)==64 and all(c in "0123456789abcdef" for c in v)
                for v in (SPEC_SHA,PACKET_SHA)), "invalid expected digest")
    require(sha(regular(Q,"repeatability-requirements.json").read_bytes()) == SPEC_SHA,
            "comparison specification changed")
    spec = load(Q, "repeatability-requirements.json")
    require(spec["next_packet_sha256"] == PACKET_SHA, "specification packet mismatch")
    baseline_packet = packet_at(old_q, args.baseline_packet_name, spec["baseline_packet_sha256"])
    next_packet = packet_at(Q,"packet.json",PACKET_SHA)
    require(set(baseline_packet) == set(next_packet) and
            sorted(k for k in baseline_packet if baseline_packet[k] != next_packet[k])
            == ["output","reviews_sha256"], "repeatability packet changed frozen inputs")
    require(Path(baseline_packet["output"]).resolve() == BASE and
            Path(next_packet["output"]).resolve() == CANDIDATE,
            "packet output path mismatch")
    require(spec["require_exact_manifest_bytes"] is True
            and spec["require_exact_file_inventory_and_hashes"] is True
            and spec["require_exact_contract_and_node_inputs_outputs"] is True
            and spec["required_component_contracts"] == 10
            and spec["required_graph_cases"] == 5
            and spec["required_node_outputs"] == 10,
            "invalid repeatability scope")
    base = observe(BASE,old_q,baseline_packet,spec["baseline_packet_sha256"])
    require(base["report_sha256"] == spec["baseline_report_sha256"]
            and base["publication_sha256"] == spec["baseline_publication_sha256"],
            "baseline changed")
    compare(base,spec)
    if args.self_test:
        controls = []
        for name, mutate in [
            ("manifest_bytes", lambda a:a["manifests"][0].update(manifest_sha256="0"*64)),
            ("capsule_id", lambda a:a["manifests"][0].update(capsule_id="changed")),
            ("timestamp", lambda a:a["manifests"][0].update(created_at_unix=1)),
            ("parent_warning", lambda a:a["manifests"][0]["boundary_warnings"].append("changed")),
            ("file_inventory", lambda a:a["manifests"][0]["file_inventory"].pop()),
            ("component_output", lambda a:a["component_outputs"][0].update(output={})),
            ("node_output", lambda a:a["node_outputs"][0].update(output={})),
            ("graph_count", lambda a:a.update(graph_cases=4)),
        ]:
            mutated = copy.deepcopy(base)
            mutate(mutated)
            try:
                compare(mutated,spec)
            except ValueError as exc:
                controls.append({"case":name,"rejected":True,"reason":str(exc)})
            else:
                raise ValueError("negative control accepted: "+name)
        require(not CANDIDATE.exists() and not (Q/"owner-authorization.json").exists(),
                "candidate or authorization already exists")
        print(json.dumps({"baseline":"passed","negative_controls":controls,
                          "independent_trial_executed":False},indent=2))
        return 0
    require(CANDIDATE.exists(), "trial 9 has not executed")
    candidate = observe(CANDIDATE,Q,next_packet,PACKET_SHA)
    require(candidate["authorization_sha256"] != base["authorization_sha256"]
            and candidate["report_sha256"] != base["report_sha256"],
            "independent execution evidence missing")
    compare(candidate,spec)
    print(json.dumps({"same_platform_repeatability":"passed","manifests":2,
                      "component_contracts":10,"graph_cases":5,"node_outputs":10,
                      "baseline_report_sha256":base["report_sha256"],
                      "candidate_report_sha256":candidate["report_sha256"]},indent=2))
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
