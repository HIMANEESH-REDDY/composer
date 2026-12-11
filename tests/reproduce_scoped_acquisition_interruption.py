"""Interrupt a real, test-owned Git clone and verify scoped acquisition cleanup.

Windows diagnostic only. Requires psutil and an already built composer-repository
test executable containing live_scoped_pinned_acquisitions_are_unique_and_cleaned.
No upstream code is executed, and no production Git configuration is modified.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

import psutil

TEST = "tests::live_scoped_pinned_acquisitions_are_unique_and_cleaned"
REPOSITORY = "https://github.com/NitroBrain/gcd-calculator.git"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    if os.name != "nt":
        raise SystemExit("Windows-only diagnostic")
    if args.report.exists():
        raise SystemExit("Report already exists")
    log = args.report.with_suffix(".log")
    if log.exists():
        raise SystemExit("Log already exists")
    exe = args.exe.resolve(strict=True)
    executable_digest = hashlib.sha256(exe.read_bytes()).hexdigest()
    assert TEST in subprocess.check_output([str(exe), "--list"], text=True, timeout=10)
    root = Path(tempfile.mkdtemp(prefix="cg-interrupt-", dir=Path.home()))
    env = {**os.environ, "TEMP": str(root), "TMP": str(root)}
    start = time.monotonic()
    interruption = None
    with log.open("xb") as f:
        proc = subprocess.Popen(
            [str(exe), TEST, "--exact", "--ignored", "--nocapture"],
            env=env, stdout=f, stderr=subprocess.STDOUT,
        )
        parent = psutil.Process(proc.pid)
        while proc.poll() is None and time.monotonic() - start < 30 and interruption is None:
            try:
                for child in parent.children(recursive=False):
                    try:
                        cmd = child.cmdline()
                        if (child.name().lower() != "git.exe" or "clone" not in cmd
                                or REPOSITORY not in cmd):
                            continue
                        dest = Path(cmd[-1])
                        if not dest.is_relative_to(root) or not (dest / ".git/config").is_file():
                            continue
                        # Only this test-owned process and its descendants.
                        child.suspend()
                        terminated = False
                        try:
                            descendants = child.children(recursive=True)
                            for helper in reversed(descendants):
                                try:
                                    helper.kill()
                                except psutil.NoSuchProcess:
                                    pass
                            child.kill()
                            terminated = True
                        finally:
                            if not terminated:
                                try:
                                    child.resume()
                                except psutil.NoSuchProcess:
                                    pass
                        interruption = {
                            "kind": "git.exe", "operation": "clone reviewed repository",
                            "owned_test_process": True, "partial_git_config_observed": True,
                            "terminated_descendants": len(descendants),
                        }
                        print("INTERRUPTED_OWNED_PARTIAL_CLONE", flush=True)
                        break
                    except (psutil.NoSuchProcess, psutil.AccessDenied):
                        continue
            except psutil.NoSuchProcess:
                break
            time.sleep(0.005)
        try:
            exitcode = proc.wait(timeout=60)
        except subprocess.TimeoutExpired:
            # Do not terminate the constructor or an unrelated Git process.
            # Report this diagnostic as inconclusive and preserve its scratch.
            raise RuntimeError("owned test process did not finish within diagnostic bound")
    raw = log.read_bytes()
    text = raw.decode(errors="replace")
    leftovers = list(root.iterdir())
    result = {
        "scope": "Interrupted real Git clone through scoped acquisition test; no source execution",
        "test_executable_sha256": executable_digest,
        "interruption": interruption, "test_exit": exitcode,
        "observed_clone_failure": "CloneFailed" in text,
        "leftover_workspace_count": len(leftovers),
        "log_sha256": hashlib.sha256(raw).hexdigest(),
        "elapsed_seconds": round(time.monotonic() - start, 3),
    }
    result["passed"] = bool(
        interruption and exitcode != 0 and result["observed_clone_failure"] and not leftovers
    )
    if not leftovers:
        root.rmdir()
    with args.report.open("x", encoding="ascii") as f:
        json.dump(result, f, indent=2)
        f.write("\n")
    print(json.dumps(result), flush=True)
    return int(not result["passed"])


if __name__ == "__main__":
    raise SystemExit(main())
