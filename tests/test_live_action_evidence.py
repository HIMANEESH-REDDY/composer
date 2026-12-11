"""Fresh authored checks for false promotions of historical and descriptive facts."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
from test_live_atomic_requirements import run_case

CASES = [
 {"id":"textile-repair","source":"The workshop opened in 1985. Technicians register garments and issue collection tickets. Customers choose colours and fabrics. When a machine fails, technicians record the fault. Keep repair logs for 90 days. Never disclose customer addresses. A printed receipt is optional.","expected":[("context","The workshop opened in 1985"),("functional","register garments"),("functional","issue collection tickets"),("functional","choose colours and fabrics"),("functional","When a machine fails, technicians record the fault"),("constraint","90 days"),("exclusion","Never disclose customer addresses"),("optional","A printed receipt is optional")]},
 {"id":"astronomy-club","source":"The observatory is located on a hill. Members reserve telescopes and submit observation notes. Coordinators catalog lenses and filters. If clouds obstruct the sky, staff record a cancellation. The booking planner depends on the equipment register. Never publish member addresses unless permission is granted. A sky map is optional.","expected":[("context","The observatory is located on a hill"),("functional","reserve telescopes"),("functional","submit observation notes"),("functional","catalog lenses and filters"),("functional","If clouds obstruct the sky, staff record a cancellation"),("dependency","depends on the equipment register"),("unresolved","Never publish member addresses unless permission is granted"),("optional","A sky map is optional")]},
]
def main():
 p=argparse.ArgumentParser()
 p.add_argument("binary",type=Path);p.add_argument("model");p.add_argument("report",type=Path)
 a=p.parse_args()
 if a.report.exists():raise SystemExit("refusing to overwrite report")
 binary=a.binary.resolve(strict=True)
 observations=[]
 with tempfile.TemporaryDirectory(prefix="composer-action-evidence-") as tmp:
  for case in CASES:
   r=run_case(binary,a.model,case,Path(tmp),("--hybrid",))
   observations.append(r)
   print(json.dumps({k:r.get(k) for k in ("id","passed","distinct_correct_atoms","elapsed_seconds","source_integrity","error")}),flush=True)
 report={"scope":"fresh authored action-vs-context tests; advisory CLI only","model":a.model,"binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"passed":sum(x["passed"] for x in observations),"total":len(observations),"correct_atoms":sum(x.get("distinct_correct_atoms") or 0 for x in observations),"expected_atoms":sum(len(c["expected"]) for c in CASES),"observations":observations}
 a.report.write_text(json.dumps(report,indent=2)+"\n",encoding="utf-8")
 print(json.dumps({k:v for k,v in report.items() if k!="observations"}),flush=True)
 return int(report["passed"]!=report["total"])
if __name__=="__main__":raise SystemExit(main())
