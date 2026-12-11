"""Behavioral selection on seven distinct APIs from the held-out source corpus.

Every case presents the complete type-compatible pool; contracts specify
observable results, not upstream API names. No model or registry search.
"""
import json
import shutil
import tempfile
from pathlib import Path

from test_semantic_repository_holdout import SOURCES, CASES
from test_contract_driven_public import candidate
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run
from test_contract_driven_multicapability_public import snapshot
from test_contract_batch_public import PINS

# Distinguish global/local matching and ASCII case handling with the same
# inputs. Identifier and mirroring cases distinguish all three predicates.
PROBES = [
    (0, 'assert_eq!(ported("kitten","sitting"),3); assert_eq!(ported("Cat","cat"),1); assert_eq!(ported("cat","a cat!"),3);'),
    (1, 'assert_eq!(ported("kitten","sitting"),3); assert_eq!(ported("Cat","cat"),0); assert_eq!(ported("cat","a cat!"),3);'),
    (2, 'assert_eq!(ported("cat","a cat!"),0); assert_eq!(ported("Cat","cat"),1); assert_eq!(ported("cat","cut"),1);'),
    (3, 'assert_eq!(ported("cat","a CAT!"),0); assert_eq!(ported("Cat","cat"),0); assert_eq!(ported("cat","cut"),1);'),
    (8, "assert!(ported('A')); assert!(!ported('7')); assert!(!ported('(')); assert!(!ported(' '));"),
    (9, "assert!(ported('A')); assert!(ported('7')); assert!(!ported('(')); assert!(!ported(' '));"),
    (10, "assert!(ported('(')); assert!(ported(')')); assert!(!ported('A')); assert!(!ported('7'));"),
]
CONTRACT = "tests/composer_behavioral_oracle.rs"

def main():
    run("docker","image","inspect","rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-behavior-heldout-") as temp:
        root = Path(temp)
        original = root/"original"
        url,sha = TARGET_REPOS["cfg-if"]
        clone_exact(url,sha,original)
        original_before = snapshot(original)
        inv = root/"inventory.json"
        # Reverse the declaration order so the expected answer is not always
        # the first candidate. No case-specific inventory.
        inv.write_text(json.dumps({
            "schema_version":2,
            "approved_sources":[candidate(p,v,s,r,c) for p,v,r,c,h,syms in reversed(SOURCES) for s in reversed(syms)],
            "archive_sha256":dict({"rustc-std-workspace-core@1.0.1":PINS["rustc-std-workspace-core@1.0.1"]},
                **{p+"@"+v:h for p,v,r,c,h,syms in SOURCES})
        }),encoding="utf-8")
        results=[]
        for i,body in PROBES:
            signature,query,package,symbol,_ = CASES[i]
            target,out = root/f"target-{i}",root/f"verified-{i}"
            shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
            (target/CONTRACT).parent.mkdir(exist_ok=True)
            (target/CONTRACT).write_text("use cfg_if::ported;\n#[test] fn independent_oracle() { "+body+" }\n",encoding="utf-8")
            before=snapshot(target)
            proc=cli("compose-discovered-rust",query,str(target),"--behavioral-only",
                "--inventory",str(inv),"--output",str(out),"--target-alias","ported",
                "--target-signature",signature,"--contract-test",CONTRACT,
                "--registry-cache",str(CACHE),"--license-reviewed","--no-default-features",
                require_success=False,timeout=420)
            row={"case":i,"expected":symbol,"exit":proc.returncode}
            try:
                report=json.loads(proc.stdout)
                integration=report.get("integration") or {}
                row.update(selected=integration.get("selected_symbol"),
                           attempts=integration.get("attempts"),
                           pool=len(report["reviewed_candidates"]))
                row["verified"]=bool(proc.returncode==0 and report["completed"]
                    and report["discovery"]["selection_mode"]=="offline_typed_behavioral_pool"
                    and not report["semantic_ranking"] and row["pool"] in (3,4)
                    and integration["tests_passed"] and integration["selected_package"]==package
                    and integration["selected_symbol"]==symbol
                    and integration["original_target_unchanged"]
                    and snapshot(target)==before and snapshot(original)==original_before
                    and (out/CONTRACT).read_bytes()==(target/CONTRACT).read_bytes())
            except (ValueError,KeyError,TypeError,OSError) as exc:
                row.update(verified=False,error=str(exc),stderr=proc.stderr[-3000:])
            results.append(row)
            print("BEHAVIOR_CASE "+json.dumps(row),flush=True)
        print("BEHAVIOR_SUMMARY "+json.dumps({"verified":sum(r["verified"] for r in results),"total":len(results)}),flush=True)
        assert all(r["verified"] for r in results), "behavioral selection acceptance failed"

if __name__=="__main__":
    main()
