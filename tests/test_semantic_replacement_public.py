"""Evaluate a standard, no-remote-code code retriever against Composer's frozen semantic gate.

All three models use Composer's production semantic ranker and the same
archive-verified candidate corpus. No third-party Rust code executes.

The replacement gate is fixed before inference:
- candidate >= 13/19 top-1
- candidate development = 3/3
- candidate checksum = 5/5
- candidate unicode = 5/5
- candidate top-1 strictly exceeds NightJar and the existing BGE baseline
"""
from __future__ import annotations

import json
import os
import tempfile
from pathlib import Path

from test_contract_driven_public import candidate as reviewed_candidate
from test_semantic_head_to_head_public import replay_cases, run_model
from test_semantic_multidomain_public import SOURCES


def main() -> None:
    replacement_model = Path(os.environ["COMPOSER_REPLACEMENT_MODEL"]).resolve()
    nightjar_model = Path(os.environ["COMPOSER_NIGHTJAR_MODEL"]).resolve()
    baseline_model = Path(os.environ["COMPOSER_BASELINE_MODEL"]).resolve()

    with tempfile.TemporaryDirectory(prefix="composer-semantic-replacement-") as temp:
        root = Path(temp)
        inventory = root / "inventory.json"
        cases = root / "cases.json"
        inventory.write_text(
            json.dumps(
                {
                    "schema_version": 2,
                    "approved_sources": [
                        reviewed_candidate(package, version, symbol, repo, commit)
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
        rows = replay_cases()
        assert len(rows) == 19
        cases.write_text(json.dumps(rows), encoding="utf-8")

        replacement = run_model(
            "replacement", replacement_model, True, inventory, cases
        )
        nightjar = run_model("nightjar", nightjar_model, False, inventory, cases)
        baseline = run_model("baseline", baseline_model, True, inventory, cases)

    assert replacement["total"] == nightjar["total"] == baseline["total"] == 19
    assert replacement["top1"] >= 13, replacement
    assert replacement["splits"]["development"] == {"top1": 3, "total": 3}
    assert replacement["domains"]["checksum"] == {"top1": 5, "total": 5}
    assert replacement["domains"]["unicode"] == {"top1": 5, "total": 5}
    assert replacement["top1"] > nightjar["top1"], (
        replacement["top1"],
        nightjar["top1"],
    )
    assert replacement["top1"] > baseline["top1"], (
        replacement["top1"],
        baseline["top1"],
    )

    print(
        "EVIDENCE_JSON "
        + json.dumps(
            {
                "replacement_top1": replacement["top1"],
                "nightjar_top1": nightjar["top1"],
                "baseline_top1": baseline["top1"],
                "total": 19,
                "replacement_development_top1": replacement["splits"]["development"]["top1"],
                "replacement_checksum_top1": replacement["domains"]["checksum"]["top1"],
                "replacement_unicode_top1": replacement["domains"]["unicode"]["top1"],
                "replacement_source_context": True,
                "nightjar_source_context": False,
                "baseline_source_context": True,
                "replacement_passed_fixed_gate": True,
            },
            sort_keys=True,
        ),
        flush=True,
    )


if __name__ == "__main__":
    main()
