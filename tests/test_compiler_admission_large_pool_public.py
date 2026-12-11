"""Exercise more than eight real reviewed APIs through admission and score batches."""
import json, os, shutil, tempfile, time
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, isolated_composer_cli, clone_exact, run
from test_contract_driven_public import candidate, REVIEWED_PINS
from test_contract_driven_multicapability_public import snapshot

MODEL = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
SYMBOLS = ["str::jaro", "str::ratcliff_obershelp", "str::yujian_bo", "str::lig3",
           "jaro", "normalized_levenshtein", "normalized_damerau_levenshtein", "sorensen_dice", "str::jaro_winkler"]
def main():
    run("docker","image","inspect","rust:1.99-slim")
    binary=isolated_composer_cli()
    with tempfile.TemporaryDirectory(prefix="composer-large-pool-") as tmp:
        root=Path(tmp)
        url,sha=TARGET_REPOS["cfg-if"]
        original=root/"original"
        clone_exact(url,sha,original)
        orig=snapshot(original)
        target=root/"target"
        shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
        contract="tests/compiler_large_pool.rs"
        (target/contract).parent.mkdir(exist_ok=True)
        (target/contract).write_text('use cfg_if::ported;\n#[test] fn independent() { assert_eq!(ported("abc","abc"),1.0); assert_eq!(ported("abc","xyz"),0.0); assert!((ported("MARTHA","MARHTA")-0.9611111111111111).abs()<1e-12); assert!((ported("DIXON","DICKSONX")-0.8133333333333332).abs()<1e-12); }\n',encoding="utf-8")
        before=snapshot(target)
        inventory=root/"inventory.json"
        inventory.write_text(json.dumps(dict(schema_version=2,approved_sources=[candidate("textdistance","1.1.1",s,"https://github.com/life4/textdistance.rs","0f92088dfc84a99a7652b3f6d7e268afd98dbaa6") if s.startswith("str::") else candidate("strsim","0.11.1",s,"https://github.com/rapidfuzz/strsim-rs","76c5a900e6e12cfc605eee5ab6e36300384c8682") for s in SYMBOLS],archive_sha256={"textdistance@1.1.1":REVIEWED_PINS["textdistance@1.1.1"],"strsim@0.11.1":REVIEWED_PINS["strsim@0.11.1"]})),encoding="utf-8")
        output=root/"out"
        args=["compose-discovered-rust","Score approximate spelling matches with a bonus for a common beginning",str(target),"--api-kind","scalar","--semantic-model",str(MODEL),"--semantic-source-context","--inventory",str(inventory),"--output",str(output),"--target-alias","ported","--target-signature","ported(&str,&str)->f64","--contract-test",contract,"--registry-cache",str(CACHE),"--license-reviewed","--no-default-features"]
        start=time.perf_counter()
        proc=run(str(binary),*args,timeout=600,require_success=False)
        seconds=time.perf_counter()-start
        report=json.loads(proc.stdout) if proc.stdout.strip().startswith("{") else {}
        unchanged=snapshot(target)==before and snapshot(original)==orig
        print("EVIDENCE_JSON "+json.dumps(dict(seconds=seconds,exit=proc.returncode,report=report,original_preserved=unchanged,stderr=proc.stderr[-2000:])),flush=True)
        assert unchanged
        admission=report.get("compiler_admission",[])
        assert len(admission)==len(SYMBOLS) and all(x["admitted"] for x in admission)
        assert set(x["symbol"] for x in report["semantic_ranking"])==set(SYMBOLS)
        assert proc.returncode==0 and report["completed"] and report["integration"]["tests_passed"]
        assert report["integration"]["selected_symbol"]=="str::jaro_winkler"
        assert not list(root.glob(".composer-upstream-*.tmp"))
if __name__=="__main__":
    main()