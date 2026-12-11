"""Live linked recovery acceptance, using real pinned strsim and an independent contract."""
import json
import os
import pathlib
import subprocess
import tempfile
import time

def main():
    exe = pathlib.Path("target/debug/composer.exe").resolve()
    root = pathlib.Path(tempfile.mkdtemp(prefix="composer-linked-recovery-"))
    target = root / "target"
    (target / "src").mkdir(parents=True)
    (target / "tests").mkdir()
    (target / "Cargo.toml").write_text('[package]\nname = "linked_fixture"\nversion = "0.1.0"\nedition = "2024"\n', encoding="utf-8")
    (target / "src/lib.rs").write_text("", encoding="utf-8")
    (target / "tests/contract.rs").write_text('''use linked_fixture::ported_jaro;
#[test]
fn independent_jaro_behavior() {
    assert!((ported_jaro("", "") - 1.0).abs() < 1e-12);
    assert!((ported_jaro("same", "same") - 1.0).abs() < 1e-12);
    assert!(ported_jaro("abc", "xyz").abs() < 1e-12);
    assert!((ported_jaro("MARTHA", "MARHTA") - 17.0 / 18.0).abs() < 1e-12);
}
''', encoding="utf-8")
    def snapshot():
        return {str(p.relative_to(target)): p.read_bytes() for p in target.rglob("*") if p.is_file()}
    before = snapshot()
    registry = pathlib.Path(os.environ["USERPROFILE"]) / ".cargo" / "registry"
    # Reviewed API pair from the MIT-licensed cached strsim 0.11.1 release.
    # Release commit is the archive's VCS metadata, not authenticated correspondence.
    inventory = root / "inventory.json"
    inventory.write_text(json.dumps({
        "schema_version": 2,
        "approved_sources": [{"package": "strsim", "version_requirement": "0.11.1",
            "public_symbol": symbol, "upstream_repository": "https://github.com/rapidfuzz/strsim-rs",
            "upstream_commit": "76c5a900e6e12cfc605eee5ab6e36300384c8682"}
            for symbol in ("jaro_winkler", "jaro")],
        "archive_sha256": {"strsim@0.11.1": "7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f"}
    }), encoding="utf-8")
    plan_path = root / "plan.json"
    subprocess.run([exe, "architect", "Build a local Rust fuzzy title comparator", "--output", plan_path], check=True)
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    source = next(d for d in plan["decisions"] if d["id"] == "product-contract-boundary")
    verifier = next(d for d in plan["decisions"] if d["subsystem"] == source["subsystem"] and d["category"] == "verification")
    source["dependencies"] = []
    verifier["dependencies"] = [source["id"]]
    plan["decisions"] = [source, verifier]
    plan["execution_waves"] = [{"index": 0, "decision_ids": [source["id"]]}, {"index": 1, "decision_ids": [verifier["id"]]}]
    plan["summary"].update(decision_count=2, execution_wave_count=2, high_or_critical_risk_decisions=sum(d["risk"] in ("high","critical") for d in plan["decisions"]))
    plan["risk_register"] = []
    plan_path.write_text(json.dumps(plan), encoding="utf-8")
    output = root / "verified"
    bindings = {"schema_version":1,"rules":[
        {"selector":{"decision_id":source["id"]},"binding":{"engine":"discover_external_rust","query":"strsim","function_name":"jaro_winkler","registry_cache":str(registry),"api_kind":"scalar"}},
        {"selector":{"decision_id":verifier["id"]},"binding":{"engine":"contract_driven_rust","discovery_decision_id":source["id"],"query":"strsim","inventory":str(inventory),"target":str(target),"output":str(output),"target_alias":"ported_jaro","contract_test":"tests/contract.rs","registry_cache":str(registry),"api_kind":"scalar","strict_closure":True,"license_reviewed":True}}
    ]}
    binding_path = root / "bindings.json"
    binding_path.write_text(json.dumps(bindings), encoding="utf-8")
    ledger_path = root / "ledger.json"
    print("Evidence directory:", root, flush=True)
    start = time.monotonic()
    p = subprocess.run([exe,"execute-architecture","--plan",plan_path,"--bindings",binding_path,"--output",ledger_path],capture_output=True,text=True,timeout=300)
    print(p.stdout,p.stderr,"exit=",p.returncode,"elapsed=",round(time.monotonic()-start,2),flush=True)
    assert ledger_path.is_file(), p.stderr
    ledger = json.loads(ledger_path.read_text())
    print(json.dumps(ledger["summary"]), flush=True)
    print(json.dumps(ledger["records"], indent=2), flush=True)
    assert snapshot() == before, "original target modified"
    assert p.returncode == 0, "linked contract did not pass"
    assert ledger["summary"]["engine_executions"] == 2
    assert ledger["summary"]["executed"] == 1 and ledger["summary"]["verified"] == 1
    assert ledger["summary"]["verification_complete"]
    evidence = next(e for e in ledger["evidence"] if e["engine"] == "contract_driven_rust")["payload"]
    discovery = next(e for e in ledger["evidence"] if e["engine"] == "discover_external_rust")
    assert evidence["linked_discovery"]["payload_sha256"] == discovery["payload_sha256"]
    recovery = evidence["integration"]
    print(json.dumps(recovery, indent=2), flush=True)
    assert recovery["completed"] and recovery["tests_passed"] and recovery["original_target_unchanged"]
    assert recovery["selected_symbol"] == "jaro"
    assert len(recovery["attempts"]) == 2
    assert recovery["attempts"][0]["public_symbol"] == "jaro_winkler"
    assert recovery["attempts"][0]["status"] == "rejected"
    assert "test" in recovery["attempts"][0]["explanation"].lower(), "first rejection not established as test-related"
    assert recovery["attempts"][1]["status"] == "verified"
    assert output.is_dir()
    assert (output / "tests/contract.rs").read_bytes() == before["tests\\contract.rs"]
    proof = json.loads((output / "composer-recovery-evidence.json").read_text())
    assert proof["network_disabled"] is True and proof["tests_passed"] is True
    print("PASS linked discovery -> wrong API rejected -> correct API verified -> published; original unchanged", flush=True)

if __name__ == "__main__":
    main()
