"""Independent PostgreSQL business-rule acceptance; fails closed until supported.

Requires an already-running Docker engine and a locally present pinned PostgreSQL
image. Creates only a fresh, loopback-bound disposable database. Never reads a
production DSN or accepts model-provided SQL. Two independent HTTP replicas
race on different primary keys and the final database rows are checked directly.
"""
import json
import os
import queue
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from pathlib import Path

import psycopg
from psycopg import sql
from psycopg.conninfo import make_conninfo

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from publish_relational import call
from test_live_aggregate_business_rules import fixture


def docker(*args, **kwargs):
    return subprocess.check_output(["docker", *args], text=True, timeout=30, **kwargs).strip()


def start(root, dsn, stack):
    env = {k: v for k, v in os.environ.items() if not k.startswith("COMPOSER_POSTGRES_") and not k.startswith("COMPOSER_2PC_")}
    env["COMPOSER_POSTGRES_DSN"] = dsn
    child = subprocess.Popen([sys.executable, "-B", str(root / "server.py")], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    def stop():
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=10)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=10)
        child.stdout.close()
        child.stderr.close()
    stack.callback(stop)
    ready = queue.Queue()
    threading.Thread(target=lambda: ready.put(child.stdout.readline()), daemon=True).start()
    port = int(ready.get(timeout=20))
    assert 1 <= port <= 65535
    return f"http://127.0.0.1:{port}"


def expect(origin, table, op, body, status, response):
    result = call(origin, f"/api/{table}/{op}", body)
    assert result == (status, response), (table, op, result)
    return result


def race(origins, operations):
    barrier = threading.Barrier(2, timeout=10)
    def perform(i):
        path, body = operations[i]
        barrier.wait()
        return call(origins[i], path, body)
    with ThreadPoolExecutor(max_workers=2) as executor:
        jobs = [executor.submit(perform, i) for i in range(2)]
        return [job.result(timeout=20) for job in jobs]


def verify_rows(admin, expected):
    with psycopg.connect(admin) as db:
        observed = db.execute("SELECT id,parent_id,amount FROM public.children ORDER BY id").fetchall()
        assert observed == sorted(expected), (observed, expected)
        violations = db.execute("""SELECT p.id FROM public.parents p
            LEFT JOIN public.children c ON c.parent_id=p.id GROUP BY p.id,p.capacity,p.max_count
            HAVING COALESCE(SUM(c.amount),0)>p.capacity OR COUNT(c.id)>p.max_count""").fetchall()
        assert violations == [], violations


def run(binary, image):
    assert len(image) == 71 and image.startswith("sha256:") and all(c in "0123456789abcdef" for c in image[7:])
    docker("info", "--format", "{{.ServerVersion}}")
    assert docker("image", "inspect", image, "--format", "{{.Id}}") == image
    name = "composer-aggregate-pg-" + uuid.uuid4().hex
    admin_password, worker_password = uuid.uuid4().hex, uuid.uuid4().hex
    with tempfile.TemporaryDirectory(prefix="composer-aggregate-pg-") as tmp, ExitStack() as stack:
        root = Path(tmp)
        model = root / "model.json"
        model.write_text(json.dumps(fixture()), encoding="utf-8")
        # Fail before provisioning if the compiler does not support the model.
        draft = json.loads(subprocess.check_output([binary, str(model), "--postgres-aggregate-experimental"], timeout=30))
        assert draft["independently_verified"] is False
        for filename, source in draft["files"].items():
            assert Path(filename).name == filename
            (root / filename).write_text(source, encoding="utf-8")
        docker("run", "-d", "--rm", "--pull=never", "--name", name,
               "--memory=384m", "--cpus=1", "-p", "127.0.0.1::5432",
               "-e", "POSTGRES_PASSWORD", image,
               env={**os.environ, "POSTGRES_PASSWORD": admin_password})
        stack.callback(lambda: subprocess.run(["docker", "rm", "-f", name], capture_output=True, timeout=30))
        port = int(docker("port", name, "5432/tcp").split(":")[-1])
        admin = make_conninfo(host="127.0.0.1", port=port, dbname="postgres", user="postgres", password=admin_password, connect_timeout=3)
        worker = make_conninfo(host="127.0.0.1", port=port, dbname="postgres", user="composer_worker", password=worker_password, connect_timeout=3)
        for _ in range(30):
            try:
                with psycopg.connect(admin) as db:
                    db.execute("SELECT 1")
                break
            except psycopg.OperationalError:
                time.sleep(1)
        else:
            raise RuntimeError("database not ready")
        with psycopg.connect(admin, autocommit=True) as db:
            db.execute(draft["files"]["schema.sql"])
            db.execute(sql.SQL("CREATE ROLE composer_worker LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD {}").format(sql.Literal(worker_password)))
            db.execute("REVOKE CREATE ON SCHEMA public FROM PUBLIC")
            db.execute("REVOKE TEMPORARY ON DATABASE postgres FROM PUBLIC")
            db.execute("GRANT USAGE ON SCHEMA public TO composer_worker")
            db.execute("GRANT SELECT,INSERT,UPDATE,DELETE ON ALL TABLES IN SCHEMA public TO composer_worker")
        origins = [start(root, worker, stack), start(root, worker, stack)]
        expected = []
        for i in range(1, 9):
            # Alternate between sum-only and count-only contention. Each request
            # is valid in isolation, but both successful commits violate a rule.
            parent = {"id": i, "capacity": 10 if i % 2 else 100, "max_count": 2 if i % 2 else 1}
            expect(origins[0], "parents", "create", parent, 200, parent)
            children = [{"id": i*10+j, "parent_id": i, "amount": 6} for j in (1,2)]
            results = race(origins, [("/api/children/create", row) for row in children])
            assert sorted(code for code, _ in results) == [200,409], results
            for row, (status, body) in zip(children, results):
                if status == 200:
                    assert body == row
                    expected.append((row["id"], i, row["amount"]))
                else:
                    assert body == {"error": "constraint rejected"}
            verify_rows(admin, expected)
        # Force actual overlap: hold the first transaction open until the
        # second is observed waiting on a database lock, not merely a barrier.
        parent = {"id":90,"capacity":10,"max_count":2}
        expect(origins[0], "parents", "create", parent, 200, parent)
        contender = make_conninfo(worker, application_name="composer_guard_contender",
                                  options="-c lock_timeout=5000 -c statement_timeout=8000")
        def competing_insert():
            try:
                with psycopg.connect(contender) as db:
                    db.execute("INSERT INTO public.children(id,parent_id,amount) VALUES (902,90,6)")
            except psycopg.IntegrityError:
                return "rejected"
            return "committed"
        with ThreadPoolExecutor(max_workers=1) as executor:
            with psycopg.connect(worker) as first:
                first.execute("INSERT INTO public.children(id,parent_id,amount) VALUES (901,90,6)")
                future = executor.submit(competing_insert)
                with psycopg.connect(admin,autocommit=True) as inspector:
                    deadline=time.monotonic()+3
                    while time.monotonic()<deadline:
                        waiting=inspector.execute("SELECT wait_event_type FROM pg_stat_activity WHERE application_name='composer_guard_contender'").fetchone()
                        if waiting==("Lock",):break
                        if future.done():raise AssertionError("concurrent insert did not wait for writer guard")
                        time.sleep(0.05)
                    else:raise AssertionError("no overlapping database lock observed")
            assert future.result(timeout=10)=="rejected"
        expected.append((901,90,6))
        verify_rows(admin,expected)
        # A rejected three-entity batch must roll back the independent audit
        # row and parent update as well as the violating child insert.
        parent = {"id": 1, "capacity": 11, "max_count": 2}
        batch = [
            {"path":"/api/events/create", "request":{"id":1,"code":9}},
            {"path":"/api/parents/update", "request":parent},
            {"path":"/api/children/create", "request":{"id":999,"parent_id":1,"amount":6}},
        ]
        expect(origins[1], "transaction", "batch", batch, 409, {"error":"constraint rejected"})
        with psycopg.connect(admin) as db:
            assert db.execute("SELECT id FROM public.events").fetchall() == []
            assert db.execute("SELECT capacity FROM public.parents WHERE id=1").fetchone() == (10,)
        verify_rows(admin, expected)
        # Direct DML as the restricted worker must also be rejected. A runtime
        # lock alone cannot qualify as a database-enforced invariant.
        try:
            with psycopg.connect(worker) as db:
                db.execute("INSERT INTO public.children(id,parent_id,amount) VALUES (1000,1,6)")
        except psycopg.IntegrityError:
            pass
        else:
            raise AssertionError("direct database mutation bypassed aggregate invariant")
        verify_rows(admin, expected)
        print(json.dumps({"concurrent_waves":8,"observed_lock_contention":True,"replicas":2,"independent_rows":True,"atomic_three_entity_rollback":True,"direct_dml_rejected":True}), flush=True)


if __name__ == "__main__":
    run(str(Path(sys.argv[1]).resolve(strict=True)), os.environ["COMPOSER_POSTGRES_IMAGE_ID"])
