"""Independent bounded construction inside the engine image, with no model or upstream claims."""
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import urllib.error
import urllib.request
import selectors

REQUIREMENT = """State stock as integer.
Component restock.
Accept quantity as integer.
Result as integer.
Update stock to add(stock,quantity).
Return add(stock,quantity).
End.
Component dispatch.
Accept quantity as integer.
Result as boolean.
Update stock to if(and(gt(quantity,0),ge(stock,quantity)),sub(stock,quantity),stock).
Return and(gt(quantity,0),ge(stock,quantity)).
End.
"""

def main():
    with tempfile.TemporaryDirectory(prefix="engine-app-") as temp:
        root = Path(temp)
        req, initial, db = root / "requirement.txt", root / "initial.json", root / "state.sqlite"
        req.write_text(REQUIREMENT, encoding="utf-8")
        initial.write_text('{"stock":5}', encoding="utf-8")
        draft = json.loads(subprocess.check_output(
            ["composer-fullstack", str(req), str(initial)], text=True, timeout=30))
        assert draft["independently_verified"] is False and draft["execution_authorized"] is False
        assert set(draft["files"]) == {"server.py", "client.mts", "schema.sql", "schema.json",
                                      "openapi.json", "component_0.py", "component_1.py"}
        for name, source in draft["files"].items():
            (root / name).write_text(source, encoding="utf-8")
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

        def start():
            child = subprocess.Popen(["python", str(root / "server.py"), "--database", str(db)],
                                     cwd=root, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            try:
                with selectors.DefaultSelector() as sel:
                    sel.register(child.stdout, selectors.EVENT_READ)
                    assert sel.select(timeout=10), "server startup timeout"
                return child, int(child.stdout.readline())
            except BaseException:
                stop(child)
                raise

        def stop(child):
            try:
                child.terminate()
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
            finally:
                child.stdout.close()
                child.stderr.close()

        def call(port, route, data):
            request = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/{route}", data=json.dumps(data).encode(),
                headers={"Content-Type": "application/json"})
            with opener.open(request, timeout=5) as response:
                return json.load(response)

        child, port = start()
        try:
            assert call(port, "restock", {"quantity": 8}) == {"stock": 13, "result": 13}
            assert call(port, "dispatch", {"quantity": 4}) == {"stock": 9, "result": True}
            assert call(port, "dispatch", {"quantity": 11}) == {"stock": 9, "result": False}
            try:
                call(port, "restock", {"wrong": 2})
            except urllib.error.HTTPError as err:
                assert err.code == 400
            else:
                raise AssertionError("invalid input accepted")
        finally:
            stop(child)
        child, port = start()
        try:
            assert call(port, "dispatch", {"quantity": 2}) == {"stock": 7, "result": True}
        finally:
            stop(child)
        with sqlite3.connect(db) as connection:
            assert connection.execute("SELECT stock FROM application_state").fetchall() == [(7,)]
        assert req.read_text(encoding="utf-8") == REQUIREMENT
        print("PASS bounded generated application: HTTP, rejection, restart and SQLite state")
        print("NOT verified: autonomous discovery, real LLM, arbitrary application construction, deployment")

if __name__ == "__main__":
    main()
