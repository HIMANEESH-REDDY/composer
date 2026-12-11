"""Independent acceptance of nested scalar, generic and trait-method retrieval."""
import json, os, shutil, tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run
from test_contract_driven_public import candidate, REVIEWED_PINS
from test_contract_driven_multicapability_public import snapshot

MODEL = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
CASES = [
    ("scalar", "Score approximate spelling matches with a bonus for a common beginning",
     "ported(&str,&str)->f64", "textdistance", "1.1.1",
     "https://github.com/life4/textdistance.rs", "0f92088dfc84a99a7652b3f6d7e268afd98dbaa6",
     ["str::jaro", "str::jaro_winkler"], "str::jaro_winkler",
     'assert_eq!(ported("abc","xyz"),0.0); assert_eq!(ported("abc","abc"),1.0); assert!((ported("MARTHA","MARHTA")-0.9611111111111111).abs()<1e-12);'),
    ("generic", "Determine whether two iterable sequences contain the same values in order",
     None, "itertools", "0.15.0", "https://github.com/rust-itertools/itertools",
     "37bd72aa6d58e594711d127b52418ca5e58b6091", ["equal"], "equal",
     'assert_eq!(ported([2,5,8],[2,5,8]),true); assert_eq!(ported([1,2],[1,3]),false); assert_eq!(ported([1,2],[1]),false); assert_eq!(ported(["a","b"],["a","b"]),true);'),
    ("trait", "Construct the neutral element for addition of unsigned integers",
     "ported()->u32", "num-traits", "0.2.19", "https://github.com/rust-num/num-traits",
     "7ec3d41d39b28190ec1d42db38021107b3951f3a", ["identities::Zero::zero","identities::One::one"], "identities::Zero::zero",
     'assert_eq!(ported(),0u32); assert_eq!(ported()+7,7u32);'),
]
PINS = dict(REVIEWED_PINS, **{"num-traits@0.2.19":"071dfc062690e90b734c0b2273ce72ad0ffa95f0c74596bc250dcfd960262841"})
def main():
    run("docker","image","inspect","rust:1.99-slim")
    rows=[]
    with tempfile.TemporaryDirectory(prefix="composer-semantic-extended-") as tmp:
        root=Path(tmp)
        url,sha=TARGET_REPOS["cfg-if"]
        original=root/"original"
        clone_exact(url,sha,original)
        original_before=snapshot(original)
        for i,(kind,query,signature,pkg,ver,repo,commit,symbols,expected,body) in enumerate(CASES):
            target=root/f"target-{i}"
            shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
            contract="tests/composer_semantic_extended.rs"
            (target/contract).parent.mkdir(exist_ok=True)
            (target/contract).write_text(f"use cfg_if::ported;\n#[test] fn independent_contract() {{ {body} }}\n",encoding="utf-8")
            before=snapshot(target)
            inventory=root/f"inventory-{i}.json"
            inventory.write_text(json.dumps(dict(schema_version=2,approved_sources=[candidate(pkg,ver,s,repo,commit) for s in symbols],archive_sha256={pkg+"@"+ver:PINS[pkg+"@"+ver]})),encoding="utf-8")
            output=root/f"out-{i}"
            args=["compose-discovered-rust",query,str(target),"--api-kind",kind,"--semantic-model",str(MODEL),"--semantic-source-context","--inventory",str(inventory),"--output",str(output),"--target-alias","ported","--contract-test",contract,"--registry-cache",str(CACHE),"--license-reviewed","--no-default-features"]
            if signature: args+=["--target-signature",signature]
            proc=cli(*args,timeout=420,require_success=False)
            row=dict(kind=kind,query=query,expected=expected,exit=proc.returncode,original_preserved=snapshot(target)==before and snapshot(original)==original_before,ranking_pass=False,integration_pass=False)
            if proc.returncode==0:
                report=json.loads(proc.stdout)
                rank=report["semantic_ranking"]
                result=report["integration"]
                row.update(ranking=rank,ranking_pass=bool(rank and rank[0]["symbol"]==expected),integration_pass=bool(report["completed"] and result["tests_passed"] and result["selected_symbol"]==expected),attempts=result["attempts"])
            else: row["error"]=proc.stderr[-2500:]
            rows.append(row)
            print("CASE_EVIDENCE "+json.dumps(row),flush=True)
    print("EVIDENCE_JSON "+json.dumps(dict(cases=rows,top1=sum(r["ranking_pass"] for r in rows),verified=sum(r["integration_pass"] and r["original_preserved"] for r in rows))),flush=True)
    assert all(r["ranking_pass"] and r["integration_pass"] and r["original_preserved"] for r in rows)
if __name__=="__main__":
    main()