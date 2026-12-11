"""Fresh authored holdout; expected labels and source anchors remain outside inference."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
from test_live_atomic_requirements import run_case, CASES

HOLDOUT = [
    {"id": "museum-loan",
     "source": "Curators register artifacts and approve loans. The loan tracker depends on the artifact registry. Return notifications must arrive within 24 hours. Never disclose lender addresses or share private notes. A gallery map is optional.",
     "expected": [("functional","register artifacts"),("functional","approve loans"),("dependency","depends on the artifact registry"),("constraint","within 24 hours"),("exclusion","Never disclose lender addresses or share private notes"),("optional","A gallery map is optional")]},
    {"id": "irrigation-cooperative",
     "source": "Farmers submit readings and review schedules. When a sensor fails, operators record a fault. The scheduler depends on the reading archive. Keep records for 180 days. Do not delete or overwrite approved readings. A weather dashboard is optional.",
     "expected": [("functional","submit readings"),("functional","review schedules"),("functional","When a sensor fails, operators record a fault"),("dependency","depends on the reading archive"),("constraint","180 days"),("exclusion","Do not delete or overwrite approved readings"),("optional","A weather dashboard is optional")]},
    {"id": "repair-workshop",
     "source": "Technicians inspect equipment and record defects. Customers request repairs and track progress. The quote generator depends on the parts catalog. Quotes expire after 14 days. Never store card numbers. PDF invoices are optional.",
     "expected": [("functional","inspect equipment"),("functional","record defects"),("functional","request repairs"),("functional","track progress"),("dependency","depends on the parts catalog"),("constraint","14 days"),("exclusion","Never store card numbers"),("optional","PDF invoices are optional")]},
]

def main():
    p=argparse.ArgumentParser()
    p.add_argument("binary",type=Path)
    p.add_argument("model")
    p.add_argument("report",type=Path)
    a=p.parse_args()
    if a.report.exists():
        raise SystemExit("refusing to overwrite report")
    binary=a.binary.resolve(strict=True)
    observations=[]
    with tempfile.TemporaryDirectory(prefix="composer-staged-atomic-") as tmp:
        for group,cases in [("replay",CASES),("holdout",HOLDOUT)]:
            for case in cases:
                r=run_case(binary,a.model,case,Path(tmp),("--staged",))
                r["group"]=group
                observations.append(r)
                print(json.dumps({k:r.get(k) for k in ("id","group","passed","distinct_correct_atoms","elapsed_seconds","source_integrity","error")}),flush=True)
    groups={g:{"passed":sum(x["passed"] for x in observations if x["group"]==g),"total":len(cases),
               "correct_atoms":sum(x.get("distinct_correct_atoms",0) for x in observations if x["group"]==g),
               "expected_atoms":sum(len(c["expected"]) for c in cases)} for g,cases in [("replay",CASES),("holdout",HOLDOUT)]}
    report={"scope":"advisory staged decomposition; not application construction acceptance","model":a.model,"binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"groups":groups,"observations":observations}
    a.report.write_text(json.dumps(report,indent=2)+"\n",encoding="utf-8")
    print(json.dumps(groups),flush=True)
    return int(not all(x["passed"] for x in observations))
if __name__=="__main__":
    raise SystemExit(main())
