"""Full 32-entry compiler admission boundary on a pinned public crate and target."""
import json, os, shutil, tempfile, time
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, isolated_composer_cli, clone_exact, run
from test_contract_driven_public import candidate
from test_contract_driven_multicapability_public import snapshot

MODEL = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
SYMBOLS = [
    "identities::Zero::zero", "identities::Zero::set_zero", "identities::Zero::is_zero",
    "identities::One::one", "identities::One::set_one", "identities::One::is_one",
    "bounds::Bounded::min_value", "bounds::Bounded::max_value",
    "bounds::LowerBounded::min_value", "bounds::UpperBounded::max_value",
    "sign::Signed::abs", "sign::Signed::abs_sub", "sign::Signed::signum",
    "sign::Signed::is_positive", "sign::Signed::is_negative",
    "ops::checked::CheckedAdd::checked_add", "ops::checked::CheckedSub::checked_sub",
    "ops::checked::CheckedMul::checked_mul", "ops::checked::CheckedDiv::checked_div",
    "ops::checked::CheckedRem::checked_rem", "ops::checked::CheckedNeg::checked_neg",
    "ops::checked::CheckedShl::checked_shl", "ops::checked::CheckedShr::checked_shr",
    "ops::saturating::Saturating::saturating_add", "ops::saturating::Saturating::saturating_sub",
    "ops::saturating::SaturatingAdd::saturating_add", "ops::saturating::SaturatingSub::saturating_sub",
    "ops::saturating::SaturatingMul::saturating_mul",
    "ops::wrapping::WrappingAdd::wrapping_add", "ops::wrapping::WrappingSub::wrapping_sub",
    "ops::wrapping::WrappingMul::wrapping_mul", "ops::wrapping::WrappingNeg::wrapping_neg",
]
COMPATIBLE = {"identities::Zero::zero", "identities::One::one", "bounds::Bounded::min_value",
              "bounds::Bounded::max_value", "bounds::LowerBounded::min_value", "bounds::UpperBounded::max_value"}
PIN = "071dfc062690e90b734c0b2273ce72ad0ffa95f0c74596bc250dcfd960262841"
def main():
    assert len(SYMBOLS)==len(set(SYMBOLS))==32
    run("docker","image","inspect","rust:1.99-slim")
    binary=isolated_composer_cli()
    with tempfile.TemporaryDirectory(prefix="composer-32-pool-") as tmp:
        root=Path(tmp)
        url,sha=TARGET_REPOS["cfg-if"]
        original=root/"original"
        clone_exact(url,sha,original)
        orig=snapshot(original)
        target=root/"target"
        shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
        contract="tests/compiler_32_pool.rs"
        (target/contract).parent.mkdir(exist_ok=True)
        (target/contract).write_text('use cfg_if::ported;\n#[test] fn independent() { assert_eq!(ported(),1u32); assert_eq!(ported()*7,7); assert_eq!(ported()*19,19); }\n',encoding="utf-8")
        before=snapshot(target)
        inventory=root/"inventory.json"
        approved=[candidate("num-traits","0.2.19",s,"https://github.com/rust-num/num-traits","7ec3d41d39b28190ec1d42db38021107b3951f3a") for s in SYMBOLS]
        inv=dict(schema_version=2,approved_sources=approved,archive_sha256={"num-traits@0.2.19":PIN})
        inventory.write_text(json.dumps(inv),encoding="utf-8")
        output=root/"out"
        args=["compose-discovered-rust","Construct the multiplicative identity for unsigned integers",str(target),"--api-kind","trait","--semantic-model",str(MODEL),"--semantic-source-context","--inventory",str(inventory),"--output",str(output),"--target-alias","ported","--target-signature","ported()->u32","--contract-test",contract,"--registry-cache",str(CACHE),"--license-reviewed","--no-default-features"]
        start=time.perf_counter()
        proc=run(str(binary),*args,timeout=720,require_success=False)
        report=json.loads(proc.stdout) if proc.stdout.strip().startswith("{") else {}
        unchanged=snapshot(target)==before and snapshot(original)==orig
        print("EVIDENCE_JSON "+json.dumps(dict(seconds=time.perf_counter()-start,exit=proc.returncode,report=report,original_preserved=unchanged,stderr=proc.stderr[-3000:])),flush=True)
        admission=report.get("compiler_admission",[])
        assert unchanged and len(admission)==32
        assert {x["symbol"] for x in admission}==set(SYMBOLS)
        assert {x["symbol"] for x in admission if x["admitted"]}==COMPATIBLE
        assert {x["symbol"] for x in report["semantic_ranking"]}==COMPATIBLE
        assert proc.returncode==0 and report["completed"] and report["integration"]["tests_passed"]
        assert report["integration"]["selected_symbol"]=="identities::One::one"
        assert not list(root.glob(".composer-upstream-*.tmp"))
        # The 33rd distinct real API must fail before building or publishing.
        overflow=root/"overflow"
        inv["approved_sources"].append(candidate("num-traits","0.2.19","ops::wrapping::WrappingShl::wrapping_shl","https://github.com/rust-num/num-traits","7ec3d41d39b28190ec1d42db38021107b3951f3a"))
        inventory.write_text(json.dumps(inv),encoding="utf-8")
        args[args.index(str(output))]=str(overflow)
        proc=run(str(binary),*args,timeout=30,require_success=False)
        print("LIMIT_EVIDENCE "+json.dumps(dict(exit=proc.returncode,stderr=proc.stderr[-2000:],output_absent=not overflow.exists(),unchanged=snapshot(target)==before)),flush=True)
        assert proc.returncode!=0 and "1-32" in proc.stderr and not overflow.exists() and snapshot(target)==before
if __name__=="__main__":
    main()