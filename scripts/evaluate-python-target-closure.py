"""Evaluate a frozen wheel closure in its actual reviewed Python runtime.
Never import wheel contents. Uses the runtime pip's vendored packaging parser.
"""
import json
from pathlib import Path
from email.parser import BytesParser
import zipfile
from pip._vendor.packaging.requirements import Requirement
from pip._vendor.packaging.markers import default_environment
from pip._vendor.packaging.utils import canonicalize_name
from pip._vendor.packaging.version import Version
from pip._vendor.packaging.specifiers import SpecifierSet

def evaluate(report, wheel_root):
    env = default_environment()
    packages = {}
    for p in report["packages"]:
        name = canonicalize_name(p["name"])
        if name in packages:
            raise ValueError("duplicate selected wheel identity")
        with zipfile.ZipFile(wheel_root / p["wheel"]) as z:
            entries = [x for x in z.infolist() if x.filename.endswith(".dist-info/METADATA")]
            if len(entries) != 1 or entries[0].file_size > 1024*1024:
                raise ValueError("invalid wheel metadata")
            m = BytesParser().parsebytes(z.read(entries[0]))
        if canonicalize_name(m["Name"]) != name or Version(m["Version"]) != Version(p["version"]):
            raise ValueError("wheel identity mismatch")
        if list(m.get_all("Requires-Dist", [])) != p["requires"]:
            raise ValueError("wheel requirement metadata mismatch")
        if not SpecifierSet(m.get("Requires-Python", "")).contains(env["python_full_version"], prereleases=True):
            raise ValueError("wheel incompatible with target Python")
        packages[name] = (p, [Requirement(x) for x in p["requires"]], set(map(canonicalize_name,m.get_all("Provides-Extra", []))))
    active = {}
    def activate(req):
        name = canonicalize_name(req.name)
        if name not in packages or req.url or not req.specifier.contains(packages[name][0]["version"], prereleases=True):
            raise ValueError("target requires an absent or incompatible selected package: " + name)
        extras = set(map(canonicalize_name, req.extras))
        if not extras <= packages[name][2]:
            raise ValueError("unknown requested extra: " + name)
        before = name in active and extras <= active[name]
        active.setdefault(name, set()).update(extras)
        return not before
    for n, v in report["requirements"].items():
        activate(Requirement(n+v))
    def applies(req, extras):
        return req.marker is None or any(req.marker.evaluate(environment={**env,"extra":e}) for e in ["",*sorted(extras)])
    for _ in range(4096):
        changed = False
        for name, extras in list(active.items()):
            for req in packages[name][1]:
                if applies(req, extras):
                    changed = activate(req) or changed
        if not changed:
            break
    else:
        raise ValueError("extra propagation exceeded bound")
    if set(active) != set(packages):
        raise ValueError("host-selected closure includes packages not reachable in target runtime")
    rows = {}
    for name, (p, reqs, _) in packages.items():
        rows[name] = [{"reference": raw, "target": canonicalize_name(req.name),
                       "active": applies(req, active[name])}
                      for raw,req in zip(p["requires"],reqs)]
    return {"environment":env,"active_extras":{n:sorted(e) for n,e in active.items()},"references":rows}

if __name__ == "__main__":
    report = json.loads(Path("/deps/resolution.json").read_text(encoding="utf-8"))
    print(json.dumps(evaluate(report, Path("/deps/wheels")),sort_keys=True))
