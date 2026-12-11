"""Two coordinated Rust capabilities; live linked recovery and atomic rollback."""
import json, os, pathlib, subprocess, tempfile, time
EXE = pathlib.Path("target/debug/composer.exe").resolve()
REG = pathlib.Path(os.environ["USERPROFILE"]) / ".cargo" / "registry"
PIN = "7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f"
def main():
    root = pathlib.Path(tempfile.mkdtemp(prefix="composer-coordinated-"))
    print("Evidence:", root, flush=True)
    inventory = root / "inventory.json"
    inventory.write_text(json.dumps({"schema_version":2,"approved_sources":[
        {"package":"strsim","version_requirement":"0.11.1","public_symbol":symbol,
         "upstream_repository":"https://github.com/rapidfuzz/strsim-rs",
         "upstream_commit":"76c5a900e6e12cfc605eee5ab6e36300384c8682"}
        for symbol in ("jaro_winkler","jaro","levenshtein")],
        "archive_sha256":{"strsim@0.11.1":PIN}}))
    planfile=root/"architecture.json"
    subprocess.run([EXE,"architect","Build a Rust recipe title matching application","--output",planfile],check=True)
    plan=json.loads(planfile.read_text())
    first=next(d for d in plan["decisions"] if d["id"]=="product-contract-boundary")
    second=next(d for d in plan["decisions"] if d["id"]=="product-contract-state")
    verifier=next(d for d in plan["decisions"] if d["id"]=="product-contract-acceptance")
    first["dependencies"]=[]
    second["dependencies"]=[]
    verifier["dependencies"]=[first["id"],second["id"]]
    plan["decisions"]=[first,second,verifier]
    plan["execution_waves"]=[{"index":0,"decision_ids":[first["id"],second["id"]]},{"index":1,"decision_ids":[verifier["id"]]}]
    plan["summary"].update(decision_count=3,execution_wave_count=2,high_or_critical_risk_decisions=sum(d["risk"] in ("high","critical") for d in plan["decisions"]))
    plan["risk_register"]=[]
    planfile.write_text(json.dumps(plan))
    batch=root/"batch.json"
    batch.write_text(json.dumps([
        {"query":"strsim","target_alias":"similarity","target_signature":None,"contract_test":"tests/similarity.rs","api_kind":"scalar"},
        {"query":"strsim","target_alias":"distance","target_signature":None,"contract_test":"tests/combined.rs","api_kind":"scalar"}]))
    def run_case(name, bad):
        target=root/("target-"+name); output=root/("published-"+name)
        (target/"src").mkdir(parents=True);(target/"tests").mkdir()
        (target/"Cargo.toml").write_text('[package]\nname="title_match"\nversion="0.1.0"\nedition="2024"\n')
        (target/"src/lib.rs").write_text("")
        (target/"tests/similarity.rs").write_text('''use title_match::similarity;
#[test] fn similarity_oracle() {
    assert_eq!(similarity("abc","abc"),1.0);
    assert_eq!(similarity("abc","xyz"),0.0);
    assert!((similarity("MARTHA","MARHTA") - 17.0/18.0).abs() < 1e-12);
}
''')
        (target/"tests/combined.rs").write_text('''use title_match::{similarity,distance};
#[test] fn coordinated_title_match() {
    let a = "tomato soup";
    let b = "tomato soups";
    assert!(similarity(a,b) > 0.9);
    assert_eq!(distance(a,b), EXPECTED);
    assert_eq!(distance(a,a),0);
    assert!(similarity(a,"xyz") < 0.5);
}
'''.replace("EXPECTED","99" if bad else "1"))
        def snapshot():
            return {str(p.relative_to(target)):p.read_bytes() for p in target.rglob("*") if p.is_file()}
        before=snapshot()
        bindings={"schema_version":1,"rules":[
            {"selector":{"decision_id":d["id"]},"binding":{"engine":"discover_external_rust","query":"strsim","function_name":func,"registry_cache":str(REG),"api_kind":"scalar"}}
            for d,func in [(first,"jaro_winkler"),(second,"levenshtein")]]+
            [{"selector":{"decision_id":verifier["id"]},"binding":{"engine":"contract_batch_rust","discovery_decision_ids":[first["id"],second["id"]],"target":str(target),"output":str(output),"plan":str(batch),"inventory":str(inventory),"registry_cache":str(REG),"license_reviewed":True}}]}
        bindingfile=root/("bindings-"+name+".json");bindingfile.write_text(json.dumps(bindings))
        ledgerfile=root/("ledger-"+name+".json")
        start=time.monotonic()
        p=subprocess.run([EXE,"execute-architecture","--plan",planfile,"--bindings",bindingfile,"--output",ledgerfile],capture_output=True,text=True,timeout=300)
        print(name,p.stdout,p.stderr,"elapsed",round(time.monotonic()-start,2),flush=True)
        ledger=json.loads(ledgerfile.read_text())
        print(json.dumps(ledger["summary"]),flush=True)
        assert snapshot()==before
        assert not list(root.glob(".composer-contract-batch-*.tmp"))
        if bad:
            assert p.returncode != 0 and not output.exists()
            assert ledger["summary"]["verified"]==0
            failure=next(r["failure"] for r in ledger["records"] if r["status"]=="failed")
            assert "batch step 2 failed" in failure and "behavioral_failure" in failure,failure
            print("PASS late behavioral failure rolled back entire batch",flush=True)
        else:
            assert p.returncode==0 and output.is_dir()
            assert ledger["summary"]["verification_complete"]
            ev=next(e["payload"] for e in ledger["evidence"] if e["engine"]=="contract_batch_rust")
            assert ev["integrations_verified"]==2
            assert len(ev["linked_discoveries"])==2
            assert ev["steps"][0]["report"]["integration"]["attempts"][0]["status"]=="rejected"
            assert ev["steps"][0]["report"]["integration"]["selected_symbol"]=="jaro"
            assert ev["steps"][1]["report"]["integration"]["selected_symbol"]=="levenshtein"
            assert "similarity_oracle ... ok" in ev["steps"][1]["verification"]["log_tail"]
            assert "coordinated_title_match ... ok" in ev["steps"][1]["verification"]["log_tail"]
            for f in ("tests/similarity.rs","tests/combined.rs"):
                assert (output/f).read_bytes()==(target/f).read_bytes()
            print("PASS two recovered coordinated capabilities and accumulated contracts",flush=True)
    run_case("positive",False)
    run_case("rollback",True)

if __name__=="__main__":
    main()
