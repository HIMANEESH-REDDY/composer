"""Bounded held-out multi-capability workflow using live upstream discovery.
Uses previously reviewed source inventory, not preselected function bindings.
The application behavior oracle is authored independently of Composer.
"""
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import zlib
from test_pinned_public_multifile import CACHE, run
from test_contract_driven_public import candidate
from test_contract_driven_multicapability_public import snapshot

def main():
    exe=pathlib.Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="composer-doc-integrity-") as temp:
        root=pathlib.Path(temp)
        binary=root/exe.name
        shutil.copy2(exe,binary)
        target=root/"target"
        (target/"src").mkdir(parents=True)
        (target/"tests").mkdir()
        (target/"Cargo.toml").write_text('[package]\nname="document_integrity"\nversion="0.1.0"\nedition="2024"\n',encoding="utf-8")
        (target/"src/lib.rs").write_text("// Upstream capabilities are supplied by Composer.\n",encoding="utf-8")
        (target/"tests/title.rs").write_text('''use document_integrity::title_similarity;
#[test] fn title_oracle() {
    assert_eq!(title_similarity("abc","abc"),1.0);
    assert_eq!(title_similarity("abc","xyz"),0.0);
    assert!((title_similarity("MARTHA","MARHTA")-17.0/18.0).abs()<1e-12);
}
''',encoding="utf-8")
        checksum=zlib.adler32(b"annual report")
        (target/"tests/document.rs").write_text('''use document_integrity::{title_similarity,document_checksum};
#[test] fn document_workflow_oracle() {
    let original=b"annual report";
    assert_eq!(document_checksum(original),CHECKSUM);
    assert_eq!(document_checksum(b""),1);
    assert_eq!(document_checksum(b"123456789"),0x091e01de);
    assert!(title_similarity("annual report","annual reports")>0.9);
    assert!(title_similarity("annual report","xyz")<0.5);
    assert_ne!(document_checksum(original),document_checksum(b"annual reports"));
}
'''.replace("CHECKSUM",str(checksum)),encoding="utf-8")
        inventory=root/"inventory.json"
        pins={
            "strsim@0.11.1":"7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f",
            "adler2@2.0.1":"320119579fcad9c21884f5c4861d16174d0e06250625266f50fe6898340abefa",
        }
        inventory.write_text(json.dumps(dict(schema_version=2,archive_sha256=pins,approved_sources=[
            candidate("strsim","0.11.1",symbol,"https://github.com/rapidfuzz/strsim-rs","76c5a900e6e12cfc605eee5ab6e36300384c8682") for symbol in ("jaro","jaro_winkler","sorensen_dice","normalized_levenshtein")
        ]+[candidate("adler2","2.0.1","adler32_slice","https://github.com/oyvindln/adler2","89a031a0f42eeff31c70dc598b398cbf31f1680f")])),encoding="utf-8")
        plan=root/"batch.json"
        plan.write_text(json.dumps([
            dict(query="jaro similarity",target_alias="title_similarity",target_signature="title_similarity(&str,&str)->f64",contract_test="tests/title.rs",api_kind="scalar"),
            dict(query="adler32 checksum",target_alias="document_checksum",target_signature="document_checksum(&[u8])->u32",contract_test="tests/document.rs",api_kind="scalar")
        ]),encoding="utf-8")
        before=snapshot(target)
        output=root/"published"
        print("Starting live upstream discovery and atomic application workflow",flush=True)
        if len(sys.argv)>3 and sys.argv[3]=="--infer-interfaces":
            request=root/"interface-request.json"
            requirement=("Build a stateless Rust document integrity library. Expose title_similarity, comparing two read-only UTF-8 titles with standard Jaro similarity without a Winkler prefix bonus as a double-precision floating-point score. Expose document_checksum, calculating the Adler-32 checksum of a read-only byte slice and returning a 32-bit unsigned integer.")
            request.write_text(json.dumps(dict(requirement=requirement,contracts={"title_similarity":"tests/title.rs","document_checksum":"tests/document.rs"},target=str(target),output=str(output),inventory=str(inventory),registry_cache=str(CACHE),license_reviewed=True)),encoding="utf-8")
            p=run(str(binary),sys.argv[2],str(request),timeout=600,require_success=False)
        elif len(sys.argv)>2:
            slots=json.loads(plan.read_text(encoding="utf-8"))
            requirements=[
                "Provide one Rust function computing the standard Jaro string similarity score for two document titles, without the Winkler prefix bonus.",
                "Provide one Rust function calculating the Adler-32 checksum of document bytes, as used in zlib."
            ]
            for slot,requirement in zip(slots,requirements):
                del slot["query"]
                slot["requirement"]=requirement
            request=root/"inferred.json"
            request.write_text(json.dumps(dict(slots=slots,target=str(target),output=str(output),inventory=str(inventory),registry_cache=str(CACHE),license_reviewed=True)),encoding="utf-8")
            p=run(str(binary),sys.argv[2],str(request),timeout=600,require_success=False)
        else:
            p=run(str(binary),"compose-discovered-batch",str(target),"--plan",str(plan),"--inventory",str(inventory),"--output",str(output),"--registry-cache",str(CACHE),"--license-reviewed",timeout=600,require_success=False)
        if p.returncode:
            print(json.dumps(dict(passed=False,exit=p.returncode,error=p.stderr[-5000:],stdout=p.stdout[-2000:],target_unchanged=snapshot(target)==before,published=output.exists())),flush=True)
            raise SystemExit(1)
        proof=json.loads((output/"composer-contract-batch-evidence.json").read_text(encoding="utf-8"))
        assert proof["completed"] and proof["integrations_verified"]==2
        assert snapshot(target)==before
        for rel in ("tests/title.rs","tests/document.rs"):
            assert (output/rel).read_bytes()==(target/rel).read_bytes()
        if len(sys.argv)>2:
            result=json.loads(p.stdout)
            if len(sys.argv)>3 and sys.argv[3]=="--infer-interfaces":
                draft=result["interface_draft"]
                assert set(draft["signatures"])=={"title_similarity(&str,&str)->f64","document_checksum(&[u8])->u32"},draft
                assert not draft["execution_authorized"] and not draft["independently_verified"]
                print("MODEL_INTERFACES "+json.dumps(draft),flush=True)
                result=result["composition"]
                print('DISCOVERY_RECOVERY '+json.dumps({'batch_retries':result.get('batch_retries'),'attempts':result.get('discovery_attempts',[])}),flush=True)
            inferred=result["inference"]
            assert len(inferred)==2 and all(i["query"] for i in inferred)
            print("MODEL_INFERENCE "+json.dumps(inferred),flush=True)
        stages=proof["steps"]
        for stage in stages:
            assert stage["report"]["discovery"]["candidates"],stage["report"]
            if len(sys.argv)>3 and sys.argv[3]=='--infer-interfaces':
                report=stage['report']
                selected=report['integration']
                assert any(c['package']==selected['selected_package'] and c['version_requirement']==selected['selected_version'] for c in report['discovery']['candidates']),report
            assert stage["verification"]["reviewed_archive_verified"]
            assert stage["verification"]["strict_registry_closure"] is not None
        assert "title_oracle ... ok" in stages[-1]["verification"]["log_tail"]
        assert "document_workflow_oracle ... ok" in stages[-1]["verification"]["log_tail"]
        print(json.dumps(dict(passed=True,packages=[s["verification"]["package"] for s in stages],symbols=[s["report"]["integration"]["selected_symbol"] for s in stages],contracts=2,atomic_publication=True,original_preserved=True,discovery_counts=[len(s["report"]["discovery"]["candidates"]) for s in stages])),flush=True)

if __name__=="__main__": main()
