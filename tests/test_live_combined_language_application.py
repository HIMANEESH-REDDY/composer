"""Language-tooling acceptance: inferred Rust APIs, generated transport and
semantic adapter, model-inferred persistent operations, independent oracle.
Uses previously reviewed public crate pins; no handwritten Rust bridge.
"""
import json
import os
from pathlib import Path
import queue
import sqlite3
import subprocess
import sys
import tempfile
import threading
import urllib.request
from contextlib import closing
from test_live_combined_archive_application import execute
from test_pinned_public_multifile import CACHE, run
from test_contract_driven_public import candidate
from test_contract_driven_multicapability_public import snapshot
from compile_reviewed_transport import compile_transport, encode_record
from run_reviewed_rust_batch import run_reviewed_rust

def main():
    batch, fields, cli = [Path(x).resolve(strict=True) for x in sys.argv[1:4]]
    model=sys.argv[4]
    with tempfile.TemporaryDirectory(prefix="composer-language-tooling-") as tmp:
        root=Path(tmp); target=root/"target"; stage=root/"private"; stage.mkdir()
        (target/"src").mkdir(parents=True); (target/"tests").mkdir()
        (target/"Cargo.toml").write_text('[package]\nname="identifier_audit"\nversion="0.1.0"\nedition="2024"\n',encoding="utf-8")
        (target/"src/lib.rs").write_text("// Composer supplies reviewed functions.\n",encoding="utf-8")
        (target/"tests/distance.rs").write_text('''use identifier_audit::edit_distance;
#[test] fn oracle(){assert_eq!(edit_distance("kitten","sitting"),3);assert_eq!(edit_distance("","abc"),3);assert_eq!(edit_distance("abc","abc"),0);}
''',encoding="utf-8")
        (target/"tests/identifier.rs").write_text('''use identifier_audit::identifier_start;
#[test] fn oracle(){assert!(identifier_start('A'));assert!(identifier_start('λ'));assert!(!identifier_start('_'));assert!(!identifier_start('7'));assert!(!identifier_start(' '));}
''',encoding="utf-8")
        inventory={"schema_version":2,"archive_sha256":{
          "strsim@0.11.1":"7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f",
          "unicode-ident@1.0.27":"a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563"},
          "approved_sources":[candidate("strsim","0.11.1",s,"https://github.com/rapidfuzz/strsim-rs","76c5a900e6e12cfc605eee5ab6e36300384c8682") for s in ("levenshtein","damerau_levenshtein","hamming")]+[candidate("unicode-ident","1.0.27",s,"https://github.com/dtolnay/unicode-ident","c1ac3afb721f3cea6527bc2255340a04d0de3ca0") for s in ("is_xid_start","is_xid_continue")]}
        inv=root/"inventory.json"; inv.write_text(json.dumps(inventory),encoding="utf-8")
        rust=stage/"rust"; request=root/"request.json"
        request.write_text(json.dumps(dict(requirement="Build a Rust text analysis library. Expose edit_distance, which takes two borrowed UTF-8 strings and computes standard Levenshtein edit distance as a platform-sized unsigned integer. Expose identifier_start, which checks whether a Unicode character may start a programming-language identifier according to Unicode XID_Start and returns a boolean.",contracts={"edit_distance":"tests/distance.rs","identifier_start":"tests/identifier.rs"},target=str(target),output=str(rust),inventory=str(inv),registry_cache=str(CACHE),license_reviewed=True)),encoding="utf-8")
        before=snapshot(target)
        print("LANGUAGE PHASE 1: interfaces and upstream discovery",flush=True)
        batch_report=json.loads(execute(batch,model,request,timeout=900))
        assert snapshot(target)==before
        proof=json.loads((rust/"composer-contract-batch-evidence.json").read_text(encoding="utf-8"))
        assert proof["completed"] and proof["integrations_verified"]==2
        assert not (rust/"src/main.rs").exists()
        (rust/"src/main.rs").write_text(compile_transport("identifier_audit",proof,{"edit_distance":{"field":"distance"},"identifier_start":{"field":"valid_start"}}),encoding="utf-8")
        print("LANGUAGE PHASE 2: generated transport",flush=True)
        examples=[("kitten","sitting","A",3,True),("abc","abc","7",0,False),("","abc","λ",3,True)]
        image=run("docker","image","inspect","rust:1.99-slim","--format","{{.Id}}").stdout.strip()
        records=[encode_record([v for step in proof["steps"] for v in {"edit_distance":e[:2],"identifier_start":e[2:3]}[step["alias"]]]) for e in examples]
        rows=run_reviewed_rust(rust,CACHE,inventory,records,image)
        expected=[{"distance":e[3],"valid_start":e[4]} for e in examples]
        assert [json.dumps(r,sort_keys=True) for r in rows]==[json.dumps(r,sort_keys=True) for r in expected]
        print("LANGUAGE PHASE 3: model-inferred adapter",flush=True)
        def field(name,kind,description):return dict(name=name,kind=kind,description=description)
        mapping=root/"fields.json"
        mapping.write_text(json.dumps(dict(source=[field("distance","integer","Minimum count of single-character insertions, deletions and substitutions (Levenshtein distance)"),field("valid_start","boolean","True if the character has the Unicode XID_Start property")],target=[field("allowed","boolean","Whether the character has Unicode XID_Start property"),field("edits","integer","Levenshtein distance: minimum count of single-character insertions, deletions and substitutions")])),encoding="utf-8")
        adapter=json.loads(execute(fields,model,mapping,"--emit-adapter"))
        assert adapter["execution_authorized"] is False and adapter["independently_verified"] is False
        (stage/"adapter.py").write_text(adapter["source"],encoding="utf-8")
        adapted=[]
        for row,e in zip(rows,examples):
            p=subprocess.run([sys.executable,str(stage/"adapter.py")],input=json.dumps(row),capture_output=True,text=True,timeout=10,check=True)
            v=json.loads(p.stdout)
            assert json.dumps(v,sort_keys=True)==json.dumps({"edits":e[3],"allowed":e[4]},sort_keys=True)
            adapted.append(v)
        print("LANGUAGE PHASE 4: generated business operations",flush=True)
        initial=root/"initial.json"; initial.write_text(json.dumps({"total_edits":0,"last_allowed":False}),encoding="utf-8")
        draft_path=root/"draft.json"
        requirement=("Build a language tooling audit application tracking integer total_edits and boolean last_allowed. "
          "Operation record_edits accepts integer edits, increases total_edits by edits and returns the new total_edits. "
          "Operation record_allowed accepts boolean allowed, sets last_allowed to allowed and returns allowed. "
          "Operation read_edits has no arguments, does not change total_edits, and returns total_edits. "
          "Operation read_allowed has no arguments, does not change last_allowed, and returns last_allowed.")
        execute(cli,"draft-inferred-fullstack",requirement,"--initial",initial,"--output",draft_path,"--provider","ollama","--model",model)
        draft=json.loads(draft_path.read_text(encoding="utf-8"))["draft"]
        assert draft["execution_authorized"] is False and draft["independently_verified"] is False
        assert set(draft["files"])=={"server.py","client.mts","schema.sql","schema.json","openapi.json"}|{f"component_{i}.py" for i in range(4)}
        app=stage/"app";app.mkdir()
        for name,source in draft["files"].items():(app/name).write_text(source,encoding="utf-8")
        db=root/"state.sqlite"
        def start():
            child=subprocess.Popen([sys.executable,str(app/"server.py"),"--database",str(db)],cwd=app,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
            q=queue.Queue();threading.Thread(target=lambda:q.put(child.stdout.readline()),daemon=True).start()
            try:
                port=int(q.get(timeout=15)); assert 1<=port<=65535;return child,port
            except BaseException:
                child.kill();child.wait();child.stdout.close();child.stderr.close();raise
        def stop(child):
            child.terminate();child.wait(timeout=10);child.stdout.close();child.stderr.close()
        def post(port,op,data,expected):
            req=urllib.request.Request(f"http://127.0.0.1:{port}/api/{op}",data=json.dumps(data).encode(),headers={"Content-Type":"application/json"})
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req,timeout=5) as resp:
                observed=json.load(resp);assert json.dumps(observed,sort_keys=True)==json.dumps(expected,sort_keys=True),(op,observed,expected)
        total=0; last=False
        child,port=start()
        try:
            for row,e in zip(adapted,examples):
                total+=e[3]
                post(port,"record_edits",{"edits":row["edits"]},{"total_edits":total,"last_allowed":last,"result":total})
                last=e[4]
                post(port,"record_allowed",{"allowed":row["allowed"]},{"total_edits":total,"last_allowed":last,"result":last})
        finally:stop(child)
        child,port=start()
        try:
            post(port,"read_edits",{},{"total_edits":total,"last_allowed":last,"result":total})
            post(port,"read_allowed",{},{"total_edits":total,"last_allowed":last,"result":last})
        finally:stop(child)
        with closing(sqlite3.connect(db)) as conn:
            assert conn.execute("SELECT total_edits,last_allowed FROM application_state").fetchall()==[(6,1)]
        evidence=dict(domain="language_tooling",upstream_libraries=[s["verification"]["package"] for s in proof["steps"]],upstream_contracts=2,runtime_records=3,adapter_records=3,http_checks=8,persistence=True,generated_transport=True,inferred_interfaces=True,original_preserved=True,published=True)
        (stage/"combined-evidence.json").write_text(json.dumps(evidence),encoding="utf-8")
        os.rename(stage,root/"published")
        print(json.dumps(evidence),flush=True)
if __name__=="__main__":main()
