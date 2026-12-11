"""Offline embedding retrieval followed by independent real-target tests.
Model path must be supplied explicitly; never download a model in this test.
"""
import json
import os
import shutil
import tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact
from test_contract_driven_public import STRSIM, REVIEWED_PINS, candidate
from test_contract_driven_multicapability_public import snapshot

MODEL = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
SYMBOLS = ["jaro", "jaro_winkler", "levenshtein", "sorensen_dice"]
ORACLE = """use cfg_if::ported_score;
#[test] fn independent_pair_oracle() {
    assert_eq!(ported_score("abc", "abc"), 1.0);
    assert_eq!(ported_score("ab", "ac"), 0.0);
    assert_eq!(ported_score("abc", "abx"), 0.5);
    assert_eq!(ported_score("abcd", "abxy"), 1.0 / 3.0);
}
"""
QUERY = "Compare two strings by shared adjacent character pairs"
def main():
    with tempfile.TemporaryDirectory(prefix="composer-semantic-real-") as temp:
        root = Path(temp)
        original = root / "original"
        url, sha = TARGET_REPOS["cfg-if"]
        clone_exact(url, sha, original)
        target = root / "target"
        shutil.copytree(original, target, ignore=shutil.ignore_patterns(".git"))
        contract = "tests/composer_pairs.rs"
        (target / contract).parent.mkdir(exist_ok=True)
        (target / contract).write_text(ORACLE, encoding="utf-8")
        before = snapshot(target)
        inventory = root / "inventory.json"
        inventory.write_text(json.dumps(dict(schema_version=2,
            approved_sources=[candidate("strsim", "0.11.1", sym, STRSIM, "76c5a900e6e12cfc605eee5ab6e36300384c8682") for sym in SYMBOLS],
            archive_sha256={"strsim@0.11.1": REVIEWED_PINS["strsim@0.11.1"]})), encoding="utf-8")
        output = root / "result"
        args = ["compose-discovered-rust", QUERY, str(target), "--semantic-model", str(MODEL),
                "--inventory", str(inventory), "--output", str(output), "--target-alias", "ported_score",
                "--target-signature", "ported_score(&str,&str)->f64", "--contract-test", contract,
                "--registry-cache", str(CACHE), "--license-reviewed"]
        result = json.loads(cli(*args, timeout=320).stdout)
        assert result["completed"] and result["integration"]["selected_symbol"] == "sorensen_dice", result
        assert result["integration"]["tests_passed"] and snapshot(target) == before
        ranking = result["semantic_ranking"]
        assert result["discovery"]["selection_mode"] == "offline_embedding_reviewed_pool"
        print("SEMANTIC_EVIDENCE " + json.dumps(dict(query=QUERY, target=sha, ranking=ranking,
            integration=result["integration"], original_preserved=True)), flush=True)
        assert len(ranking) == 3 and ranking[0]["symbol"] == "sorensen_dice", ranking
if __name__ == "__main__":
    main()