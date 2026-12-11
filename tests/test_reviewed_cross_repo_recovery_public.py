"""Three repeated real-repository recoveries with independently pinned archives.

The Git checkouts establish candidate identity and license evidence, not
cryptographic correspondence between a Git commit and a registry release.
"""
import json
import tempfile
from pathlib import Path
from test_external_recovery_public import (
    UPSTREAM_ONE, UPSTREAM_TWO, TARGET, BAD, GOOD, CONTRACT,
    candidate, create_target, fetch_real_crates,
)
from test_contract_driven_public import REVIEWED_PINS
from test_pinned_public_multifile import CACHE, cli, clone_exact, run
from test_contract_driven_multicapability_public import snapshot

def main():
    run("docker", "image", "inspect", "rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-reviewed-recovery-") as temp:
        root = Path(temp)
        original = root / "trigram"
        clone_exact(*TARGET, original)
        for repo, name in [(UPSTREAM_ONE, "strsim"), (UPSTREAM_TWO, "textdistance")]:
            checkout = root / name
            clone_exact(*repo, checkout)
            assert (checkout / "LICENSE").is_file()
        fetch_real_crates(original, root)
        pins = root / "pins.json"
        pins.write_text(json.dumps({
            key: REVIEWED_PINS[key] for key in ("strsim@0.11.1", "textdistance@1.1.1")
        }), encoding="utf-8")
        cases = root / "candidates.json"
        cases.write_text(json.dumps([
            candidate(UPSTREAM_ONE, "strsim", "levenshtein", "0.11.1"),
            BAD,
            dict(GOOD, version_requirement="1.1.1"),
        ]), encoding="utf-8")
        original_before = snapshot(original)
        for trial in range(1, 4):
            target, _ = create_target(original, root, f"reviewed-{trial}")
            before = snapshot(target)
            output = root / f"out-{trial}"
            args = ["recover-external-rust-crate", str(target),
                    "--output", str(output), "--candidates-json", str(cases),
                    "--target-alias", "ported_jaro", "--contract-test", CONTRACT,
                    "--registry-cache", str(CACHE), "--reviewed-archive-pins",
                    str(pins), "--license-reviewed"]
            report = json.loads(cli(*args, timeout=1000).stdout)
            assert report["completed"] and report["tests_passed"]
            assert report["selected_package"] == "textdistance"
            attempts = report["attempts"]
            assert [a["status"] for a in attempts] == ["rejected", "rejected", "verified"], attempts
            assert "compilation_failure_reported" in attempts[0]["explanation"], attempts
            assert "behavioral_failure_reported" in attempts[1]["explanation"], attempts
            proof = json.loads((output / "composer-recovery-evidence.json").read_text(encoding="utf-8"))
            assert proof["reviewed_archive_verified"] and proof["network_disabled"]
            assert proof["registry_checksum"] == REVIEWED_PINS["textdistance@1.1.1"]
            assert snapshot(target) == before and snapshot(original) == original_before
            assert not list(root.glob(".composer-recovery-*.tmp"))
            print("TRIAL_EVIDENCE " + json.dumps({"trial": trial, "attempts": attempts,
                  "reviewed_archive_verified": True, "original_preserved": True}), flush=True)
        print("PASS 3/3 cross-repository recovery trials", flush=True)

if __name__ == "__main__":
    main()
