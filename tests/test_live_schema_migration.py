"""Independent live schema migration acceptance; uses only disposable databases."""
import argparse
import json
import sqlite3
import subprocess
import tempfile
import time
from pathlib import Path

def run(args, **kwargs):
    return subprocess.run(args, check=True, text=True, capture_output=True, timeout=30, **kwargs).stdout.strip()

def proposal(binary, dialect, current, desired, root):
    request = root / "request.json"
    request.write_text(json.dumps({"dialect": dialect, "current": current, "desired": desired}), encoding="utf-8")
    return json.loads(run([binary, str(request)]))["transactional_sql"]

def verify(binary, dialect, execute, query, root):
    empty = {"tables": {}}
    initial = {"tables": {"items": {"columns": {"id": {"kind":"integer"}, "label":{"kind":"text"}}, "primary_key":["id"]}}}
    desired = json.loads(json.dumps(initial))
    desired["tables"]["items"]["columns"]["active"] = {"kind":"boolean","nullable":True}
    execute(proposal(binary, dialect, empty, initial, root))
    execute("INSERT INTO items(id,label) VALUES (1,'preserved');")
    execute(proposal(binary, dialect, initial, desired, root))
    assert query("SELECT id,label FROM items;") == "1|preserved"
    assert query("SELECT count(*) FROM items WHERE active IS NULL;") == "1"
    assert proposal(binary, dialect, desired, desired, root) == ""
    # Fail after creating an independent table in the same transaction.
    invalid = json.loads(json.dumps(desired))
    invalid["tables"]["a_new"] = initial["tables"]["items"]
    invalid["tables"]["items"]["columns"]["extra"] = {"kind":"text","nullable":True}
    execute("ALTER TABLE items ADD COLUMN extra TEXT;")
    try:
        execute(proposal(binary, dialect, desired, invalid, root))
    except (sqlite3.DatabaseError, subprocess.CalledProcessError):
        pass
    else:
        raise AssertionError("drift should fail migration")
    check = ("SELECT count(*) FROM sqlite_master WHERE name='a_new';" if dialect == "sqlite"
             else "SELECT count(*) FROM information_schema.tables WHERE table_schema='public' AND table_name='a_new';")
    assert query(check) == "0", "failed transaction leaked a table"
    print(dialect + ": create, preserve rows, add column, noop, drift rollback PASS", flush=True)

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--postgres-image", help="exact sha256 image ID from a reviewed local image")
    args = parser.parse_args()
    binary = str(Path(args.binary).resolve())
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        with sqlite3.connect(":memory:") as db:
            def execute(sql):
                try:
                    db.executescript(sql)
                except sqlite3.DatabaseError:
                    db.rollback()
                    raise
            def query(sql):
                return "\n".join("|".join(map(str, row)) for row in db.execute(sql))
            verify(binary, "sqlite", execute, query, root)
        if args.postgres_image:
            import re
            if not re.fullmatch(r"sha256:[0-9a-f]{64}", args.postgres_image):
                raise ValueError("expected immutable image ID")
            cid = run(["docker","run","--detach","--network","none","--memory","256m","--cpus","1",
                       "--tmpfs","/var/lib/postgresql/data:rw,size=128m","-e","POSTGRES_HOST_AUTH_METHOD=trust",
                       args.postgres_image])
            try:
                deadline = time.monotonic() + 30
                while True:
                    ready = subprocess.run(["docker","exec",cid,"pg_isready","-U","postgres"],capture_output=True,timeout=5)
                    if ready.returncode == 0: break
                    if time.monotonic() >= deadline: raise TimeoutError("postgres readiness")
                    time.sleep(0.5)
                def psql(sql):
                    return run(["docker","exec","-i",cid,"psql","-X","-q","-A","-t","-v","ON_ERROR_STOP=1","-U","postgres"],input=sql)
                verify(binary, "postgres", psql, psql, root)
            finally:
                run(["docker","rm","-f",cid])

if __name__ == "__main__":
    main()
