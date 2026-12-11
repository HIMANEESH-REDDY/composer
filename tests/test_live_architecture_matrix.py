"""Independent architecture acceptance across multiple unfamiliar product domains.

Usage: python tests/test_live_architecture_matrix.py BINARY MODEL
The model receives only the natural-language request, not the oracle.
A passed plan is not evidence of application execution.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile

CASES = [
    ("parcel", "Build a parcel tracking application with a parcel registry, a tracking service, and a delivery notification service; tracking depends on the registry; notifications depend on tracking.",
     ("registry", "tracking", "notification"), (("tracking", "registry"), ("notification", "tracking"))),
    ("museum", "Build a museum collections application with an artifact catalog, a conservation service, and an exhibition scheduler; conservation depends on the catalog; the scheduler depends on conservation.",
     ("catalog", "conservation", "scheduler"), (("conservation", "catalog"), ("scheduler", "conservation"))),
    ("water", "Build a water monitoring application with a sensor registry, a readings service, and an alert service; readings depend on the registry; alerts depend on readings.",
     ("registry", "reading", "alert"), (("reading", "registry"), ("alert", "reading"))),
]

def check(binary, model, case):
    name, requirement, expected, edges = case
    with tempfile.TemporaryDirectory(prefix="composer-architecture-matrix-") as tmp:
        output = Path(tmp) / "plan.json"
        p = subprocess.run([str(binary), "compose-inferred", requirement, "--provider", "ollama",
                            "--model", model, "--output", str(output)],
                           capture_output=True, text=True, timeout=300)
        if p.returncode:
            raise RuntimeError(p.stderr.strip())
        plan = json.loads(output.read_text(encoding="utf-8"))
        nodes = plan["intent"]["capabilities"]
        resolved = {}
        for term in expected:
            matches = [n for n in nodes if term in n["id"]]
            assert len(matches) == 1, (term, [n["id"] for n in nodes])
            resolved[term] = matches[0]
        for source, target in edges:
            assert resolved[target]["id"] in resolved[source]["depends_on"], (source,target,nodes)
        assert plan["execution"] is None
        assert plan["unresolved_decisions"]
        return {"case":name,"passed":True,"nodes":[n["id"] for n in nodes],
                "unresolved":len(plan["unresolved_decisions"])}

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary",type=Path)
    parser.add_argument("model")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    passed = 0
    for case in CASES:
        try:
            result = check(binary,args.model,case)
            passed += 1
        except Exception as exc:
            result = {"case":case[0],"passed":False,"error":str(exc)}
        print(json.dumps(result),flush=True)
    print(json.dumps({"model":args.model,"passed":passed,"total":len(CASES)}),flush=True)
    return int(passed != len(CASES))

if __name__ == "__main__":
    raise SystemExit(main())
