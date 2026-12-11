"""Repository-held-out ranking acceptance, frozen before the first replay.

None of the three source repositories occurs in the 27-query refinement corpus.
These are archive-verified scalar API retrieval tests, not behavioral integration
or an independently authored benchmark. No upstream code is executed.
"""
import json
import os
import tempfile
from pathlib import Path

from test_semantic_head_to_head_public import run_model
from test_contract_driven_public import candidate

# Checksums cross-checked against the local crates.io index; commit IDs are
# from the corresponding pinned archives' published .cargo_vcs_info.json.
SOURCES = [
    ("fuzzy-string-distance", "1.0.0", "https://github.com/Skeletonxf/fuzzy",
     "b7b5661732b5a70bd2e445d8824a726e160b29ad",
     "e34fa79f7483fc5200f747f725d66de991abab9d864f113f4eaa6e3b66bff2e7",
     ["levenshtein_distance", "levenshtein_distance_ignore_ascii_case",
      "local_levenshtein_distance", "local_levenshtein_distance_ignore_ascii_case"]),
    ("unicode-id-start", "1.5.0", "https://github.com/Boshen/unicode-id-start",
     "40f21b9f931a59b49a72eff3ec263028ed831d76",
     "0825d2e09dcae814a4273c1e1435979d414ede25b2ee235b1545da6682483765",
     ["is_id_start", "is_id_continue"]),
    ("unicode-bidi-mirroring", "0.4.0", "https://github.com/RazrFalcon/unicode-bidi-mirroring",
     "ba8e39b2a3b90d18d1dc2a1ddd1ee3a4a48fd63e",
     "5dfa6e8c60bb66d49db113e0125ee8711b7647b5579dc7f5f19c42357ed039fe",
     ["is_mirroring"]),
]

D = "ported(&str,&str)->usize"
C = "ported(char)->bool"
F = "fuzzy-string-distance"
U = "unicode-id-start"
M = "unicode-bidi-mirroring"
CASES = [
    (D, "Count the edits needed to transform the entire first string into the entire second string, respecting letter case", F, "levenshtein_distance", "edit"),
    (D, "Whole-string edit count where upper and lower ASCII letters compare equal", F, "levenshtein_distance_ignore_ascii_case", "edit"),
    (D, "Find the lowest edit cost for matching the first text to a region inside the second, keeping case distinctions", F, "local_levenshtein_distance", "edit"),
    (D, "Locate the best approximate substring match while treating ASCII capitalization as equivalent", F, "local_levenshtein_distance_ignore_ascii_case", "edit"),
    (D, "Measure substitutions insertions and deletions between complete inputs, with no substring search or case folding", F, "levenshtein_distance", "edit"),
    (D, "Case-insensitive ASCII distance between two full strings rather than a segment match", F, "levenshtein_distance_ignore_ascii_case", "edit"),
    (D, "Compare a pattern against its closest contiguous portion of a longer text without ignoring capitalization", F, "local_levenshtein_distance", "edit"),
    (D, "Minimum approximate fragment-matching edit count with ASCII letters normalized to lowercase", F, "local_levenshtein_distance_ignore_ascii_case", "edit"),
    (C, "Can this ASCII or Unicode character be the initial character of an identifier?", U, "is_id_start", "unicode"),
    (C, "Can this character appear in a variable name after the initial position?", U, "is_id_continue", "unicode"),
    (C, "Does this character have the bidirectional mirroring property for right-to-left rendering?", M, "is_mirroring", "unicode"),
    (C, "Test whether a letter or other permitted codepoint may open a Unicode identifier", U, "is_id_start", "unicode"),
    (C, "Determine whether a character may occur in the remainder of an identifier including digits", U, "is_id_continue", "unicode"),
    (C, "Determine if a symbol is visually reversed when displayed in a right-to-left context", M, "is_mirroring", "unicode"),
]

def main():
    model = Path(os.environ["COMPOSER_NIGHTJAR_MODEL"]).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="composer-repository-holdout-") as temp:
        root = Path(temp)
        inventory, cases = root / "inventory.json", root / "cases.json"
        inventory.write_text(json.dumps({
            "schema_version": 2,
            "approved_sources": [candidate(p,v,s,r,c) for p,v,r,c,h,syms in SOURCES for s in syms],
            "archive_sha256": {p+"@"+v:h for p,v,r,c,h,syms in SOURCES}
        }), encoding="utf-8")
        rows = [dict(signature=sig,query=q,expected_package=p,expected_symbol=s,
                     domain=d,split="repository_holdout") for sig,q,p,s,d in CASES]
        cases.write_text(json.dumps(rows), encoding="utf-8")
        result = run_model("repository_holdout", model, False, inventory, cases)
        assert result["total"] == len(CASES)
        assert all(len(r["ranking"]) >= 2 for r in result["rows"]), "no trivial single-candidate successes"
        print("REPOSITORY_HOLDOUT_SUMMARY " + json.dumps({
            "top1": result["top1"], "total": result["total"],
            "top2": sum(r["rank"] <= 2 for r in result["rows"]),
            "domains": result["domains"],
            "misses": [{"query":r["query"],"expected":r["expected_symbol"],"rank":r["rank"],"top":r["top"]}
                       for r in result["rows"] if r["rank"] != 1]
        }), flush=True)
        assert result["top1"] == len(CASES), "repository holdout gate not met"

if __name__ == "__main__":
    main()
