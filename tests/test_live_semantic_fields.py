"""Local-model field mapping acceptance with independent expectations.
Run: python tests/test_live_semantic_fields.py target/debug/composer-infer-fields.exe qwen3.5:0.8b
"""
import json, pathlib, subprocess, sys, tempfile

def field(name, kind, description):
    return dict(name=name, kind=kind, description=description)

CASES = [
    ("warehouse", [
        field("available", "integer", "Number of units currently in stock"),
        field("threshold", "integer", "Minimum stock level triggering replenishment"),
        field("sku", "text", "Unique product stock keeping identifier"),
    ], [
        field("product_code", "text", "Stock keeping unit identifier of product"),
        field("reorder_point", "integer", "Stock quantity below which replenishment is needed"),
        field("on_hand", "integer", "Number of units in inventory"),
    ], {"available":"on_hand","threshold":"reorder_point","sku":"product_code"}),
    ("telemetry", [
        field("elapsed", "integer", "Duration in milliseconds"),
        field("attempts", "integer", "Number of attempts made"),
        field("success", "boolean", "Whether operation succeeded"),
    ], [
        field("ok", "boolean", "Operation completed successfully"),
        field("tries", "integer", "Count of operation attempts"),
        field("latency_ms", "integer", "Elapsed time in milliseconds"),
    ], {"elapsed":"latency_ms","attempts":"tries","success":"ok"}),
    ("language_tooling", [
        field("distance", "integer", "Minimum count of single-character insertions, deletions and substitutions (Levenshtein distance)"),
        field("valid_start", "boolean", "True if the character has the Unicode XID_Start property"),
    ], [
        field("allowed", "boolean", "Whether the character has Unicode XID_Start property"),
        field("edits", "integer", "Levenshtein distance: minimum count of single-character insertions, deletions and substitutions"),
    ], {"distance":"edits","valid_start":"allowed"}),
    ("incompatible", [
        field("distance", "integer", "Distance in meters"),
    ], [
        field("distance_cm", "integer", "Distance in centimeters"),
    ], None),
]

def main():
    binary=pathlib.Path(sys.argv[1]).resolve()
    model=sys.argv[2]
    passed=0
    with tempfile.TemporaryDirectory(prefix="composer-field-acceptance-") as tmp:
        for name, source, target, expected in CASES:
            path=pathlib.Path(tmp)/"request.json"
            path.write_text(json.dumps(dict(source=source,target=target)),encoding="utf-8")
            try:
                p=subprocess.run([str(binary),model,str(path)],capture_output=True,text=True,timeout=180)
                if p.returncode:
                    ok=expected is None and ("model declined semantic mapping" in p.stderr or "no complete type-and-unit-compatible mapping" in p.stderr)
                    detail=p.stderr.strip()[-500:]
                else:
                    result=json.loads(p.stdout)
                    actual={x["source"]:x["target"] for x in result["fields"]}
                    ok=actual==expected and not result["independently_verified"] and not result["execution_authorized"]
                    detail=actual
            except (subprocess.TimeoutExpired, ValueError) as e:
                ok=False
                detail=str(e)
            passed+=int(ok)
            print(json.dumps(dict(case=name,passed=ok,detail=detail)),flush=True)
    print(f"SEMANTIC ACCEPTANCE {passed}/{len(CASES)}",flush=True)
    if passed!=len(CASES): raise SystemExit(1)

if __name__=="__main__": main()
