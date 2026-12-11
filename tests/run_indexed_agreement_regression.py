import json,sys
from pathlib import Path
from run_indexed_agreement_pilot import candidates, ambiguity, resolve
rows=json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))["observations"]
shipment=next(x for x in rows if x["source"].startswith("If a shipment"))
subject=next(x for x in rows if x["source"].startswith("Librarians and"))
exhibit=next(x for x in rows if x["source"].startswith("Exhibitors"))
for row in (shipment,subject):
 opts=candidates(row["source"],row["actual"])
 assert any(all(v[k]==row["expected"][k] for k in ("actor","predicate")) for v in opts["roles"].values())
assert ambiguity(exhibit["source"],exhibit["actual"])
calls=[]
def disagree(source,opts):
 calls.append(1)
 rid=next(iter(opts["roles"]))
 return {"role":rid,"coordination":"action" if len(calls)==1 else "object"}
out=resolve(exhibit["source"],exhibit["actual"],disagree)
assert len(calls)==2 and not out["accepted"]
assert out["result"]=={k:exhibit["actual"][k] for k in ("actor","predicate","condition","coordination")}
print("Five recovery/abstention assertions passed")
