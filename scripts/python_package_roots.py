"""Plan conventional flat/src Python import roots from a verified file inventory.

No imports, build backends, setup scripts or filesystem discovery. Callers must
verify the source/manifest inventory and enforce the execution admission gate.
Non-conventional layouts require separate review; do not guess import precedence.
"""
from pathlib import PurePosixPath
import re

_MANIFESTS = {"pyproject.toml", "setup.cfg", "setup.py"}


def _path(value):
    if not isinstance(value, str) or not value or "\\" in value:
        raise ValueError("invalid inventory path")
    parts = value.split("/")
    if any(p in ("", ".", "..") or not re.fullmatch(r"[A-Za-z0-9_.-]+", p)
           or p.endswith(".") for p in parts):
        raise ValueError("unsafe inventory path")
    return PurePosixPath(value)


def detect_roots(sources, manifests):
    """Return sorted relative import roots; reject ambiguous module identities."""
    anchors = {_path(p).parent for p in manifests if _path(p).name in _MANIFESTS}
    roots = set()
    modules = {}
    contributions = {}
    for source in sorted(set(sources)):
        file = _path(source)
        if file.suffix != ".py":
            continue
        anchor = next((p for p in file.parents if p in anchors), None)
        if anchor is None:
            raise ValueError("Python source lacks package manifest: " + source)
        rel = file.relative_to(anchor)
        root = anchor / "src" if len(rel.parts) > 1 and rel.parts[0] == "src" else anchor
        if file == anchor / "setup.py":
            continue
        parts = file.relative_to(root).with_suffix("").parts
        package = parts[-1] == "__init__"
        name = parts[:-1] if package else parts
        if not name or not all(re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", p) for p in name):
            raise ValueError("unsupported Python module path: " + source)
        if name in modules:
            raise ValueError("conflicting Python module: " + ".".join(name))
        modules[name] = (root, package)
        roots.add(root)
        for i in range(1, len(name) + 1):
            contributions.setdefault(name[:i], set()).add(root)
    if not roots:
        raise ValueError("no Python import roots")
    for name, (root, package) in modules.items():
        if contributions[name] != {root}:
            raise ValueError("namespace shadowing: " + ".".join(name))
        if not package and any(k[:len(name)] == name and len(k) > len(name) for k in contributions):
            raise ValueError("module shadows package: " + ".".join(name))
    return sorted(p.as_posix() for p in roots)
