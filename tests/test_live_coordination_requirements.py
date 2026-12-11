"""Coordination and conditional scope: authored fresh specifications, not human certification."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
from test_live_atomic_requirements import run_case
FRESH = [
 {"id":"tool-library","source":"Borrowers browse tools and request reservations. Librarians inspect drills and saws. When an item is overdue, staff send a notice. The reservation planner depends on the catalog. Keep loan records for 90 days. Never disclose borrower addresses unless permission is granted. A printed summary is optional.","expected":[("functional","browse tools"),("functional","request reservations"),("functional","inspect drills and saws"),("functional","When an item is overdue, staff send a notice"),("dependency","depends on the catalog"),("constraint","90 days"),("unresolved","Never disclose borrower addresses unless permission is granted"),("optional","A printed summary is optional")]},
 {"id":"garden-cooperative","source":"Members log harvests and request supplies. Coordinators distribute seeds and compost. If stock is depleted, staff record a shortage. The supply planner depends on the inventory register. Retain records for 180 days. Do not export private contact records. A weather summary is optional.","expected":[("functional","log harvests"),("functional","request supplies"),("functional","distribute seeds and compost"),("functional","If stock is depleted, staff record a shortage"),("dependency","depends on the inventory register"),("constraint","180 days"),("exclusion","Do not export private contact records"),("optional","A weather summary is optional")]},
 {"id":"music-archive","source":"Editors digitize recordings and describe collections. Visitors browse albums and tracks. When an import fails, editors log an error. The search module depends on the metadata index. Files must be smaller than 50 MB. Never publish private recordings. A waveform preview is optional.","expected":[("functional","digitize recordings"),("functional","describe collections"),("functional","browse albums and tracks"),("functional","When an import fails, editors log an error"),("dependency","depends on the metadata index"),("constraint","50 MB"),("exclusion","Never publish private recordings"),("optional","A waveform preview is optional")]},
]
def main():
 p=argparse.ArgumentParser()
 p.add_argument("binary",type=Path);p.add_argument("model");p.add_argument("report",type=Path)
 a=p.parse_args()
 if a.report.exists():raise SystemExit("refusing to overwrite report")
 binary=a.binary.resolve(strict=True)
 observations=[]
 with tempfile.TemporaryDirectory(prefix="composer-coordination-") as tmp:
  for case in FRESH:
   r=run_case(binary,a.model,case,Path(tmp),("--hybrid",))
   observations.append(r)
   print(json.dumps({k:r.get(k) for k in ("id","passed","distinct_correct_atoms","elapsed_seconds","source_integrity","error")}),flush=True)
 report={"scope":"fresh authored coordination specifications, advisory CLI only","model":a.model,"binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"passed":sum(x["passed"] for x in observations),"total":len(observations),"correct_atoms":sum(x.get("distinct_correct_atoms") or 0 for x in observations),"expected_atoms":sum(len(c["expected"]) for c in FRESH),"observations":observations}
 a.report.write_text(json.dumps(report,indent=2)+"\n",encoding="utf-8")
 print(json.dumps({k:v for k,v in report.items() if k!="observations"}),flush=True)
 return int(report["passed"]!=report["total"])
if __name__=="__main__":raise SystemExit(main())
