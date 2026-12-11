"""Independent acceptance of associated outputs, constrained generic calls and declarative macro retrieval."""
import json, os, shutil, tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run
from test_contract_driven_public import candidate, REVIEWED_PINS
from test_contract_driven_multicapability_public import snapshot

MODEL = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
CASES = [
    ("trait", "Multiply an integer by a second integer and add a third value",
     "ported(u32,u32,u32)->u32", "num-traits", "0.2.19", "https://github.com/rust-num/num-traits",
     "7ec3d41d39b28190ec1d42db38021107b3951f3a", ["ops::mul_add::MulAdd::mul_add","ops::mul_add::MulAddAssign::mul_add_assign"], "ops::mul_add::MulAdd::mul_add",
     'assert_eq!(ported(4,5,6),26); assert_eq!(ported(0,9,3),3); assert_eq!(ported(7,2,0),14);'),
    ("generic", "Check whether two iterators yield matching elements without requiring identical collection types",
     None, "itertools", "0.15.0", "https://github.com/rust-itertools/itertools",
     "37bd72aa6d58e594711d127b52418ca5e58b6091", ["equal","assert_equal"], "equal",
     'assert_eq!(ported([1,2,3],1..4),true); assert_eq!(ported([1,2,3],1..3),false); assert_eq!(ported(["a","b"],["a","c"]),false);'),
    ("macro", "Convert hexadecimal character sequences into a fixed byte array during compilation",
     None, "hex-literal", "1.1.0", "https://github.com/RustCrypto/utils",
     "5c88fe4aa935251bb8285b9e8f8c7433c464e833", ["hex"], "hex",
     'assert_eq!(ported!("01 aF 80"),[1u8,175,128]); assert_eq!(ported!("00" "ff"),[0u8,255]);'),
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