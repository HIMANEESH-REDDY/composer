"""Real local LLM query inference followed by pinned upstream compiler admission.

Requires explicitly selected local model, cached reviewed archives and Docker.
No upstream code runs on the host. The compiler rejection is mandatory;
semantic ranking alone or a later behavioral rejection cannot pass this gate.
"""
import argparse
import json
import os
import shutil
import tempfile
from pathlib import Path

from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run
from test_contract_driven_public import candidate
from test_contract_driven_multicapability_public import snapshot

MODEL = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
PINS = {
    "num-traits@0.2.19": "071dfc062690e90b734c0b2273ce72ad0ffa95f0c74596bc250dcfd960262841",
    "autocfg@1.5.1": "f2032f911046de80f0a198e0901378627c33f59ea0ac00e363d481118bd70a53",
    "rustc-std-workspace-core@1.0.1": "aa9c45b374136f52f2d6311062c7146bff20fec063c3f5d46a410bd937746955",
}
GOOD = "ops::mul_add::MulAdd::mul_add"
BAD = "ops::mul_add::MulAddAssign::mul_add_assign"

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("model")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    run("docker", "image", "inspect", "rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-compiler-admission-") as temp:
        root = Path(temp)
        original = root / "original"
        url, sha = TARGET_REPOS["cfg-if"]
        clone_exact(url, sha, original)
        target = root / "target"
        shutil.copytree(original, target, ignore=shutil.ignore_patterns(".git"))
        contract = "tests/composer_admission.rs"
        (target / contract).parent.mkdir(exist_ok=True)
        (target / contract).write_text(
            "use cfg_if::ported;\n#[test] fn independent_contract() { "
            "assert_eq!(ported(4,5,6),26); assert_eq!(ported(0,9,3),3); "
            "assert_eq!(ported(7,2,0),14); }\n", encoding="utf-8")
        before = snapshot(target)
        original_before = snapshot(original)
        inventory = root / "inventory.json"
        inventory.write_text(json.dumps({
            "schema_version": 2,
            "approved_sources": [
                candidate("num-traits", "0.2.19", s,
                          "https://github.com/rust-num/num-traits",
                          "7ec3d41d39b28190ec1d42db38021107b3951f3a")
                for s in (BAD, GOOD)
            ],
            "archive_sha256": PINS,
        }), encoding="utf-8")
        output = root / "result"
        print("Starting compiler admission against pinned cfg-if and num-traits", flush=True)
        proc = run(str(binary), "compose-discovered-rust",
                   "Provide one reusable Rust function that multiplies an unsigned integer by a second integer and adds a third, returning the combined result",
                   "--infer-query-model", args.model,
                   str(target), "--api-kind", "trait", "--semantic-model", str(MODEL),
                   "--semantic-compiler-filter", "--inventory", str(inventory),
                   "--output", str(output), "--target-alias", "ported",
                   "--target-signature", "ported(u32,u32,u32)->u32",
                   "--contract-test", contract, "--registry-cache", str(CACHE),
                   "--license-reviewed", "--no-default-features",
                   timeout=720, require_success=False)
        if proc.returncode:
            raise RuntimeError(f"Compiler admission CLI failed: {proc.stderr[-6000:]}")
        result = json.loads(proc.stdout)
        assert result["application_verified"] is False
        inferred = result["inferred"]
        assert inferred["application_verified"] is False
        assert inferred["query"] and inferred["capability"]["id"]
        assert all(d["status"] == "planned" for d in inferred["architecture"]["decisions"])
        print("INFERRED_QUERY " + json.dumps({"query":inferred["query"],"capability":inferred["capability"]["id"]}), flush=True)
        report = result["component"]
        admission = {r["symbol"]: r["admitted"] for r in report["compiler_admission"]}
        ranking = [r["symbol"] for r in report["semantic_ranking"]]
        integration = report["integration"]
        unchanged = snapshot(target) == before and snapshot(original) == original_before
        print("ADMISSION_EVIDENCE " + json.dumps(dict(admission=admission, ranking=ranking,
              integration=integration, original_preserved=unchanged)), flush=True)
        assert admission == {BAD: False, GOOD: True}, admission
        assert ranking == [GOOD], ranking
        assert report["completed"] and integration["tests_passed"], report
        assert integration["selected_symbol"] == GOOD and unchanged

if __name__ == "__main__":
    main()
