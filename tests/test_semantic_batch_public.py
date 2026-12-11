"""Live semantic batch acceptance over pinned public Rust code.

The reviewed inventory and contracts are fixed independently of the selector.
All third-party compilation is through Composer's offline Docker verifier.
"""
import json
import os
import shutil
import tempfile
from pathlib import Path

from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact
from test_contract_driven_public import STRSIM, REVIEWED_PINS, candidate
from test_contract_driven_multicapability_public import snapshot
from test_contract_batch_public import PINS as BATCH_PINS

FIRST = "tests/composer_semantic_jaro.rs"
SECOND = "tests/composer_semantic_pairs.rs"
FIRST_TEST = """use cfg_if::ported_similarity;
#[test] fn jaro_oracle() {
    assert_eq!(ported_similarity("abc", "abc"), 1.0);
    assert_eq!(ported_similarity("abc", "xyz"), 0.0);
    assert!((ported_similarity("MARTHA", "MARHTA") - 17.0 / 18.0).abs() < 1e-12);
}
"""
SECOND_TEST = """use cfg_if::{ported_pairs, ported_similarity};
#[test] fn pairs_and_composition_oracle() {
    assert_eq!(ported_pairs("abc", "abc"), 1.0);
    assert_eq!(ported_pairs("ab", "ac"), 0.0);
    assert_eq!(ported_pairs("abc", "abx"), 0.5);
    assert_eq!(ported_pairs("abcd", "abxy"), 1.0 / 3.0);
    assert!((ported_similarity("MARTHA", "MARHTA") + ported_pairs("ab", "ac") - 17.0 / 18.0).abs() < 1e-12);
}
"""

def main():
    model = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="composer-semantic-batch-") as temp:
        root = Path(temp)
        original = root / "original"
        url, sha = TARGET_REPOS["cfg-if"]
        clone_exact(url, sha, original)
        original_before = snapshot(original)
        target = root / "target"
        shutil.copytree(original, target, ignore=shutil.ignore_patterns(".git"))
        (target / FIRST).parent.mkdir(exist_ok=True)
        (target / FIRST).write_text(FIRST_TEST, encoding="utf-8")
        (target / SECOND).write_text(SECOND_TEST, encoding="utf-8")
        before = snapshot(target)
        inv = root / "inventory.json"
        inv.write_text(json.dumps(dict(schema_version=2,
            approved_sources=[candidate("strsim","0.11.1",s,STRSIM,"76c5a900e6e12cfc605eee5ab6e36300384c8682")
                for s in ["jaro", "sorensen_dice", "jaro_winkler"]],
            archive_sha256={k:BATCH_PINS[k] for k in ("strsim@0.11.1", "rustc-std-workspace-core@1.0.1")})), encoding="utf-8")
        plan = root / "plan.json"
        plan.write_text(json.dumps([
            dict(query="Jaro similarity without prefix weighting",target_alias="ported_similarity",
                target_signature="ported_similarity(&str,&str)->f64",contract_test=FIRST,api_kind="scalar"),
            dict(query="Compare strings by shared adjacent character pairs",target_alias="ported_pairs",
                target_signature="ported_pairs(&str,&str)->f64",contract_test=SECOND,api_kind="scalar")
        ]),encoding="utf-8")
        def args(path, output):
            return ["compose-discovered-batch",str(path),"--plan",str(plan),"--inventory",str(inv),
                "--output",str(output),"--registry-cache",str(CACHE),"--license-reviewed","--semantic-model",str(model)]
        output = root / "verified"
        result = json.loads(cli(*args(target,output),timeout=320).stdout)
        assert result["completed"] and result["integrations_verified"] == 2, result
        selected = [s["report"]["integration"]["selected_symbol"] for s in result["steps"]]
        assert selected == ["jaro","sorensen_dice"], selected
        assert all(s["report"]["semantic_ranking"] for s in result["steps"])
        assert "jaro_oracle ... ok" in result["steps"][-1]["verification"]["log_tail"]
        assert "pairs_and_composition_oracle ... ok" in result["steps"][-1]["verification"]["log_tail"]
        assert snapshot(target) == before and snapshot(original) == original_before
        assert all((output/k).read_bytes() == before[k] for k in (FIRST,SECOND))
        print("SEMANTIC_BATCH_PASS "+json.dumps({"selected":selected,"rankings":[s["report"]["semantic_ranking"] for s in result["steps"]]}),flush=True)
        bad = root / "bad-target"
        shutil.copytree(target,bad)
        (bad/SECOND).write_text(SECOND_TEST.replace('ported_pairs("abc", "abx"), 0.5','ported_pairs("abc", "abx"), 2.0'), encoding="utf-8")
        bad_before = snapshot(bad)
        rejected = root / "rejected"
        failure = cli(*args(bad,rejected),require_success=False,timeout=320)
        assert failure.returncode != 0 and "batch step 2 failed" in failure.stderr, failure.stderr
        assert not rejected.exists() and snapshot(bad) == bad_before
        assert not list(root.glob(".composer-contract-batch-*.tmp"))
        print("SEMANTIC_BATCH_ROLLBACK_PASS late independent contract failure; original preserved",flush=True)

if __name__ == "__main__":
    main()
