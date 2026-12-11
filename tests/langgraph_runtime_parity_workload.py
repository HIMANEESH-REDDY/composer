"""Real LangGraph checkout workload. Run only through the authorized Docker parity runner."""
import json
import os
from pathlib import Path
import sys
import threading
from typing import TypedDict


def main(mode):
    # Isolated Python ignores ambient PYTHONPATH. Only the mounted variant and
    # the separately provisioned, exact wheel closure can satisfy imports.
    for package in ("langgraph", "checkpoint", "checkpoint-sqlite", "sdk-py", "prebuilt"):
        sys.path.insert(0, "/app/libs/" + package)
    sys.path.insert(0, "/opt/composer-deps/python")
    from langgraph.graph import END, START, StateGraph
    from langgraph.checkpoint.sqlite import SqliteSaver
    from langgraph.types import Command, interrupt
    import langgraph.graph.state
    import langgraph.pregel.main
    import langgraph.checkpoint.base
    import langgraph.checkpoint.sqlite
    for module in (langgraph.graph.state, langgraph.pregel.main,
                   langgraph.checkpoint.base, langgraph.checkpoint.sqlite):
        assert Path(module.__file__).resolve().is_relative_to("/app"), module.__file__

    class State(TypedDict, total=False):
        amount: int
        path: str
        net: int
        tax: int
        shipping: int
        total: int
        approved: bool

    key, amount = {
        "normal": ("normal", 75), "boundary": ("boundary", 100),
        "pause": ("approval", 120), "resume": ("approval", 120),
        "crash": ("crash", 99), "recover": ("crash", 99),
    }[mode]
    lock = threading.Lock()
    barrier = threading.Barrier(2, timeout=10)

    def event(name):
        with lock, open("/state/events.jsonl", "a", encoding="utf-8") as f:
            f.write(json.dumps([key, name]) + "\n")
            f.flush()
            os.fsync(f.fileno())

    def standard(s):
        event("standard")
        return {"net": s["amount"], "path": "standard"}

    def discount(s):
        event("discount")
        return {"net": s["amount"] - s["amount"] // 10, "path": "discount"}

    def tax(s):
        event("tax")
        barrier.wait()
        return {"tax": s["net"] // 5}

    def shipping(_s):
        event("shipping")
        barrier.wait()
        return {"shipping": 7}

    def join(s):
        event("join")
        if mode == "crash":
            os._exit(74)  # Fault injection before node result is committed.
        return {"total": s["net"] + s["tax"] + s["shipping"]}

    def approve(s):
        event("approve")
        return {"approved": bool(interrupt("approve checkout")) if s["amount"] >= 120 else True}

    builder = StateGraph(State)
    for node in (standard, discount, tax, shipping, join, approve):
        builder.add_node(node.__name__, node)
    builder.add_conditional_edges(START, lambda s: "discount" if s["amount"] >= 100 else "standard",
                                  {"standard": "standard", "discount": "discount"})
    for branch in ("standard", "discount"):
        builder.add_edge(branch, "tax")
        builder.add_edge(branch, "shipping")
    builder.add_edge(["tax", "shipping"], "join")
    builder.add_edge("join", "approve")
    builder.add_edge("approve", END)
    config = {"configurable": {"thread_id": key}, "max_concurrency": 2}
    with SqliteSaver.from_conn_string("/state/workflow.sqlite") as saver:
        graph = builder.compile(checkpointer=saver)
        value = Command(resume=True) if mode == "resume" else None if mode == "recover" else {"amount": amount}
        result = graph.invoke(value, config, durability="sync")
        snapshot = graph.get_state(config)
        output = {"state": dict(snapshot.values), "next": sorted(snapshot.next),
                  "interrupts": [x.value for x in result.get("__interrupt__", ())]}
        print(json.dumps(output, sort_keys=True), flush=True)
    if mode == "pause":
        os._exit(73)


if __name__ == "__main__":
    main(sys.argv[1])
