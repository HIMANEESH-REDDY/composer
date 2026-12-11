"""Bounded typed record handoff to reviewed generated scalar HTTP applications.

The plan is caller-reviewed data, not executable code. Adapter and HTTP callbacks
are trusted capabilities supplied by the caller, never selected by the plan.
Validate every input and adapter output before the first state-changing call.
No automatic retries: partial effects after a failed call are possible. An
independent behavioral oracle must still verify the trace and stored state.
"""
import re

MAX_INT = 9007199254740991
KINDS = {"integer", "boolean", "string"}


def ident(value):
    return type(value) is str and re.fullmatch(r"[a-z][a-z0-9_]{0,47}", value) is not None


def shape(value, *, empty=False):
    if type(value) is not dict or not (0 if empty else 1) <= len(value) <= 16:
        raise ValueError("invalid scalar shape")
    if any(not ident(k) or type(v) is not str or v not in KINDS for k, v in value.items()):
        raise ValueError("unsupported scalar shape")
    return dict(value)


def record(value, schema):
    if type(value) is not dict or set(value) != set(schema):
        raise ValueError("record fields differ from contract")
    for name, kind in schema.items():
        v = value[name]
        valid = ((kind == "integer" and type(v) is int and -MAX_INT <= v <= MAX_INT)
                 or (kind == "boolean" and type(v) is bool)
                 or (kind == "string" and type(v) is str and len(v.encode("utf-8")) <= 256))
        if not valid:
            raise ValueError("invalid record scalar: " + name)
    return dict(value)


def object_schema(spec):
    if type(spec) is not dict or set(spec) != {"type", "properties", "required", "additionalProperties"} or spec["type"] != "object" or spec["additionalProperties"] is not False:
        raise ValueError("only closed scalar object schemas supported")
    props, required = spec["properties"], spec["required"]
    if type(props) is not dict or type(required) is not list or any(type(k) is not str for k in required) or len(required) != len(props) or set(required) != set(props):
        raise ValueError("all scalar fields must be required")
    out = {}
    for k, v in props.items():
        if type(v) is not dict or type(v.get("type")) is not str or v["type"] not in KINDS:
            raise ValueError("unsupported scalar property")
        if v["type"] == "integer":
            if v != {"type":"integer", "minimum":-MAX_INT, "maximum":MAX_INT}:
                raise ValueError("unexpected integer bounds")
        elif set(v) != {"type"}:
            raise ValueError("unsupported property constraints")
        out[k] = v["type"]
    return shape(out, empty=True)


def compile_flow(plan, openapi):
    if type(plan) is not dict or set(plan) != {"source", "adapted", "operations"}:
        raise ValueError("invalid flow fields")
    source, adapted = shape(plan["source"]), shape(plan["adapted"])
    ops = plan["operations"]
    if type(ops) is not list or not 1 <= len(ops) <= 8:
        raise ValueError("invalid operation count")
    paths = openapi.get("paths") if type(openapi) is dict else None
    if type(paths) is not dict or not 1 <= len(paths) <= 32:
        raise ValueError("invalid reviewed route catalog")
    compiled, used, routes = [], set(), set()
    for op in ops:
        if type(op) is not dict or set(op) != {"operation", "arguments"} or not ident(op["operation"]):
            raise ValueError("invalid operation declaration")
        name = op["operation"]
        path = "/api/" + name
        if path in routes:
            raise ValueError("duplicate operation")
        routes.add(path)
        try:
            route = paths[path]["post"]
            if route["operationId"] != name or route["requestBody"]["required"] is not True:
                raise ValueError("operation identity mismatch")
            request = object_schema(route["requestBody"]["content"]["application/json"]["schema"])
            response = object_schema(route["responses"]["200"]["content"]["application/json"]["schema"])
        except (KeyError, TypeError, AttributeError) as exc:
            raise ValueError("operation not in reviewed scalar POST catalog") from exc
        args = op["arguments"]
        if type(args) is not dict or set(args) != set(request):
            raise ValueError("argument mapping differs from reviewed signature")
        if any(not ident(v) or adapted.get(v) != request[k] for k, v in args.items()):
            raise ValueError("argument type or field mismatch")
        used.update(args.values())
        compiled.append((path, dict(args), request, response))
    if used != set(adapted):
        raise ValueError("unused adapted fields")
    return source, adapted, compiled


def execute_flow(plan, openapi, records, adapt, invoke):
    source, adapted, ops = compile_flow(plan, openapi)
    if type(records) is not list or not 1 <= len(records) <= 8:
        raise ValueError("invalid record count")
    validated = [record(v, source) for v in records]
    # Stage the entire pure adapter batch before invoking mutation capabilities.
    converted = [record(adapt(v), adapted) for v in validated]
    calls = [(i, path, record({k: v[f] for k, f in args.items()}, request), response)
             for i, v in enumerate(converted) for path, args, request, response in ops]
    trace = []
    for i, path, request, response in calls:
        result = record(invoke(path, dict(request)), response)
        trace.append({"record":i, "path":path, "request":request, "response":result})
    return {"trace":trace, "records":len(records), "independently_verified":False,
            "scope":"typed sequential record handoff; no rollback or automatic replay"}
