"""Live requirement-only architecture inference; structurally valid is not enough.

Run with a local Ollama model explicitly selected. No calibration examples,
expected IDs, or expected edges are supplied to the model.
"""
import json
import os
import tempfile
from pathlib import Path
from test_pinned_public_multifile import cli

REQUIREMENT = (
    "Build a library reservation application with a book catalog, a reservation "
    "waitlist, and an overdue notification service. Reservations depend on the "
    "catalog, and notifications depend on reservations."
)

def check(plan):
    nodes = {n["id"]: n for n in plan["subsystems"] if n["id"].startswith("inferred-")}
    def find(words):
        matches = [k for k in nodes if any(w in k for w in words)]
        if len(matches) != 1:
            raise AssertionError(f"Missing or ambiguous inferred capability {words}: {matches}")
        return matches[0]
    catalog = find(("catalog",))
    reservation = find(("reservation", "waitlist"))
    notification = find(("notification", "alert"))
    def reaches(start, target):
        seen = set()
        todo = [start]
        while todo:
            n = todo.pop()
            if n in seen:
                continue
            seen.add(n)
            if n == target:
                return True
            todo.extend(nodes.get(n, {}).get("depends_on", []))
        return False
    edges = {
        "reservation_depends_on_catalog": reaches(reservation, catalog),
        "notification_depends_on_reservation": reaches(notification, reservation),
    }
    print("ARCHITECTURE_EVIDENCE " + json.dumps({
        "nodes": list(nodes), "edges": edges, "summary": plan["summary"],
    }), flush=True)
    assert all(edges.values()), edges
    assert all(d["status"] == "planned" for d in plan["decisions"])

def main():
    model = os.environ["COMPOSER_ARCHITECTURE_MODEL"]
    with tempfile.TemporaryDirectory(prefix="composer-inferred-architecture-") as tmp:
        output = Path(tmp) / "architecture.json"
        cli("architect", REQUIREMENT, "--provider", "ollama", "--model", model,
            "--output", str(output), timeout=180)
        check(json.loads(output.read_text(encoding="utf-8")))

if __name__ == "__main__":
    main()
