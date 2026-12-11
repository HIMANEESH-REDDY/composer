"""Multi-domain semantic acceptance against two pinned public repositories."""
import json, os, shutil, tempfile, subprocess
from pathlib import Path
from test_pinned_public_multifile import CACHE, cli, clone_exact, run
from test_contract_driven_public import candidate, STRSIM
from test_contract_driven_multicapability_public import snapshot

SOURCES = [
 ("strsim","0.11.1",STRSIM,"76c5a900e6e12cfc605eee5ab6e36300384c8682","7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f",["jaro","jaro_winkler","sorensen_dice","normalized_levenshtein"]),
 ("adler2","2.0.1","https://github.com/oyvindln/adler2","89a031a0f42eeff31c70dc598b398cbf31f1680f","320119579fcad9c21884f5c4861d16174d0e06250625266f50fe6898340abefa",["adler32_slice"]),
 ("crc32fast","1.5.5","https://github.com/srijs/rust-crc32fast","8a93d2a70c00ab3e72beda42014b18fad8e496ea","2b929dd2a135771f40afabd1073f85eed59c800b7c61901e5c254270497dad64",["hash"]),
 ("unicode-ident","1.0.27","https://github.com/dtolnay/unicode-ident","c1ac3afb721f3cea6527bc2255340a04d0de3ca0","a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563",["is_xid_start","is_xid_continue"]),
]
TARGETS = [
 ("scopeguard","https://github.com/bluss/scopeguard.git","bb988222848d39b0b9037b29da3a3a1eb05ebf4b"),
 ("slab","https://github.com/tokio-rs/slab.git","a1e4346070a48c936d808de75191dee5d01e433c"),
]
CASES = [
 ("approximate matching","Measure the shared character-pair coefficient rather than edit operations","ported(&str,&str)->f64","strsim","sorensen_dice",'assert_eq!(ported("ab","ac"),0.0); assert_eq!(ported("abc","abx"),0.5); assert!((ported("abcd","abxy")-1.0/3.0).abs()<1e-12);'),
 ("data integrity","Calculate the ZIP format polynomial redundancy value for a byte buffer","ported(&[u8])->u32","crc32fast","hash",'assert_eq!(ported(b""),0); assert_eq!(ported(b"123456789"),0xcbf43926); assert_eq!(ported(b"hello"),0x3610a686);'),
 ("language tooling","Decide whether a code point may begin a Unicode programming-language identifier","ported(char)->bool","unicode-ident","is_xid_start","assert!(ported('A')); assert!(ported('\\u{03bb}')); assert!(!ported('7')); assert!(!ported('_')); assert!(!ported(' '));"),
]
CONTRACT = "tests/composer_multi_domain_contract.rs"

def main():
    model = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
    reranker = os.environ.get("COMPOSER_SEMANTIC_RERANKER")
    if os.name == "nt":
        free_kib = int(subprocess.check_output(["powershell", "-NoProfile", "-Command",
            "(Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory"], text=True).strip())
        if free_kib < 2 * 1024 * 1024:
            raise SystemExit(f"BLOCKED: {free_kib} KiB free; require 2 GiB before model and Docker runs")
    run("docker","image","inspect","rust:1.99-slim")
    rows = []
    with tempfile.TemporaryDirectory(prefix="composer-domain-heldout-") as temp:
        root = Path(temp)
        inv = root/"inventory.json"
        inv.write_text(json.dumps(dict(schema_version=2,approved_sources=[candidate(p,v,s,r,c) for p,v,r,c,h,syms in SOURCES for s in syms],archive_sha256={p+"@"+v:h for p,v,r,c,h,syms in SOURCES})),encoding="utf-8")
        for name,url,sha in TARGETS:
            original = root/("original-"+name)
            try:
                clone_exact(url,sha,original)
                original_before = snapshot(original)
                setup_error = None
            except Exception as exc:
                setup_error = str(exc)
            for i,(domain,query,signature,pkg,symbol,body) in enumerate(CASES):
                row = dict(target=name,target_sha=sha,domain=domain,query=query,expected_package=pkg,expected_symbol=symbol,ranking_pass=False,integration_pass=False)
                target,output = root/f"{name}-{i}",root/f"{name}-{i}-out"
                try:
                    if setup_error: raise RuntimeError(setup_error)
                    shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
                    (target/CONTRACT).parent.mkdir(exist_ok=True)
                    (target/CONTRACT).write_text(f"extern crate {name};\nuse {name}::ported;\n#[test] fn independent_oracle() {{ {body} }}\n",encoding="utf-8")
                    before = snapshot(target)
                    args = ["compose-discovered-rust",query,str(target),"--semantic-model",str(model),"--inventory",str(inv),"--output",str(output),"--target-alias","ported","--target-signature",signature,"--contract-test",CONTRACT,"--registry-cache",str(CACHE),"--license-reviewed"]
                    if reranker: args += ["--semantic-reranker",str(Path(reranker).resolve())]
                    if os.environ.get("COMPOSER_SOURCE_CONTEXT")=="1": args += ["--semantic-source-context"]
                    proc = cli(*args,timeout=420,require_success=False)
                    row.update(exit=proc.returncode,original_preserved=snapshot(target)==before and snapshot(original)==original_before)
                    if proc.stdout.strip():
                        try:
                            report=json.loads(proc.stdout)
                            ranking=report.get("semantic_ranking", [])
                            integration=report.get("integration") or {}
                            row.update(ranking=ranking,attempts=integration.get("attempts", []),selected=integration.get("selected_symbol"),ranking_pass=bool(ranking and (ranking[0]["package"],ranking[0]["symbol"])==(pkg,symbol)))
                        except (ValueError, TypeError, KeyError):
                            row["stdout_tail"]=proc.stdout[-5000:]
                    if proc.returncode:
                        row.update(error=proc.stderr[-3000:],failed_output_absent=not output.exists())
                    else:
                        proof=json.loads((output/"composer-upstream-crate-evidence.json").read_text(encoding="utf-8"))
                        row["integration_pass"]=bool(report["completed"] and integration["tests_passed"] and integration["selected_symbol"]==symbol and proof["package"]==pkg and proof["reviewed_archive_verified"] and proof["reviewed_archive_files_matched"]>0 and proof["registry_checksum"]==next(s[4] for s in SOURCES if s[0]==pkg) and row["original_preserved"])
                except Exception as exc:
                    row["error"]=str(exc)
                rows.append(row)
                print("CASE_EVIDENCE "+json.dumps(row),flush=True)
    print("EVIDENCE_JSON "+json.dumps(dict(cases=rows,ranking_top1=sum(r["ranking_pass"] for r in rows),verified_integrations=sum(r["integration_pass"] for r in rows),total=len(rows),model=str(model),reranker=reranker,source_context=os.environ.get("COMPOSER_SOURCE_CONTEXT")=="1")),flush=True)
    assert len(rows)==len(TARGETS)*len(CASES) and all(r["ranking_pass"] and r["integration_pass"] for r in rows)

if __name__=="__main__":
    main()
