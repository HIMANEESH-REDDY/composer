"""Compare two frozen LangGraph source trees with the same real workload.

Default is non-executing artifact preflight. Execution needs the actual owner's
attestation bound to exact review bytes and three snapshot digests.
No generated approval or production certification.
"""
import argparse
from collections import Counter
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
from run_cross_registry_remaining import cache_digest, read_owner_authorization

WORKER = Path(__file__).with_name("langgraph_runtime_parity_workload.py")
PROVISIONER = Path(__file__).resolve().parents[1] / "scripts" / "provision-library-runtime.py"
CASE = "langgraph-runtime-parity"

# Independent literal application contracts, not values derived from runtime output.
EXPECTED = {
    "normal": (0, {"amount": 75, "path": "standard", "net": 75, "tax": 15,
                   "shipping": 7, "total": 97, "approved": True}, [], []),
    "boundary": (0, {"amount": 100, "path": "discount", "net": 90, "tax": 18,
                     "shipping": 7, "total": 115, "approved": True}, [], []),
    "pause": (73, {"amount": 120, "path": "discount", "net": 108, "tax": 21,
                   "shipping": 7, "total": 136}, ["approve"], ["approve checkout"]),
    "resume": (0, {"amount": 120, "path": "discount", "net": 108, "tax": 21,
                    "shipping": 7, "total": 136, "approved": True}, [], []),
    "crash": (74, None, None, None),
    "recover": (0, {"amount": 99, "path": "standard", "net": 99, "tax": 19,
                     "shipping": 7, "total": 125, "approved": True}, [], []),
}
EVENTS = {
    "normal": {"standard": 1, "tax": 1, "shipping": 1, "join": 1, "approve": 1},
    "boundary": {"discount": 1, "tax": 1, "shipping": 1, "join": 1, "approve": 1},
    "approval": {"discount": 1, "tax": 1, "shipping": 1, "join": 1, "approve": 2},
    "crash": {"standard": 1, "tax": 1, "shipping": 1, "join": 2, "approve": 1},
}


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def docker(*args, timeout=120):
    return subprocess.run(["docker", *map(str, args)], capture_output=True, text=True,
                          encoding="utf-8", errors="replace", timeout=timeout)


def inputs(root, packet):
    paths = {"wheelhouse": root / "wheelhouse",
             "upstream": root / "parity-snapshots/upstream",
             "extracted": root / "parity-snapshots/extracted"}
    require({k: cache_digest(p.resolve()) for k, p in paths.items()} ==
            packet["snapshot_sha256"], "frozen artifact digest mismatch")
    require(sha(WORKER) == packet["workload_sha256"], "workload digest mismatch")
    result = docker("image", "inspect", packet["base_image"], "--format", "{{.Id}}")
    require(result.returncode == 0 and result.stdout.strip() == packet["base_image"],
            "exact base image unavailable")
    return paths


def checked_mount(path, dest, readonly):
    require("," not in str(path), "invalid mount path")
    return f"type=bind,source={path},target={dest}" + (",readonly" if readonly else "")


def compare_variant(variant, app, image, work, trial):
    state = trial / variant
    state.mkdir()
    observed = {}
    for mode, (exit_code, expected_state, next_nodes, interrupts) in EXPECTED.items():
        p = docker("run", "--rm", "--pull=never", "--network=none", "--ipc=none",
                   "--read-only", "--cap-drop=ALL", "--security-opt=no-new-privileges",
                   "--pids-limit=64", "--memory=768m", "--cpus=2", "--user=65534:65534",
                   "--tmpfs", "/tmp:rw,nosuid,nodev,size=64m",
                   "--env", "LANGGRAPH_STRICT_MSGPACK=true", "--env", "LANGSMITH_TRACING=false",
                   "--env", "LANGCHAIN_TRACING_V2=false",
                   "--mount", checked_mount(app, "/app", True),
                   "--mount", checked_mount(work, "/test", True),
                   "--mount", checked_mount(state, "/state", False),
                   "--entrypoint", "python", image, "-I", "-B",
                   "/test/" + WORKER.name, mode, timeout=90)
        require(len(p.stdout) <= 1_000_000 and len(p.stderr) <= 1_000_000, "oversized output")
        (state / (mode + ".stdout")).write_text(p.stdout, encoding="utf-8")
        (state / (mode + ".stderr")).write_text(p.stderr, encoding="utf-8")
        require(p.returncode == exit_code, f"{variant}/{mode}: exit {p.returncode}, expected {exit_code}")
        if expected_state is None:
            require(not p.stdout.strip(), f"{variant}/{mode}: unexpected completed output")
            observed[mode] = {"exit": exit_code}
        else:
            actual = json.loads(p.stdout)
            expected = {"state": expected_state, "next": next_nodes, "interrupts": interrupts}
            require(actual == expected, f"{variant}/{mode}: unexpected result {actual!r}")
            observed[mode] = {"exit": exit_code, "output": actual}
        print(variant, mode, observed[mode], flush=True)
    counts = {}
    for line in (state / "events.jsonl").read_text(encoding="utf-8").splitlines():
        key, name = json.loads(line)
        counts.setdefault(key, Counter())[name] += 1
    require(counts == EVENTS, f"{variant}: duplicate or missing node execution {counts!r}")
    require((state / "workflow.sqlite").stat().st_size > 0, "persistent checkpoint missing")
    return observed


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--inputs", required=True, type=Path)
    ap.add_argument("--reviews", required=True, type=Path)
    ap.add_argument("--owner-authorization", type=Path)
    ap.add_argument("--execute", action="store_true")
    ap.add_argument("--output", type=Path)
    args = ap.parse_args()
    raw = args.reviews.read_bytes()
    packet = json.loads(raw)
    if args.execute:
        # Refuse before any provisioning or application execution.
        require(args.owner_authorization is not None, "explicit owner authorization required")
        auth, _ = read_owner_authorization(args.owner_authorization, raw)
        require(auth["cache_sha256"] == {CASE: packet["snapshot_sha256"]},
                "owner attestation does not cover exact comparison snapshots")
        require(packet["execution_review_status"] == "reviewed_restricted_development",
                "artifact review not cleared for restricted development execution")
        require(args.output is not None and not args.output.exists(), "fresh output directory required")
    paths = inputs(args.inputs.resolve(), packet)
    if not args.execute:
        print(json.dumps({"status": "artifact_preflight_passed", "behavior_verified": False,
                          "execution_authorized": False, "review_sha256": hashlib.sha256(raw).hexdigest()}))
        return
    args.output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="langgraph-parity-", dir=args.output.resolve()) as tmp:
        root = Path(tmp)
        snapshots = {k: root / k for k in paths}
        for key, path in paths.items():
            require(cache_digest(path, snapshot=snapshots[key]) == packet["snapshot_sha256"][key],
                    "artifact changed during snapshot")
        work = root / "test"
        work.mkdir()
        worker = work / WORKER.name
        worker.write_bytes(WORKER.read_bytes())
        require(sha(worker) == packet["workload_sha256"], "workload changed during staging")
        spec = importlib.util.spec_from_file_location("provisioner", PROVISIONER)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        provisioned = module.provision("python", packet["pins"], snapshots["wheelhouse"],
                                       packet["base_image"])
        resolved = {x["name"].lower().replace("_", "-"): x["sha256"]
                    for x in provisioned["resolution"]["packages"]}
        require(resolved == packet["wheel_sha256"], "runtime dependency identity changed")
        image = provisioned["runtime_image_id"]
        (args.output / "provisioning.json").write_text(json.dumps(provisioned, indent=2), encoding="utf-8")
        observations = {v: compare_variant(v, snapshots[v], image, work, args.output.resolve())
                        for v in ("upstream", "extracted")}
        require(observations["upstream"] == observations["extracted"], "behavioral parity mismatch")
        (args.output / "result.json").write_text(json.dumps({
            "status": "development_parity_passed", "observations": observations,
            "runtime_image": image, "independent_release_certified": False,
            "unfamiliar_source_acceptance_credit": 0,
        }, indent=2), encoding="utf-8")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, RuntimeError, subprocess.TimeoutExpired) as exc:
        raise SystemExit("LangGraph parity refused/failed: " + str(exc))
