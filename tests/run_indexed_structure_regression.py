"""Behavioral checks of the candidate-selection seam, with retained parser evidence."""
import json
from pathlib import Path
import sys
from run_indexed_structure_pilot import candidates, resolve
rows=json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))["observations"]
bad=next(r for r in rows if r["source"]=="Coordinators catalog lenses and filters.")
good=next(r for r in rows if r["source"]=="The archive opened in 1998.")
opts=candidates(bad["source"],bad["actual"])
assert any(x["actor"]=="Coordinators" and x["predicate"]=="catalog" for x in opts["roles"].values())
def choose(source,options):
 rid=next(k for k,v in options["roles"].items() if v["actor"]=="Coordinators" and v["predicate"]=="catalog")
 return {"role":rid,"coordination":"object"}
r=resolve(bad["source"],bad["actual"],choose)
assert r["result"]==bad["expected"]
assert resolve(bad["source"],bad["actual"],lambda *a:{"role":"unknown","coordination":"object"})["accepted"] is False
assert resolve(bad["source"],bad["actual"],lambda *a:{"role":"r1","coordination":"invented"})["accepted"] is False
def forbidden(*a):raise AssertionError("unnecessary inference")
assert resolve(good["source"],good["actual"],forbidden)["called"] is False
print("Five indexed candidate assertions passed")
