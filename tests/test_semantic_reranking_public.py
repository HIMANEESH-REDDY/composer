"""Measure ranking independently of real-repository contract acceptance."""
import json
import os
import shutil
import tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact
from test_contract_driven_public import STRSIM, REVIEWED_PINS, candidate
from test_contract_driven_multicapability_public import snapshot
from test_semantic_retrieval_public import ORACLE, SYMBOLS

MODEL = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
RERANKER = Path(os.environ["COMPOSER_SEMANTIC_RERANKER"]).resolve()
CASES = [
    ("Compare two strings by shared adjacent character pairs", "sorensen_dice", ORACLE),
    ("Quantify overlap of bigrams between two character sequences", "sorensen_dice", ORACLE),
    ("Reward a shared leading substring when scoring approximate word matches", "jaro_winkler",
     """use cfg_if::ported_score;
#[test] fn independent_prefix_oracle() {
    assert_eq!(ported_score("abc", "abc"), 1.0);
    assert_eq!(ported_score("abc", "xyz"), 0.0);
    assert!((ported_score("MARTHA", "MARHTA") - 0.9611111111111111).abs() < 1e-12);
    assert!((ported_score("DIXON", "DICKSONX") - 0.8133333333333332).abs() < 1e-12);
}"""),
]
def main():
    records = []
    with tempfile.TemporaryDirectory(prefix="composer-rerank-real-") as temp:
        root = Path(temp)
        original = root / "original"
        url, sha = TARGET_REPOS["cfg-if"]
        clone_exact(url, sha, original)
        inventory = root / "inventory.json"
        inventory.write_text(json.dumps(dict(schema_version=2,
            approved_sources=[candidate("strsim", "0.11.1", sym, STRSIM, "76c5a900e6e12cfc605eee5ab6e36300384c8682") for sym in SYMBOLS],
            archive_sha256={"strsim@0.11.1": REVIEWED_PINS["strsim@0.11.1"]})), encoding="utf-8")
        for i, (query, expected, oracle) in enumerate(CASES):
            target, output = root / f"target{i}", root / f"result{i}"
            shutil.copytree(original, target, ignore=shutil.ignore_patterns(".git"))
            contract = "tests/composer_semantic.rs"
            (target / contract).parent.mkdir(exist_ok=True)
            (target / contract).write_text(oracle, encoding="utf-8")
            before = snapshot(target)
            args = ["compose-discovered-rust", query, str(target),
                    "--semantic-model", str(MODEL), "--semantic-reranker", str(RERANKER),
                    "--inventory", str(inventory), "--output", str(output), "--target-alias", "ported_score",
                    "--target-signature", "ported_score(&str,&str)->f64", "--contract-test", contract,
                    "--registry-cache", str(CACHE), "--license-reviewed"]
            proc = cli(*args, timeout=420, require_success=False)
            row = dict(query=query, expected=expected, exit=proc.returncode, original_preserved=snapshot(target)==before)
            if proc.returncode == 0:
                result = json.loads(proc.stdout)
                ranking = result["semantic_ranking"]
                row.update(ranking=ranking, embedding_top=max(ranking,key=lambda r:r["embedding_score"])["symbol"],
                    reranker_top=ranking[0]["symbol"], selected=result["integration"]["selected_symbol"],
                    attempts=result["integration"]["attempts"], tests_passed=result["integration"]["tests_passed"],
                    completed=result["completed"])
            else:
                row["error"] = proc.stderr[-2000:]
            print("CASE_EVIDENCE " + json.dumps(row), flush=True)
            records.append(row)
    ranking_pass = sum(r.get("reranker_top")==r["expected"] for r in records)
    integration_pass = sum(r.get("completed") and r.get("tests_passed") and r.get("selected")==r["expected"] and r["original_preserved"] for r in records if r.get("completed"))
    print("EVIDENCE_JSON " + json.dumps(dict(target=sha, cases=records, top1=ranking_pass, integrations=integration_pass)),flush=True)
    assert ranking_pass == integration_pass == len(CASES)
if __name__ == "__main__":
    main()