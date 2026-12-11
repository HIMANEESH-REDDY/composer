"""Live registry-to-contract scheduler negative control. No upstream code executed."""
import json, os, pathlib, subprocess, tempfile, time
exe = pathlib.Path("target/debug/composer.exe").resolve()
root = pathlib.Path(tempfile.mkdtemp(prefix="composer-linked-live-"))
target = root / "target"
(target / "src").mkdir(parents=True)
(target / "tests").mkdir()
(target / "Cargo.toml").write_text('[package]\nname = "linked_fixture"\nversion = "0.1.0"\nedition = "2024"\n', encoding="utf-8")
(target / "src/lib.rs").write_text("", encoding="utf-8")
(target / "tests/contract.rs").write_text('use linked_fixture::ported_jaro;\n#[test] fn behavior() { assert_eq!(ported_jaro("a", "a"), 1.0); }\n', encoding="utf-8")
before = {str(p.relative_to(target)): p.read_bytes() for p in target.rglob("*") if p.is_file()}
# Deliberately unrelated reviewed-inventory fixture. It must never be executed.
inventory = root / "inventory.json"
inventory.write_text(json.dumps({"schema_version":2,"approved_sources":[{"package":"unrelated-fixture","version_requirement":"1.2.3","public_symbol":"jaro","upstream_repository":"https://github.com/example/unrelated-fixture","upstream_commit":"a"*40}],"archive_sha256":{"unrelated-fixture@1.2.3":"a"*64}}))
plan_path = root / "plan.json"
subprocess.run([exe, "architect", "Build a local Rust fuzzy title comparator", "--output", plan_path], check=True)
plan = json.loads(plan_path.read_text(encoding="utf-8"))
source = next(d for d in plan["decisions"] if d["id"] == "product-contract-boundary")
verifier = next(d for d in plan["decisions"] if d["subsystem"] == source["subsystem"] and d["category"] == "verification")
source["dependencies"] = []
verifier["dependencies"] = [source["id"]]
plan["decisions"] = [source, verifier]
plan["execution_waves"] = [{"index":0,"decision_ids":[source["id"]]},{"index":1,"decision_ids":[verifier["id"]]}]
plan["summary"]["decision_count"] = 2
plan["summary"]["execution_wave_count"] = 2
plan["summary"]["high_or_critical_risk_decisions"] = sum(d["risk"] in ("high","critical") for d in plan["decisions"])
plan["risk_register"] = []
plan_path.write_text(json.dumps(plan), encoding="utf-8")
registry = pathlib.Path(os.environ["USERPROFILE"]) / ".cargo" / "registry"
output = root / "verified"
bindings = {"schema_version":1,"rules":[
    {"selector":{"decision_id":source["id"]},"binding":{"engine":"discover_external_rust","query":"strsim","function_name":"jaro","registry_cache":str(registry),"api_kind":"scalar"}},
    {"selector":{"decision_id":verifier["id"]},"binding":{"engine":"contract_driven_rust","discovery_decision_id":source["id"],"query":"strsim","inventory":str(inventory),"target":str(target),"output":str(output),"target_alias":"ported_jaro","contract_test":"tests/contract.rs","registry_cache":str(registry),"api_kind":"scalar","strict_closure":True,"license_reviewed":True}}
]}
binding_path = root / "bindings.json"
binding_path.write_text(json.dumps(bindings))
ledger_path = root / "ledger.json"
start = time.monotonic()
p = subprocess.run([exe,"execute-architecture","--plan",plan_path,"--bindings",binding_path,"--output",ledger_path],capture_output=True,text=True,timeout=180)
print(p.stdout,p.stderr,"exit=",p.returncode,"elapsed=",round(time.monotonic()-start,2),flush=True)
assert ledger_path.is_file(), p.stderr
assert p.returncode != 0, 'failed execution must return nonzero'
ledger = json.loads(ledger_path.read_text())
print(json.dumps({"summary":ledger["summary"],"records":ledger["records"],"repair":bool(ledger["repair"]),"candidate_count":len(ledger["evidence"][0]["payload"]["candidates"]),"ledger":str(ledger_path)},indent=2),flush=True)
assert ledger["summary"]["engine_executions"] == 2
assert ledger["summary"]["executed"] == 1 and ledger["summary"]["failed"] == 1
assert ledger["summary"]["verified"] == 0 and not ledger["summary"]["verification_complete"]
assert ledger["repair"] is not None and not output.exists()
assert {str(p.relative_to(target)): p.read_bytes() for p in target.rglob("*") if p.is_file()} == before
assert len(ledger["evidence"][0]["payload"]["candidates"]) > 0
print("PASS: real discovery reached linked contract; unreviewed candidates denied; original unchanged; no publication",flush=True)
