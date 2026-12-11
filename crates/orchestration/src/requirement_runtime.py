# Fixed runtime helpers for deterministic, generated application components.
# No eval, dynamic imports, user-supplied code, or arbitrary file paths.
import json
import sqlite3
import sys

ASCII_LOWER = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz")

def unique_object(pairs):
    out = {}
    for key, value in pairs:
        if key in out:
            raise ValueError("duplicate object field")
        out[key] = value
    return out

def bounded(value):
    if type(value) is int and not -(1 << 127) <= value < (1 << 127):
        raise ValueError("intermediate integer overflow")
    if type(value) is str and len(value.encode("utf-8")) > 256:
        raise ValueError("intermediate string overflow")
    if type(value) is list and len(value) > 32:
        raise ValueError("intermediate list overflow")
    return value

def typed(value, kind):
    bounded(value)
    if kind == "i64":
        if type(value) is not int or not -(1 << 63) <= value < (1 << 63):
            raise ValueError("invalid signed integer")
    elif kind == "bool":
        if type(value) is not bool:
            raise ValueError("invalid boolean")
    elif kind == "String":
        if type(value) is not str:
            raise ValueError("invalid string")
    elif kind == "Vec<i64>":
        if type(value) is not list or len(json.dumps(value, separators=(",", ":")).encode()) > 256:
            raise ValueError("invalid integer list")
        for item in value:
            typed(item, "i64")
    else:
        raise ValueError("unsupported type")
    return value

def fields(obj, schema):
    if type(obj) is not dict or set(obj) != {name for name, _ in schema}:
        raise ValueError("invalid object fields")
    return [typed(obj[name], kind) for name, kind in schema]

def trunc_div(a, b):
    if b == 0 or (a == -(1 << 127) and b == -1):
        raise ValueError("invalid division")
    quotient = abs(a) // abs(b)
    return -quotient if (a < 0) != (b < 0) else quotient

def trunc_rem(a, b):
    return a - trunc_div(a, b) * b

def persist(deltas):
    with sqlite3.connect("/state/state.sqlite", timeout=5) as db:
        db.execute("BEGIN IMMEDIATE")
        db.execute("CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY, value INTEGER NOT NULL)")
        for key, delta in deltas:
            row = db.execute("SELECT value FROM state WHERE key=?", (key,)).fetchone()
            value = typed((0 if row is None else typed(row[0], "i64")) + delta, "i64")
            db.execute("INSERT INTO state VALUES (?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", (key, value))
