"""Frozen four-slot catalog benchmark. Requires explicit exact owner authorization."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from run_cross_registry_remaining import (
    cache_digest, read_owner_authorization, retain_verified_bundle, split_stage_timing
)

CASE = "catalog-intake"
FIXTURE = Path(__file__).with_name("catalog_intake_upstream_cases.json")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def load(path):
    return json.loads(path.read_bytes())


def reviewed_request(reviews_path, auth_path, packet, packet_hash, root):
    raw = reviews_path.read_bytes()
    auth, auth_hash = read_owner_authorization(auth_path, raw)
    if packet_hash not in auth["evidence"]:
        raise ValueError("owner decision must identify exact review packet digest")
    if digest(raw) != packet["reviews_sha256"]:
        raise ValueError("review packet mismatch")
    fixture = FIXTURE.read_bytes()
    if digest(fixture) != packet["fixture_sha256"]:
        raise ValueError("frozen fixture mismatch")
    review = json.loads(raw)[CASE]
    if set(review) != {"python_image_id", "node_image_id", "approved_sources", "manifest_provisioning"}:
        raise ValueError("unexpected review fields")
    approvals = review["approved_sources"]
    identities = {(a["repository"].lower(), a["commit"]) for a in approvals
                  if a.get("license_reviewed") is True}
    expected = {(a["repository"].lower(), a["commit"]) for a in packet["sources"]}
    if len(approvals) != 4 or len(expected) != 4 or identities != expected:
        raise ValueError("exact four reviewed sources required")
    for key in ("python_image_id", "node_image_id"):
        if review[key] != packet["runtime_images"][key] or not re.fullmatch(r"sha256:[0-9a-f]{64}", review[key]):
            raise ValueError("immutable reviewed runtime required")
    caches = auth["cache_sha256"].get(CASE)
    if caches != packet["cache_sha256"] or set(caches or {}) != {"python_cache", "npm_cache"}:
        raise ValueError("exact reviewed cache digests required")
    frozen = {}
    for key in ("python_cache", "npm_cache"):
        dest = root / key
        if cache_digest(review["manifest_provisioning"][key], dest) != caches[key]:
            raise ValueError("cache digest mismatch")
        frozen[key] = str(dest)
    req = json.loads(fixture)
    if len(req["slots"]) != 4 or len(req["graph_cases"]) != 6 or any(len(s["contract_cases"]) != 6 for s in req["slots"]):
        raise ValueError("unchanged four-slot contract required")
    req.update(review)
    req.update(manifest_provisioning=frozen, excluded_owners=["KUNDURUHIMANEESHREDDY"])
    target = root / "target"
    target.mkdir()
    (target / "README.md").write_text(req["requirement"], encoding="utf-8")
    req.update(target_root=str(target), output_root=str(root / "published"))
    return req, auth, auth_hash


def verify_publication(req, result, output, packet):
    rt = result["runtime"]
    if not (result["published"] and rt["polyglot_verified"] and rt["runtime_family_count"] == 2
            and rt["component_count"] == 4 and rt["graph_cases_passed"] == 6
            and rt["all_graph_node_outputs_independently_verified"]):
        raise ValueError("native graph acceptance failed")
    if [c["contract_cases_passed"] for c in rt["graph_evidence"]["components"]] != [6] * 4:
        raise ValueError("component contracts incomplete")
    model = load(output / "polyglot-graph-model.json")
    discovered = model["upstream_discovery"]
    if discovered["manual_component_catalog_supplied"] is not False:
        raise ValueError("manual catalog was supplied")
    selected = {(x["repository"].lower(), x["commit"]) for x in discovered["selected"]}
    if selected != {(x["repository"].lower(), x["commit"]) for x in packet["sources"]}:
        raise ValueError("selected source identity mismatch")
    manifests = discovered["manifest_provisioning"]
    if len(manifests) != 4 or not all(v["dependency_requirements_inferred_from_static_manifest"] for v in manifests):
        raise ValueError("static manifest provisioning incomplete")
    if sorted(json.dumps(v["manifest_requirements"], sort_keys=True) for v in manifests) != sorted([json.dumps({})] * 3 + [json.dumps({"is-whitespace-code-point": "1.0.1"}, sort_keys=True)]):
        raise ValueError("required reviewed dependency not evidenced")
    base = output / "application/.composer/polyglot/components"
    component_observations = []
    for j, slot in enumerate(req["slots"]):
        component = base / f"discovered-process-{j}"
        for i, case in enumerate(slot["contract_cases"], 1):
            actual_input = load(component / f".contract-{i}-request" / "input.json")
            actual_output = load(component / f"contract-{i}" / "output.json")
            if actual_input != case["input"] or actual_output != case["expected_output"]:
                raise ValueError(f"independent component mismatch {j}:{i}")
            component_observations.append({"component": j, "case": i,
                                           "input": actual_input, "output": actual_output})
    observations = []
    for i, case in enumerate(req["graph_cases"], 1):
        actual = {}
        for j in range(4):
            path = base / f"discovered-process-{j}" / f"graph-{i}-node-{j}" / "output.json"
            actual[str(j)] = load(path)
        if actual != case["expected_output"]:
            raise ValueError(f"independent node mismatch in graph case {i}")
        observations.append(actual)
    return model, observations, component_observations


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--reviews", type=Path, required=True)
    parser.add_argument("--owner-authorization", type=Path, required=True)
    parser.add_argument("--review-packet", type=Path, required=True)
    args = parser.parse_args()
    packet_bytes = args.review_packet.read_bytes()
    packet = json.loads(packet_bytes)
    packet_hash = digest(packet_bytes)
    if packet["case"] != CASE or packet["execution_authorized"] is not False:
        raise ValueError("expected immutable preauthorization packet")
    if digest(Path(__file__).read_bytes()) != packet["runner_sha256"]:
        raise ValueError("runner hash mismatch")
    if digest(args.exe.read_bytes()) != packet["executor_sha256"]:
        raise ValueError("reviewed executable mismatch")
    args.output.mkdir(parents=True, exist_ok=False)
    started = time.monotonic()
    events = []
    report = {"status": "failed", "independent_release_certified": False}
    with tempfile.TemporaryDirectory(prefix="ct-", dir=args.output.resolve()) as tmp:
        root = Path(tmp)
        output = root / "published"
        try:
            req, auth, auth_hash = reviewed_request(args.reviews, args.owner_authorization, packet, packet_hash, root)
            path = root / "request.json"
            path.write_text(json.dumps(req), encoding="utf-8")
            proc = subprocess.run([str(args.exe.resolve()), "construct", "qwen2.5:3b-instruct", str(path)],
                                  capture_output=True, text=True, encoding="utf-8", errors="replace",
                                  timeout=1200, env={**os.environ, "COMPOSER_STAGE_TIMING": "1"})
            events, stderr = split_stage_timing(proc.stderr)
            if proc.returncode:
                (args.output / "construction.stderr.log").write_text(stderr[:262144], encoding="utf-8")
                raise ValueError(stderr[:4000])
            result = json.loads(proc.stdout)
            model, observations, component_observations = verify_publication(req, result, output, packet)
            with (output / "development-authorization.json").open("x", encoding="utf-8") as f:
                json.dump({"scope": auth["scope"], "owner": auth["owner"], "date": auth["date"],
                           "authorization_sha256": auth_hash, "reviews_sha256": auth["reviews_sha256"],
                           "cache_sha256": auth["cache_sha256"][CASE],
                           "independent_release_certified": False}, f, indent=2)
            retained = retain_verified_bundle(output, args.output.resolve(), CASE)
            report.update(status="passed", proof={"result": result}, model=model,
                          independently_verified_graph_outputs=observations,
                          independently_verified_component_outputs=component_observations,
                          retained_bundle=retained, owner_authorization_sha256=auth_hash)
        except (ValueError, AssertionError, OSError, KeyError, TypeError, subprocess.TimeoutExpired) as exc:
            report.update(reason=str(exc)[:4000], output_exists=output.exists())
    report.update(elapsed_seconds=round(time.monotonic()-started,3),
                  stage_timing=events, fixture_sha256=packet["fixture_sha256"])
    (args.output / "catalog-intake.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(CASE, report["status"], report["elapsed_seconds"], flush=True)
    return 0 if report["status"] == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
