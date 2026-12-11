"""Query-only public registry discovery followed by reviewed behavioral reuse.

No upstream function/package is supplied to discovery. Only the previously
reviewed strsim release is eligible for execution in this benchmark.
"""
from __future__ import annotations

import json
import tempfile
from pathlib import Path

from test_pinned_public_multifile import CACHE, cli, clone_exact, run
from test_external_discovery_public import TARGET_URL, TARGET_SHA, verify_discovered_import


def main() -> None:
    run("docker", "image", "inspect", "rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-query-public-") as temp:
        root = Path(temp)
        output = root / "query-candidates.json"
        query = "jaro similarity"
        result = cli("discover-external-rust", query, "--registry-cache", str(CACHE),
                     "--limit", "5", "--exclude-owner", "KUNDURUHIMANEESHREDDY",
                     "--output", str(output))
        report = json.loads(result.stdout)
        assert report["function_name"] is None
        assert report["selection_mode"] == "query_ranked_scalar_api_suggestions_not_semantic_proof"
        candidates = json.loads(output.read_text(encoding="utf-8"))
        assert candidates == report["candidates"]
        print("QUERY_CANDIDATES " + json.dumps(candidates), flush=True)
        # Never execute novel candidates based on name ranking alone.
        reviewed = [c for c in candidates if c["package"] == "strsim"
                    and c["version_requirement"] == "0.11.1"
                    and c["upstream_repository"] == "https://github.com/rapidfuzz/strsim-rs"
                    and c["public_symbol"] == "jaro"]
        assert len(reviewed) == 1, "Reviewed matching candidate not discovered"
        target = root / "target"
        clone_exact(TARGET_URL, TARGET_SHA, target)
        verify_discovered_import(root, target, reviewed[0])
        print("EVIDENCE_JSON " + json.dumps({
            "query": query, "explicit_function": None, "candidates": len(candidates),
            "selected_reviewed_candidate": reviewed[0],
            "independent_contract_passed": True, "target_sha": TARGET_SHA,
            "limits": "Lexical scalar API ranking only; reviewed release and target-authored contract required; not general semantic autonomy."
        }), flush=True)


if __name__ == "__main__":
    main()
