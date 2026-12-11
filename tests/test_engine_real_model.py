"""Real-model bounded application acceptance. No component mappings or oracle in model input."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import urllib.request

MODEL = "qwen2.5:3b-instruct"
DIGEST = "357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b"
REQUIREMENT = (
    "Build a small parcel collection counter with integer waiting. "
    "Operation receive_parcels accepts integer amount, increases waiting by amount and returns the new waiting count. "
    "Operation read_waiting has no arguments, does not change waiting, and returns waiting."
)
INITIAL = {"waiting": 4}
ORACLE = {
    "cases": [
        {"path": "/api/read_waiting", "request": {}, "status": 200,
         "response": {"waiting": 4, "result": 4}},
        {"path": "/api/receive_parcels", "request": {"amount": 7}, "status": 200,
         "response": {"waiting": 11, "result": 11}},
        {"path": "/api/receive_parcels", "request": {"amount": True}, "status": 400,
         "response": {"error": "operation rejected"}},
        {"path": "/api/receive_parcels", "request": {"amount": 3}, "status": 200,
         "response": {"waiting": 14, "result": 14}},
    ],
    "restart_cases": [
        {"path": "/api/read_waiting", "request": {}, "status": 200,
         "response": {"waiting": 14, "result": 14}}
    ],
    "expected_state": {"waiting": 14},
}

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def main():
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open("http://127.0.0.1:11434/api/tags", timeout=10) as response:
        tags = json.load(response)["models"]
    assert any(m["name"] == MODEL and m["digest"] == DIGEST for m in tags), "model pin mismatch"
    print("PASS exact model manifest:", DIGEST, flush=True)
    with tempfile.TemporaryDirectory(prefix="composer-real-model-") as temp:
        root = Path(temp)
        req, oracle, initial = (root / p for p in ("requirement.txt", "oracle.json", "initial.json"))
        req.write_text(REQUIREMENT, encoding="utf-8")
        oracle.write_text(json.dumps(ORACLE), encoding="utf-8")
        initial.write_text(json.dumps(INITIAL), encoding="utf-8")
        dest = root / "application"
        args = ["composer-construct", "scalar", MODEL, str(req), str(oracle), str(dest), str(initial)]
        result = subprocess.run(args, capture_output=True, text=True, timeout=900)
        if result.returncode != 0:
            assert not dest.exists(), "invalid application was published"
            print(result.stderr, file=sys.stderr)
            raise RuntimeError("real-model construction failed closed")
        proof = json.loads(result.stdout)
        assert proof["published"] is True and proof["application_bundle_verified"] is True
        assert proof["whole_architecture_verified"] is False
        assert proof["architecture_decisions_verified"] == 0
        assert proof["independent_acceptance_sha256"]
        evidence_file = dest / "composer-construction-evidence.json"
        assert json.loads(evidence_file.read_text(encoding="utf-8")) == proof
        runtime = proof["runtime"]["runtime"]
        assert runtime == {"http_cases": 5, "all_operations_exercised": True,
                           "database_verified": True, "restart_verified": True}
        for name, digest in proof["runtime"]["source_sha256"].items():
            assert sha(dest / "scalar-application" / name) == digest
        before = {str(p.relative_to(dest)): sha(p) for p in dest.rglob("*") if p.is_file()}
        repeated = subprocess.run(args, capture_output=True, text=True, timeout=10)
        assert repeated.returncode != 0 and "destination already exists" in repeated.stderr
        assert {str(p.relative_to(dest)): sha(p) for p in dest.rglob("*") if p.is_file()} == before
        print("PASS real-model scalar construction, 5 HTTP cases, SQLite state, restart, no-replacement publication")
        print("NOT verified: arbitrary architecture, autonomous upstream integration, deployment")

if __name__ == "__main__":
    main()
