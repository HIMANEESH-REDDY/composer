"""Compare default compiler admission with explicit ranking-only baseline."""
import json, os, shutil, tempfile, time
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, isolated_composer_cli, clone_exact, run
from test_contract_driven_public import candidate, REVIEWED_PINS
from test_contract_driven_multicapability_public import snapshot

MODEL = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
def main():
    run("docker","image","inspect","rust:1.99-slim")
    binary = isolated_composer_cli()
    targets = [
        ("cfg_if", *TARGET_REPOS["cfg-if"]),
        ("scopeguard", "https://github.com/bluss/scopeguard.git", "bb988222848d39b0b9037b29da3a3a1eb05ebf4b"),
    ]
    selected=os.environ.get("COMPOSER_PERF_TARGET")
    if selected:
        targets=[t for t in targets if t[0]==selected]
        assert targets, "unknown target"
    rows=[]
    with tempfile.TemporaryDirectory(prefix="composer-filter-timing-") as tmp:
        root=Path(tmp)
        inv=root/"inventory.json"
        inv.write_text(json.dumps(dict(schema_version=2,approved_sources=[candidate("itertools","0.15.0",s,"https://github.com/rust-itertools/itertools","37bd72aa6d58e594711d127b52418ca5e58b6091") for s in ["assert_equal","equal"]],archive_sha256={"itertools@0.15.0":REVIEWED_PINS["itertools@0.15.0"]})),encoding="utf-8")
        for name,url,sha in targets:
            original=root/name
            clone_exact(url,sha,original)
            orig=snapshot(original)
            # Reverse order on second target to reduce order bias.
            for use_filter in ([False,True] if name=="cfg_if" else [True,False]):
                target=root/f"{name}-{use_filter}"
                output=root/f"{name}-{use_filter}-out"
                shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
                contract="tests/compiler_filter_timing.rs"
                (target/contract).parent.mkdir(exist_ok=True)
                (target/contract).write_text(f'extern crate {name};\nuse {name}::ported;\n#[test] fn independent() {{ assert_eq!(ported([1,2,3],1..4),true); assert_eq!(ported([1,2,3],1..3),false); assert_eq!(ported(["a","b"],["a","c"]),false); }}\n',encoding="utf-8")
                before=snapshot(target)
                args=["compose-discovered-rust","Check whether two iterators yield matching elements without requiring identical collection types",str(target),"--api-kind","generic","--semantic-model",str(MODEL),"--semantic-source-context","--inventory",str(inv),"--output",str(output),"--target-alias","ported","--contract-test",contract,"--registry-cache",str(CACHE),"--license-reviewed","--no-default-features"]
                if not use_filter: args+=["--semantic-skip-compiler-filter"]
                start=time.perf_counter()
                proc=run(str(binary),*args,timeout=420,require_success=False)
                elapsed=time.perf_counter()-start
                report=json.loads(proc.stdout) if proc.stdout.strip().startswith("{") else {}
                admission=report.get("compiler_admission",[])
                integration=report.get("integration") or {}
                row=dict(target=name,target_sha=sha,filter=use_filter,seconds=elapsed,exit=proc.returncode,admission=admission,admission_seconds=sum(x["elapsed_seconds"] for x in admission),ranking=[x["symbol"] for x in report.get("semantic_ranking",[])],attempts=integration.get("attempts",[]),verified=bool(proc.returncode==0 and report.get("completed") and integration.get("tests_passed") and integration.get("selected_symbol")=="equal"),unchanged=snapshot(target)==before and snapshot(original)==orig,stderr=proc.stderr[-1500:])
                rows.append(row)
                print("CASE_EVIDENCE "+json.dumps(row),flush=True)
        print("EVIDENCE_JSON "+json.dumps(dict(cases=rows)),flush=True)
        assert all(r["verified"] and r["unchanged"] for r in rows)
        for row in rows:
            if row["filter"]:
                assert row["ranking"]==["equal"]
                assert len(row["admission"])==2
                assert any(x["symbol"]=="assert_equal" and not x["admitted"] for x in row["admission"])
            else: assert not row["admission"]
if __name__=="__main__":
    main()