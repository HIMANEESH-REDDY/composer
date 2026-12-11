"""One live application: selected Rust upstream APIs -> inferred adapter ->
generated Python business operations -> persistent SQLite state.

All outputs are private until the independent end-to-end checks pass.
Transport source is generated from verified interfaces; independent contracts are fixtures.
"""
import concurrent.futures
from contextlib import closing
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import urllib.request
import zlib
from test_pinned_public_multifile import CACHE, run
from test_contract_driven_public import candidate
from test_contract_driven_multicapability_public import snapshot
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"scripts"))
from run_reviewed_rust_batch import run_reviewed_rust
from compile_reviewed_transport import compile_transport, encode_record
from verified_record_flow import execute_flow

def execute(binary, *args, timeout=240):
    p=subprocess.run([str(binary),*map(str,args)],capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=timeout)
    if p.returncode: raise RuntimeError(p.stderr[-5000:]+"\n"+p.stdout[-1000:])
    return p.stdout

def main():
    batch,fields,cli=[Path(x).resolve(strict=True) for x in sys.argv[1:4]]
    discovery_model,logic_model=sys.argv[4:6]
    with tempfile.TemporaryDirectory(prefix="composer-combined-app-") as tmp:
        root=Path(tmp)
        stage=root/"private"
        stage.mkdir()
        target=root/"target"
        (target/"src").mkdir(parents=True)
        (target/"tests").mkdir()
        (target/"Cargo.toml").write_text('[package]\nname="archive_audit"\nversion="0.1.0"\nedition="2024"\n',encoding="utf-8")
        (target/"src/lib.rs").write_text("// Composer integrates reviewed functions.\n",encoding="utf-8")
        (target/"tests/title.rs").write_text('''use archive_audit::title_similarity;
#[test] fn title_oracle(){assert_eq!(title_similarity("abc","abc"),1.0);assert_eq!(title_similarity("abc","xyz"),0.0);assert!((title_similarity("MARTHA","MARHTA")-17.0/18.0).abs()<1e-12);}
''',encoding="utf-8")
        (target/"tests/checksum.rs").write_text('''use archive_audit::document_checksum;
#[test] fn checksum_oracle(){assert_eq!(document_checksum(b""),1);assert_eq!(document_checksum(b"123456789"),0x091e01de);}
''',encoding="utf-8")
        inventory={"schema_version":2,"archive_sha256":{
            "strsim@0.11.1":"7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f",
            "adler2@2.0.1":"320119579fcad9c21884f5c4861d16174d0e06250625266f50fe6898340abefa"},
            "approved_sources":[candidate("strsim","0.11.1",s,"https://github.com/rapidfuzz/strsim-rs","76c5a900e6e12cfc605eee5ab6e36300384c8682") for s in ("jaro","jaro_winkler","sorensen_dice","normalized_levenshtein")]+[candidate("adler2","2.0.1","adler32_slice","https://github.com/oyvindln/adler2","89a031a0f42eeff31c70dc598b398cbf31f1680f")]}
        inv=root/"inventory.json"
        inv.write_text(json.dumps(inventory),encoding="utf-8")
        request=root/"batch.json"
        rust=stage/"rust"
        infer_interfaces="--infer-interfaces" in sys.argv[6:]
        if infer_interfaces:
            request.write_text(json.dumps(dict(requirement="Build a stateless Rust document integrity library. Expose title_similarity, comparing two read-only UTF-8 titles with standard Jaro similarity without a Winkler prefix bonus as a double-precision floating-point score. Expose document_checksum, calculating the Adler-32 checksum of a read-only byte slice and returning a 32-bit unsigned integer.",contracts={"title_similarity":"tests/title.rs","document_checksum":"tests/checksum.rs"},target=str(target),output=str(rust),inventory=str(inv),registry_cache=str(CACHE),license_reviewed=True)),encoding="utf-8")
        else:
            request.write_text(json.dumps(dict(slots=[
                dict(requirement="Provide one Rust function computing the standard Jaro string similarity score for two document titles, without the Winkler prefix bonus.",target_alias="title_similarity",target_signature="title_similarity(&str,&str)->f64",contract_test="tests/title.rs",api_kind="scalar"),
                dict(requirement="Provide one Rust function calculating the Adler-32 checksum of document bytes, as used in zlib.",target_alias="document_checksum",target_signature="document_checksum(&[u8])->u32",contract_test="tests/checksum.rs",api_kind="scalar")],
                target=str(target),output=str(rust),inventory=str(inv),registry_cache=str(CACHE),license_reviewed=True)),encoding="utf-8")
        before=snapshot(target)
        print("PHASE 1: inferred upstream batch",flush=True)
        batch_report=json.loads(execute(batch,discovery_model,request,timeout=600))
        assert snapshot(target)==before
        proof=json.loads((rust/"composer-contract-batch-evidence.json").read_text(encoding="utf-8"))
        assert proof["completed"] and proof["integrations_verified"]==2
        # Attach the transport after both exports exist.
        assert not (rust/"src/main.rs").exists()
        bridge=compile_transport("archive_audit",proof,{"title_similarity":{"field":"similarity_milli","scale":1000},"document_checksum":{"field":"fingerprint"}})
        (rust/"src/main.rs").write_text(bridge,encoding="utf-8")
        print("PHASE 2: live Rust runtime",flush=True)
        examples=[("abc","abc","annual report",1000),("MARTHA","MARHTA","123456789",944),("abc","xyz","other",0)]
        image=run("docker","image","inspect","rust:1.99-slim","--format","{{.Id}}").stdout.strip()
        rows=run_reviewed_rust(rust,CACHE,inventory,[encode_record([v for step in proof["steps"] for v in {"title_similarity":e[:2],"document_checksum":e[2:3]}[step["alias"]]]) for e in examples],image)
        for row,example in zip(rows,examples):
            assert row=={"fingerprint":zlib.adler32(example[2].encode()),"similarity_milli":example[3]},row
        print("PHASE 3: inferred adapter",flush=True)
        def field(name,description): return dict(name=name,kind="integer",description=description)
        mapping=root/"fields.json"
        mapping.write_text(json.dumps(dict(source=[field("fingerprint","Adler-32 checksum of the document bytes"),field("similarity_milli","Title similarity score scaled to thousandths")],
            target=[field("score","Title similarity score scaled to thousandths"),field("checksum","Adler-32 checksum of document bytes")])),encoding="utf-8")
        adapter=json.loads(execute(fields,logic_model,mapping,"--emit-adapter"))
        assert adapter["execution_authorized"] is False and adapter["independently_verified"] is False
        (stage/"adapter.py").write_text(adapter["source"],encoding="utf-8")
        adapted=[]
        def adapt_record(row):
            p=subprocess.run([sys.executable,str(stage/"adapter.py")],input=json.dumps(row),capture_output=True,text=True,timeout=10)
            assert p.returncode==0,p.stderr
            if len(p.stdout)>65536: raise ValueError("adapter output exceeds bound")
            value=json.loads(p.stdout)
            adapted.append(value)
            return value
        print("PHASE 4: inferred business logic and persistent runtime",flush=True)
        initial=root/"initial.json"
        initial.write_text(json.dumps({"checksum_total":0,"similarity_total":0}),encoding="utf-8")
        draft_path=root/"draft.json"
        requirement=("Build a document audit totals application with integer checksum_total and similarity_total. "
                     "Operation record_checksum accepts integer checksum, increases checksum_total by checksum and returns the new checksum_total. "
                     "Operation record_similarity accepts integer score, increases similarity_total by score and returns the new similarity_total. "
                     "Operation read_checksum has no arguments, does not change checksum_total, and returns checksum_total. "
                     "Operation read_similarity has no arguments, does not change similarity_total, and returns similarity_total.")
        execute(cli,"draft-inferred-fullstack",requirement,"--initial",initial,"--output",draft_path,"--provider","ollama","--model",logic_model)
        draft=json.loads(draft_path.read_text(encoding="utf-8"))["draft"]
        assert draft["execution_authorized"] is False and draft["independently_verified"] is False
        expected_files={"server.py","client.mts","schema.sql","schema.json","openapi.json"}|{f"component_{i}.py" for i in range(4)}
        assert set(draft["files"])==expected_files
        app=stage/"app"; app.mkdir()
        for name,source in draft["files"].items(): (app/name).write_text(source,encoding="utf-8")
        db=root/"state.sqlite"
        def start():
            child=subprocess.Popen([sys.executable,str(app/"server.py"),"--database",str(db)],cwd=app,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
            with concurrent.futures.ThreadPoolExecutor() as pool:
                f=pool.submit(child.stdout.readline)
                try: return child,int(f.result(timeout=10))
                except Exception: child.kill();child.wait();raise
        def stop(child):
            child.terminate();child.wait(timeout=10);child.stdout.close();child.stderr.close()
        def post(port,op,data):
            req=urllib.request.Request(f"http://127.0.0.1:{port}/api/{op}",data=json.dumps(data).encode(),headers={"Content-Type":"application/json"})
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req,timeout=5) as resp: return json.load(resp)
        checksums=scores=0
        child,port=start()
        try:
            plan={"source":{"fingerprint":"integer","similarity_milli":"integer"},
                  "adapted":{"checksum":"integer","score":"integer"},
                  "operations":[{"operation":"record_checksum","arguments":{"checksum":"checksum"}},
                                {"operation":"record_similarity","arguments":{"score":"score"}}]}
            flow=execute_flow(plan,json.loads(draft["files"]["openapi.json"]),rows,adapt_record,
                              lambda path,request:post(port,path.removeprefix("/api/"),request))
            assert flow["independently_verified"] is False
            assert adapted==[{"checksum":row["fingerprint"],"score":row["similarity_milli"]} for row in rows]
            expected=[]
            for e in examples:
                checksums+=zlib.adler32(e[2].encode())
                expected.append({"checksum_total":checksums,"similarity_total":scores,"result":checksums})
                scores+=e[3]
                expected.append({"checksum_total":checksums,"similarity_total":scores,"result":scores})
            assert [entry["response"] for entry in flow["trace"]]==expected
            (stage/"flow.json").write_text(json.dumps(plan,indent=2),encoding="utf-8")
            shutil.copy2(Path(__file__).resolve().parents[1]/"scripts"/"verified_record_flow.py",stage/"verified_record_flow.py")
        finally: stop(child)
        child,port=start()
        try:
            assert post(port,"read_checksum",{})=={"checksum_total":checksums,"similarity_total":scores,"result":checksums}
            assert post(port,"read_similarity",{})=={"checksum_total":checksums,"similarity_total":scores,"result":scores}
        finally: stop(child)
        with closing(sqlite3.connect(db)) as conn:
            assert conn.execute("SELECT checksum_total,similarity_total FROM application_state").fetchall()==[(checksums,scores)]
        # Publish a source bundle, not a transient database with test data.
        evidence=dict(upstream_libraries=[s["verification"]["package"] for s in proof["steps"]],upstream_contracts=2,runtime_records=len(rows),adapter_records=len(adapted),http_checks=8,persistence=True,original_preserved=True,generated_transport=True,typed_record_flow=True,inferred_interfaces=infer_interfaces,scope="bounded combined reviewed application; typed transport and independent contracts")
        (stage/"combined-evidence.json").write_text(json.dumps(evidence,indent=2),encoding="utf-8")
        dest=root/"published"
        os.rename(stage,dest)
        assert (dest/"combined-evidence.json").is_file()
        print(json.dumps({**evidence,"published":True}),flush=True)
if __name__=="__main__": main()
