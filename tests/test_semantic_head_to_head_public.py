"""Fair NightJar-vs-BGE semantic ranking replay through Composer's production ranker.

No third-party Rust code is executed. Both models see the same archive-verified
reviewed candidate corpus and the same 19 fixed queries. Acceptance requires
NightJar to beat the existing BGE encoder overall, retain all development
queries, and resolve all CRC32/Adler32 checksum contrasts.
"""
from __future__ import annotations

import json
import os
import subprocess
import tempfile
from pathlib import Path

from test_contract_driven_public import candidate
from test_pinned_public_multifile import CACHE, ROOT
from test_semantic_multidomain_public import CASES, SOURCES

S = "ported(&str,&str)->f64"
B = "ported(&[u8])->u32"
C = "ported(char)->bool"

HOLDOUT = [
    (S, "Score two texts by the proportion of neighboring letter pairs they have in common", "strsim", "sorensen_dice", "string"),
    (S, "Return a similarity in the unit interval based on the fewest insertions, deletions and substitutions", "strsim", "normalized_levenshtein", "string"),
    (S, "Match nearby characters while accounting for transpositions without a prefix bonus", "strsim", "jaro", "string"),
    (S, "Increase a transposition-aware similarity score when the beginning of both words matches", "strsim", "jaro_winkler", "string"),
    (B, "Calculate a 32-bit integrity check with the polynomial used in gzip", "crc32fast", "hash", "checksum"),
    (B, "Compute the checksum formed from two running sums modulo 65521", "adler2", "adler32_slice", "checksum"),
    (C, "Can this character occupy the first position of a Unicode identifier?", "unicode-ident", "is_xid_start", "unicode"),
    (C, "Can this character occur after the first character in a Unicode identifier, including digits?", "unicode-ident", "is_xid_continue", "unicode"),
]

CONTRAST = [
    (S, "Compare transposed letters using matching windows and divide the transposition count by two", "strsim", "jaro", "string"),
    (S, "Prefer the same leading letters, but only boost an already high base matching score", "strsim", "jaro_winkler", "string"),
    (S, "Ignore isolated matching letters unless the neighboring two-letter fragments overlap", "strsim", "sorensen_dice", "string"),
    (S, "Convert the minimum single-character edit count to similarity relative to the longer string", "strsim", "normalized_levenshtein", "string"),
    (B, "Compute the reflected IEEE 32-bit polynomial checksum rather than an additive checksum", "crc32fast", "hash", "checksum"),
    (B, "Compute a two-accumulator modular checksum whose empty-buffer value is one", "adler2", "adler32_slice", "checksum"),
    (C, "Check the Unicode property for starting a programming identifier, not its continuation", "unicode-ident", "is_xid_start", "unicode"),
    (C, "Check the Unicode continuation property that permits combining marks and decimal digits", "unicode-ident", "is_xid_continue", "unicode"),
]


def replay_cases() -> list[dict[str, str]]:
    domain_map = {
        "approximate matching": "string",
        "data integrity": "checksum",
        "language tooling": "unicode",
    }
    rows = [
        {
            "signature": signature,
            "query": query,
            "expected_package": package,
            "expected_symbol": symbol,
            "domain": domain_map[domain],
            "split": "development",
        }
        for domain, query, signature, package, symbol, _body in CASES
    ]
    rows.extend(
        {
            "signature": signature,
            "query": query,
            "expected_package": package,
            "expected_symbol": symbol,
            "domain": domain,
            "split": "holdout",
        }
        for signature, query, package, symbol, domain in HOLDOUT
    )
    rows.extend(
        {
            "signature": signature,
            "query": query,
            "expected_package": package,
            "expected_symbol": symbol,
            "domain": domain,
            "split": "contrast",
        }
        for signature, query, package, symbol, domain in CONTRAST
    )
    assert len(rows) == 19
    assert sum(row["domain"] == "checksum" for row in rows) == 5
    return rows


def run_model(label: str, model: Path, source_context: bool, inventory: Path, cases: Path) -> dict:
    env = os.environ.copy()
    env.update(
        COMPOSER_SEMANTIC_EVAL_MODEL=str(model.resolve()),
        COMPOSER_SEMANTIC_EVAL_REGISTRY=str(CACHE.resolve()),
        COMPOSER_SEMANTIC_EVAL_INVENTORY=str(inventory.resolve()),
        COMPOSER_SEMANTIC_EVAL_CASES=str(cases.resolve()),
        COMPOSER_SEMANTIC_EVAL_SOURCE_CONTEXT="1" if source_context else "0",
        CARGO_BUILD_JOBS="1",
    )
    proc = subprocess.run(
        [
            "cargo", "test", "--locked", "--offline", "--jobs", "1",
            "-p", "composer-integration", "--lib",
            "semantic_retrieval::replay_tests::semantic_rank_replay_from_env",
            "--", "--exact", "--ignored", "--nocapture",
        ],
        cwd=ROOT,
        env=env,
        text=True,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        timeout=1800,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"{label} replay failed ({proc.returncode})\n"
            f"stdout={proc.stdout[-10000:]}\n"
            f"stderr={proc.stderr[-10000:]}"
        )
    evidence = [
        line.split("SEMANTIC_REPLAY_EVIDENCE ", 1)[1]
        for line in proc.stdout.splitlines()
        if "SEMANTIC_REPLAY_EVIDENCE " in line
    ]
    if len(evidence) != 1:
        raise RuntimeError(f"{label} emitted {len(evidence)} evidence rows")
    result = json.loads(evidence[0])
    for line in proc.stdout.splitlines():
        if "SEMANTIC_SESSION_EVIDENCE " in line:
            print(line[line.index("SEMANTIC_SESSION_EVIDENCE "):], flush=True)
    print(f"{label.upper()}_EVIDENCE " + json.dumps(result, sort_keys=True), flush=True)
    return result


def main() -> None:
    nightjar = Path(os.environ["COMPOSER_NIGHTJAR_MODEL"])
    baseline = Path(os.environ["COMPOSER_BASELINE_MODEL"])
    with tempfile.TemporaryDirectory(prefix="composer-semantic-head-to-head-") as temp:
        root = Path(temp)
        inventory = root / "inventory.json"
        cases = root / "cases.json"
        inventory.write_text(
            json.dumps(
                {
                    "schema_version": 2,
                    "approved_sources": [
                        candidate(package, version, symbol, repo, commit)
                        for package, version, repo, commit, _archive, symbols in SOURCES
                        for symbol in symbols
                    ],
                    "archive_sha256": {
                        package + "@" + version: archive
                        for package, version, _repo, _commit, archive, _symbols in SOURCES
                    },
                }
            ),
            encoding="utf-8",
        )
        cases.write_text(json.dumps(replay_cases()), encoding="utf-8")

        nightjar_result = run_model("nightjar", nightjar, False, inventory, cases)
        baseline_result = run_model("baseline", baseline, True, inventory, cases)

    assert nightjar_result["total"] == baseline_result["total"] == 19
    assert nightjar_result["splits"]["development"] == {"top1": 3, "total": 3}
    assert nightjar_result["domains"]["checksum"] == {"top1": 5, "total": 5}
    assert nightjar_result["top1"] > baseline_result["top1"], (
        nightjar_result["top1"],
        baseline_result["top1"],
    )
    print(
        "EVIDENCE_JSON "
        + json.dumps(
            {
                "nightjar_top1": nightjar_result["top1"],
                "baseline_top1": baseline_result["top1"],
                "total": 19,
                "nightjar_checksum_top1": nightjar_result["domains"]["checksum"]["top1"],
                "baseline_checksum_top1": baseline_result["domains"]["checksum"]["top1"],
                "nightjar_development_top1": nightjar_result["splits"]["development"]["top1"],
                "nightjar_source_context": False,
                "baseline_source_context": True,
                "nightjar_outperforms_baseline": True,
            },
            sort_keys=True,
        ),
        flush=True,
    )


if __name__ == "__main__":
    main()
