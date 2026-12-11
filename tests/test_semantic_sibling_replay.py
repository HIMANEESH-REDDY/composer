"""NightJar regression replay with a fixed second set of unseen phrasings.

No third-party code runs. The reviewed API inventory is unchanged. The fresh
set is query-held-out, not an independently authored or repository-held-out set.
"""
import json
import os
import tempfile
from pathlib import Path

from test_semantic_head_to_head_public import run_model, replay_cases, S, B, C
from test_semantic_multidomain_public import SOURCES
from test_contract_driven_public import candidate

FRESH = [
    (S, "Reward overlapping consecutive character pairs in two strings", "strsim", "sorensen_dice", "string"),
    (S, "Express the cost of transforming one spelling into another as a fraction of the larger length, then invert it", "strsim", "normalized_levenshtein", "string"),
    (S, "Measure approximate name matching with a limited search range and half the number of out-of-order matches", "strsim", "jaro", "string"),
    (S, "Give extra credit for an identical opening substring when the underlying alignment is already close", "strsim", "jaro_winkler", "string"),
    (B, "Obtain a cyclic redundancy check compatible with the standard ZIP file checksum", "crc32fast", "hash", "checksum"),
    (B, "Compute the zlib checksum combining a cumulative byte sum and a cumulative sum of sums", "adler2", "adler32_slice", "checksum"),
    (C, "Determine if a scalar value can legally open a variable name under Unicode identifier rules", "unicode-ident", "is_xid_start", "unicode"),
    (C, "Test whether a codepoint is allowed in the tail of a Unicode variable name", "unicode-ident", "is_xid_continue", "unicode"),
]

def main():
    model = Path(os.environ["COMPOSER_NIGHTJAR_MODEL"]).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="composer-sibling-replay-") as temp:
        root = Path(temp)
        inventory = root / "inventory.json"
        cases = root / "cases.json"
        inventory.write_text(json.dumps({
            "schema_version": 2,
            "approved_sources": [candidate(p,v,s,r,c) for p,v,r,c,h,syms in SOURCES for s in syms],
            "archive_sha256": {p+"@"+v:h for p,v,r,c,h,syms in SOURCES}
        }), encoding="utf-8")
        rows = replay_cases() + [
            dict(signature=sig, query=q, expected_package=p, expected_symbol=s, domain=d, split="fresh")
            for sig,q,p,s,d in FRESH
        ]
        cases.write_text(json.dumps(rows), encoding="utf-8")
        result = run_model("nightjar_sibling", model, False, inventory, cases)
        old = [r for r in result["rows"] if r["split"] != "fresh"]
        fresh = [r for r in result["rows"] if r["split"] == "fresh"]
        summary = {
            "original_top1": sum(r["rank"] == 1 for r in old),
            "original_total": len(old),
            "fresh_top1": sum(r["rank"] == 1 for r in fresh),
            "fresh_total": len(fresh),
            "original_checksum_top1": sum(r["domain"] == "checksum" and r["rank"] == 1 for r in old),
            "misses": [{k:r[k] for k in ("query","expected_symbol","rank","top","split")} for r in result["rows"] if r["rank"] != 1],
        }
        print("SIBLING_SUMMARY " + json.dumps(summary), flush=True)
        # Record evidence even when the aspirational strict gate fails.
        assert summary["original_top1"] == 19 and summary["fresh_top1"] == len(FRESH), summary

if __name__ == "__main__":
    main()
