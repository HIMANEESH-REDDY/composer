"""Exact-head audit of the frozen behavioral cohort via existing GitHub Actions.

Never infer functional success from a green workflow or a static-analysis pass.
Requires gh with read access; only downloads evidence, never executes upstream code.
"""
import argparse
import concurrent.futures
import json
from pathlib import Path
import re
import subprocess
import tempfile

from test_heldout30_functional_coverage import constants_from_script, TESTS

GROUPS = {
    "anyhow": ({"anyhow": ("dtolnay/anyhow",)}, "composer-heldout30-anyhow-functional"),
    "hyperfine": ({"hyperfine": ("sharkdp/hyperfine",)}, "composer-heldout-hyperfine-{case}"),
    "standalone": (constants_from_script("test_heldout30_functional_standalone.py")["CASES"], "composer-heldout-standalone-{case}"),
    "workspace-root": (constants_from_script("test_heldout30_functional_workspace_root.py")["CASES"], "composer-heldout-workspace-root-{case}"),
    "virtual-members": (constants_from_script("test_heldout30_functional_virtual_members.py")["CASES"], "composer-heldout-virtual-{case}"),
    "extra": (constants_from_script("test_heldout30_functional_extra.py")["CASES"], "composer-heldout30-functional-{case}"),
    "nightly": ({"bitflags": ("bitflags/bitflags",)}, "composer-heldout30-nightly-{case}"),
}
PINNED = {row["repo"]: row["sha"] for row in json.loads(
    (TESTS / "heldout30_pins.json").read_text(encoding="utf-8"))["repos"]}
SOURCE_PIN = "976f1cdcdab3fab85301c38b28c28e6c5c503e9a"


def gh(repo, *args):
    result = subprocess.run(["gh", *args, "--repo", repo], capture_output=True,
                            text=True, encoding="utf-8", errors="replace", timeout=60)
    if result.returncode:
        raise RuntimeError(result.stderr[-500:])
    return result.stdout


def validate_record(log, target, scope):
    records = [json.loads(line[len("EVIDENCE_JSON "):])
               for line in log.splitlines() if line.startswith("EVIDENCE_JSON ")]
    if len(records) != 1:
        raise ValueError("missing or duplicate final evidence record")
    record = records[0]
    trials = record.get("successful_independent_trials")
    if (record.get("target") != target
            or record.get("pinned_target_commit") != PINNED[target]
            or record.get("pinned_upstream_commit") != SOURCE_PIN
            or record.get("upstream") != "https://github.com/TheAlgorithms/Rust.git"
            or record.get("verification_scope") != scope
            or record.get("negative_behavior_rejected") is not True
            or not isinstance(trials, list) or len(trials) != 3
            or any(t.get("verified") is not True for t in trials)
            or any(f"PASS held-out target {target} functional trial {i}/3" not in log
                   for i in (1, 2, 3))
            or "PASS wrong-function control rejected, no publication" not in log):
        raise ValueError("incomplete or mismatched behavioral evidence")
    return scope


def inspect_group(repo, sha, group):
    cases, artifact = GROUPS[group]
    rows = [{"target": value[0], "case": case, "workflow": group,
             "status": "not_observed"} for case, value in cases.items()]
    try:
        runs = json.loads(gh(repo, "run", "list", "--workflow",
                             f"heldout30-functional-{group}.yml", "--commit", sha,
                             "--limit", "10", "--json", "databaseId,headSha,status,conclusion"))
        matching = [r for r in runs if r["headSha"] == sha]
        if not matching:
            return rows
        run = matching[0]
        for row in rows:
            row.update(run_id=run["databaseId"], status=run["status"])
        if run["status"] != "completed":
            return rows
        detail = json.loads(gh(repo, "run", "view", str(run["databaseId"]),
                               "--json", "headSha,jobs"))
        if detail["headSha"] != sha:
            raise ValueError("workflow revision mismatch")
        for row in rows:
            case, target = row["case"], row["target"]
            jobs = [j for j in detail["jobs"]
                    if j["name"] == case or j["name"].startswith(case + " /")
                    or (group == "anyhow" and j["name"] == "behavioral-anyhow")]
            if len(jobs) != 1:
                row["status"] = "job_not_observed"
                continue
            row["status"] = jobs[0]["conclusion"] or "not_observed"
            if row["status"] != "success":
                continue
            row["status"] = "evidence_unverified"
            scope = ("selected_workspace_member_all_targets" if group == "virtual-members"
                     else "library_and_integration_tests" if group == "extra" and case == "bitflags"
                     else "all_targets")
            try:
                with tempfile.TemporaryDirectory(prefix="composer-cohort-evidence-") as tmp:
                    gh(repo, "run", "download", str(run["databaseId"]), "--name",
                       artifact.format(case=case), "--dir", tmp)
                    logs = list(Path(tmp).rglob("*.log"))
                    if len(logs) != 1 or logs[0].stat().st_size > 16 * 1024 * 1024:
                        raise ValueError("missing, ambiguous or oversized evidence log")
                    row["scope"] = validate_record(logs[0].read_text(
                        encoding="utf-8", errors="strict"), target, scope)
                    row["status"] = "verified"
            except (RuntimeError, ValueError, OSError, subprocess.TimeoutExpired) as exc:
                row["error"] = str(exc)[:500]
    except (RuntimeError, ValueError, OSError, subprocess.TimeoutExpired) as exc:
        for row in rows:
            row.update(status="observation_error", error=str(exc)[:500])
    return rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sha", required=True)
    parser.add_argument("--repo", default="KUNDURUHIMANEESHREDDY/composer")
    args = parser.parse_args()
    if not re.fullmatch(r"[a-f0-9]{40}", args.sha):
        parser.error("exact lowercase 40-character commit SHA required")
    if len(PINNED) != 30:
        raise SystemExit("frozen cohort no longer contains exactly 30 repositories")
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        attempts = [row for group_rows in pool.map(
            lambda g: inspect_group(args.repo, args.sha, g), GROUPS) for row in group_rows]
    if {r["target"] for r in attempts} != set(PINNED):
        raise SystemExit("workflow assignments do not match frozen cohort")
    by_target = {target: [r for r in attempts if r["target"] == target] for target in PINNED}
    full = [t for t, rows in by_target.items() if any(
        r["status"] == "verified" and r.get("scope") == "all_targets" for r in rows)]
    members = [t for t, rows in by_target.items() if any(
        r["status"] == "verified" and r.get("scope") == "selected_workspace_member_all_targets" for r in rows)]
    scoped = [t for t, rows in by_target.items() if any(
        r["status"] == "verified" and r.get("scope") == "library_and_integration_tests" for r in rows)]
    verified = set(full) | set(members) | set(scoped)
    print(json.dumps({"composer_sha": args.sha, "denominator": 30,
        "all_targets_verified": full, "selected_member_verified": members,
        "contract_only_verified": scoped, "unverified": sorted(set(PINNED) - verified),
        "attempts": attempts, "production_ready": False}, indent=2))
    return 0 if len(set(full) | set(members)) == 30 else 1


if __name__ == "__main__":
    raise SystemExit(main())
