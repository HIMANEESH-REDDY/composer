"""Independent, model-only input acceptance for Composer's bounded LLM construction.

Usage: python tests/test_live_llm_construction.py target/debug/composer.exe qwen3.5:0.8b
No expected answers or database values are sent to the model.
"""
import argparse
import concurrent.futures
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import traceback
import urllib.request
from urllib.error import HTTPError


def run(binary, model, args):
    proc = subprocess.run([str(binary), *args, "--provider", "ollama", "--model", model],
                          capture_output=True, text=True, timeout=300)
    if proc.returncode:
        raise RuntimeError(proc.stderr.strip() or proc.stdout.strip())
    return proc.stdout


def architecture(binary, model, root):
    output = root / "architecture.json"
    requirement = "Build a library catalog and a reservation service; reservations depend on the catalog."
    run(binary, model, ["compose-inferred", requirement, "--discover-public", "--output", str(output)])
    result = json.loads(output.read_text(encoding="utf-8"))
    nodes = result["intent"]["capabilities"]
    source = [n for n in nodes if "reserv" in n["id"]]
    target = [n for n in nodes if "catalog" in n["id"]]
    assert len(source) == len(target) == 1, nodes
    assert target[0]["id"] in source[0]["depends_on"], nodes
    assert result["execution"] is None
    assert result["unresolved_decisions"]
    return {"capabilities": [n["id"] for n in nodes], "unresolved": len(result["unresolved_decisions"])}


def fullstack(binary, model, root):
    initial = root / "initial.json"
    initial.write_text(json.dumps({"balance": 10}), encoding="utf-8")
    output = root / "draft.json"
    requirement = (
        "Build a tiny credit ledger. Track integer balance. "
        "Operation add_credit accepts integer amount, increases balance by amount and returns the new balance. "
        "Operation read_balance has no arguments, does not change balance, and returns balance."
    )
    run(binary, model, ["draft-inferred-fullstack", requirement, "--initial", str(initial),
                        "--output", str(output)])
    result = json.loads(output.read_text(encoding="utf-8"))
    draft = result["draft"]
    assert not draft["independently_verified"] and not draft["execution_authorized"]
    allowed = {"server.py", "client.mts", "schema.sql", "schema.json", "openapi.json",
               "component_0.py", "component_1.py"}
    assert set(draft["files"]) == allowed, (sorted(draft["files"]), sorted(allowed))
    for name, source in draft["files"].items():
        (root / name).write_text(source, encoding="utf-8")
    db = root / "state.sqlite"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def start():
        child = subprocess.Popen([sys.executable, str(root / "server.py"), "--database", str(db)],
                                 cwd=root, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        with concurrent.futures.ThreadPoolExecutor() as pool:
            future = pool.submit(child.stdout.readline)
            try:
                port = int(future.result(timeout=10))
                return child, port
            except Exception:
                child.kill()
                child.wait()
                raise

    def stop(child):
        child.terminate()
        child.wait(timeout=5)
        child.stdout.close()
        child.stderr.close()

    def post(port, route, data):
        req = urllib.request.Request(f"http://127.0.0.1:{port}/api/{route}",
                                     data=json.dumps(data).encode(),
                                     headers={"Content-Type": "application/json"})
        with opener.open(req, timeout=5) as response:
            return json.load(response)

    def expect(port, route, data, wanted):
        observed = post(port, route, data)
        assert observed == wanted, {"route": route, "input": data, "observed": observed, "expected": wanted}

    child, port = start()
    try:
        expect(port, "read_balance", {}, {"balance": 10, "result": 10})
        expect(port, "add_credit", {"amount": 7}, {"balance": 17, "result": 17})
        expect(port, "add_credit", {"amount": 3}, {"balance": 20, "result": 20})
        try:
            post(port, "add_credit", {"wrong": 100})
            raise AssertionError("invalid argument accepted")
        except HTTPError as error:
            assert error.code == 400
        expect(port, "read_balance", {}, {"balance": 20, "result": 20})
    finally:
        stop(child)
    child, port = start()
    try:
        expect(port, "read_balance", {}, {"balance": 20, "result": 20})
    finally:
        stop(child)
    with closing(sqlite3.connect(db)) as conn:
        assert conn.execute("select balance from application_state").fetchall() == [(20,)]
    return {"assertions": 7, "scope": "HTTP, invalid argument, persistence, restart"}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("model")
    parser.add_argument("--only", choices=("architecture", "fullstack"))
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    failures = 0
    for check in (architecture, fullstack):
        if args.only and args.only != check.__name__:
            continue
        with tempfile.TemporaryDirectory(prefix="composer-llm-acceptance-") as temp:
            try:
                evidence = check(binary, args.model, Path(temp))
                print(json.dumps({"model": args.model, "check": check.__name__, "passed": True,
                                  "evidence": evidence}), flush=True)
            except Exception as error:
                failures += 1
                print(json.dumps({"model": args.model, "check": check.__name__, "passed": False,
                                  "error": str(error), "traceback": traceback.format_exc()}), flush=True)
                if check is fullstack and (Path(temp) / "draft.json").is_file():
                    draft_result = json.loads((Path(temp) / "draft.json").read_text(encoding="utf-8"))
                    print(json.dumps({"generated_specification": draft_result["specification"]}), flush=True)
    return int(failures != 0)


if __name__ == "__main__":
    sys.exit(main())
