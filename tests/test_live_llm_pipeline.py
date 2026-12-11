"""Live-model CLI integration: inferred four-stage graph, independent HTTP and deployment checks.

The candidate catalog defines reviewed implementations and independent service cases;
it does not supply architecture-to-candidate assignments or interservice field mappings.
This is not requirements-only upstream discovery or cloud deployment.
"""
import json
import pathlib
import subprocess
import sys
import tempfile

from test_live_unified_http import stage


def main():
    exe = pathlib.Path(sys.argv[1]).resolve(strict=True)
    model = sys.argv[2]
    with tempfile.TemporaryDirectory(prefix="composer-llm-pipeline-live-") as tmp:
        root = pathlib.Path(tmp)
        dest, deploy = root / "published", root / "deployment"
        request = {
            "mode": "http",
            "requirement": (
                "Build a counter application with a root counter, a left counter, "
                "a right counter, and a join counter. The left counter depends on "
                "the root counter. The right counter depends on the root counter. "
                "The join counter depends on the left counter. The join counter "
                "depends on the right counter. Use add_root with the entry amount, "
                "add_left and add_right with the root result, and add_join with left and right results."
            ),
            "catalog": [stage("join", 1000), stage("right", 100), stage("root", 2), stage("left", 10)],
            "acceptance": {"cases": [
                {"request": {"amount": 3}, "response": {"units": 1120, "result": 1120}},
                {"request": {"amount": 2}, "response": {"units": 1254, "result": 1254}},
            ]},
            "destination": str(dest),
            "deployment_root": str(deploy),
        }
        if len(sys.argv) > 3:
            request["repair_attempts"] = int(sys.argv[3])
        path = root / "request.json"
        path.write_text(json.dumps(request), encoding="utf-8")
        print("RUNNING", model, "independent HTTP + deployment", flush=True)
        out = subprocess.run([str(exe), "--model", model, "--request", str(path)],
                             capture_output=True, text=True, timeout=360)
        if out.returncode:
            print("FAIL", out.stderr[-4000:], out.stdout[-1500:], flush=True)
            print("bundle_exists", dest.exists(), "deployment_exists", deploy.exists(), flush=True)
            return 1
        payload = json.loads(out.stdout)
        proof, audit = payload["result"], payload["model_audit"]
        assert proof["runtime"]["live_interservice_integration_verified"] is True
        assert proof["runtime"]["http_pipeline"]["http_calls"] == 8
        assert proof["runtime"]["http_pipeline"]["max_wave_width"] == 2
        assert proof["deployment"]["deployment_verified"] is True
        assert proof["deployment"]["health"]["http_calls"] == 8
        assert proof["deployment"]["health"]["healthy_services"] == 4
        assert (deploy / "active.json").is_file()
        assert audit["model_attempts"]
        assert not audit["fallback_explicitly_configured"]
        assert all(a["transport_ok"] for a in audit["model_attempts"])
        print("PASS", json.dumps({"http": proof["runtime"]["http_pipeline"],
                                  "deployment": proof["deployment"],
                                  "model_calls": len(audit["model_attempts"])}), flush=True)
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
