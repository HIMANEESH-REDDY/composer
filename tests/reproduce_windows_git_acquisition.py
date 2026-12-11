"""Reproduce Windows Git acquisition path limits using only a local authored fixture.

The production HTTPS-only transport policy is unchanged. File transport is allowed
only for this test process to eliminate network and upstream code as variables.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import time

FILES = {
    "README.md": b"First-party sensor fixture\n",
    "src/gcd_calculator/gcd.py": b"def gcd(a, b):\n    while b:\n        a,b=b,a%b\n    return a\n",
    "setup.py": b"# static fixture, never executed\n",
    "LICENSE": b"First-party diagnostic fixture\n",
}
SUFFIX = "gcd-calculator-00000000-0000-0000-0000-000000000000"


def run_probe(root):
    env = dict(os.environ)
    for key in (
        "GIT_CONFIG_PARAMETERS", "GIT_CONFIG_COUNT", "GIT_EXTERNAL_DIFF",
        "GIT_TEMPLATE_DIR", "GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR",
        "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CEILING_DIRECTORIES", "GIT_SSH", "GIT_SSH_COMMAND", "GIT_CONFIG",
    ):
        env.pop(key, None)
    env.update(
        GIT_TERMINAL_PROMPT="0", GIT_ASKPASS="", GIT_CONFIG_NOSYSTEM="1",
        GIT_ATTR_NOSYSTEM="1", GIT_CONFIG_GLOBAL="NUL", GIT_ALLOW_PROTOCOL="file",
        GIT_AUTHOR_DATE="2026-12-07T00:00:00Z", GIT_COMMITTER_DATE="2026-12-07T00:00:00Z",
    )

    def run(args, cwd, longpaths=True):
        return subprocess.run(
            ["git", "-c", "core.fsmonitor=false", "-c", "core.untrackedCache=false",
             "-c", "core.longpaths=" + str(longpaths).lower(), *args],
            cwd=cwd, env=env, capture_output=True, timeout=30,
        )

    def check(args, cwd):
        p = run(args, cwd)
        if p.returncode:
            raise RuntimeError("fixture Git command failed: " + str(p.returncode))
        return p.stdout.strip()

    source = root / "source"
    source.mkdir()
    check(["init", "-q", "-b", "main"], source)
    for name, content in FILES.items():
        path = source / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)
    check(["add", "--all"], source)
    check(["-c", "user.name=Composer Fixture", "-c", "user.email=fixture@example.invalid",
           "commit", "-qm", "fixture"], source)
    pin = check(["rev-parse", "HEAD"], source).decode()
    tree = check(["rev-parse", "HEAD^{tree}"], source).decode()

    def sanitize(data):
        return data.decode("utf-8", errors="replace").replace(str(root), "<fixture-root>").replace(
            root.as_posix(), "<fixture-root>"
        )

    rows = []
    def trial(length, mode, number):
        base = root / f"p{length}-{mode}-{number}"
        base.mkdir()
        padding = length - len(str(base)) - len(SUFFIX) - 2
        if not 1 <= padding <= 220:
            raise ValueError("fixture root unsuitable for exact destination length")
        parent = base / ("x" * padding)
        parent.mkdir()
        target = parent / SUFFIX
        assert len(str(target).encode("utf-16-le")) // 2 == length
        relative = mode == "relative"
        longpaths = mode != "absolute-disabled"
        cwd = parent if relative else root
        arg = target.name if relative else str(target)
        started = time.monotonic()
        result = run([
            "-c", "http.lowSpeedLimit=1024", "-c", "http.lowSpeedTime=30",
            "-c", "http.followRedirects=false", "-c", "protocol.ext.allow=never",
            "clone", "--depth", "1", "--no-tags", "--no-recurse-submodules",
            "--", source.as_uri(), arg,
        ], cwd, longpaths)
        row = {
            "destination_utf16_units": length, "mode": mode, "repeat": number,
            "longpaths": longpaths, "clone_exit": result.returncode,
            "elapsed_ms": round((time.monotonic() - started) * 1000),
            "stderr": sanitize(result.stderr), "integrity_verified": False,
        }
        if result.returncode == 0:
            # Reproduce the subsequent pinned fetch and detached checkout.
            steps = []
            for command in [
                ["fetch", "--depth=1", "--no-tags", "origin", pin],
                ["checkout", "--detach", pin],
                ["rev-parse", "--verify", "HEAD^{commit}"],
                ["rev-parse", "--verify", "HEAD^{tree}"],
            ]:
                p = run(["-C", str(target), *command], root, longpaths)
                steps.append({"command": command[0], "exit": p.returncode,
                              "stderr": sanitize(p.stderr)})
                if command[0] == "rev-parse":
                    steps[-1]["observed"] = p.stdout.strip().decode(errors="replace")
            row["pinned_steps"] = steps
            actual = {}
            for name, expected in FILES.items():
                p = run(["-C", str(target), "show", "HEAD:" + name], root, longpaths)
                actual[name] = p.returncode == 0 and p.stdout == expected and (target / name).read_bytes() == expected
            row["file_checks"] = actual
            row["integrity_verified"] = (
                all(s["exit"] == 0 for s in steps)
                and steps[2]["observed"] == pin and steps[3]["observed"] == tree
                and all(actual.values())
            )
        rows.append(row)
        print(length, mode, number, result.returncode, row["integrity_verified"], flush=True)

    for length in (194, 230, 252, 265):
        for mode in ("absolute", "relative", "absolute-disabled"):
            trial(length, mode, 1)
    for n in (2, 3):
        trial(252, "absolute", n)
        trial(194, "absolute", n)

    deep = [r for r in rows if r["destination_utf16_units"] == 252 and r["mode"] == "absolute"]
    short = [r for r in rows if r["destination_utf16_units"] == 194 and r["mode"] == "absolute"]
    reproduced = all(r["clone_exit"] != 0 and "$GIT_DIR' too big" in r["stderr"] for r in deep)
    controlled_recovery = all(r["integrity_verified"] for r in short)
    return {
        "scope": "First-party offline Git fixture; no new upstream execution or construction",
        "git_version": subprocess.check_output(["git", "--version"], text=True).strip(),
        "fixture_commit": pin, "fixture_tree": tree,
        "fixture_files": {k: hashlib.sha256(v).hexdigest() for k, v in FILES.items()},
        "cases": rows, "reproduced_at_252_three_times": reproduced,
        "short_path_verified_three_times": controlled_recovery,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    if os.name != "nt":
        raise SystemExit("Windows-only diagnostic")
    if args.report.exists():
        raise SystemExit("Report already exists; refusing overwrite")
    root = Path(tempfile.mkdtemp(prefix="cg-", dir=Path.home()))
    def remove_readonly(function, path, exc):
        if not isinstance(exc[1], PermissionError):
            raise exc[1]
        os.chmod(path, stat.S_IWRITE)
        function(path)

    try:
        result = run_probe(root)
    finally:
        # Only the fresh directory created above. Git marks pack files read-only
        # on Windows; clear that attribute only within this authored fixture.
        shutil.rmtree("\\\\?\\" + str(root), onerror=remove_readonly)
    result["fixture_cleanup_verified"] = not root.exists()
    with args.report.open("x", encoding="ascii") as f:
        json.dump(result, f, indent=2, ensure_ascii=True)
        f.write("\n")
    print("REPORT_SHA256", hashlib.sha256(args.report.read_bytes()).hexdigest(), flush=True)
    return int(not (result["reproduced_at_252_three_times"] and result["short_path_verified_three_times"]))


if __name__ == "__main__":
    raise SystemExit(main())
