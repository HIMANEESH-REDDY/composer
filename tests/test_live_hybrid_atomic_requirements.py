"""Hybrid CLI evaluation with previous specifications and new authored cases."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
from test_live_atomic_requirements import CASES, run_case
from test_live_staged_atomic_requirements import HOLDOUT

FRESH = [
    {"id":"municipal-tree-care",
     "source":"Arborists inspect trees and assign maintenance visits. Residents submit requests and view status. The visit planner depends on the inspection register. Retain inspection notes for 180 days. Never disclose resident addresses or publish private notes. A satellite map is optional.",
     "expected":[("functional","inspect trees"),("functional","assign maintenance visits"),("functional","submit requests"),("functional","view status"),("dependency","depends on the inspection register"),("constraint","180 days"),("exclusion","Never disclose resident addresses or publish private notes"),("optional","A satellite map is optional")]},
    {"id":"community-theatre",
     "source":"Staff catalog costumes and props. Members reserve costumes and return items. The reservation planner depends on the inventory register. Keep reservation logs for 60 days. Do not export or delete member contact records. A printed receipt is optional.",
     "expected":[("functional","catalog costumes and props"),("functional","reserve costumes"),("functional","return items"),("dependency","depends on the inventory register"),("constraint","60 days"),("exclusion","Do not export or delete member contact records"),("optional","A printed receipt is optional")]},
    {"id":"archive-digitization",
     "source":"Archivists scan manuscripts and record metadata. If a scan fails, staff flag the affected page. The search index depends on the metadata store. Images must be smaller than 25 MB. Never publish restricted manuscripts except when permission is granted. A thumbnail gallery is optional.",
     "expected":[("functional","scan manuscripts"),("functional","record metadata"),("functional","If a scan fails, staff flag the affected page"),("dependency","depends on the metadata store"),("constraint","25 MB"),("unresolved","Never publish restricted manuscripts except when permission is granted"),("optional","A thumbnail gallery is optional")]},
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
    with tempfile.TemporaryDirectory(prefix="composer-hybrid-atomic-") as tmp:
        for group,cases in [("baseline",CASES),("prior_holdout",HOLDOUT),("fresh",FRESH)]:
            for case in cases:
                r=run_case(binary,a.model,case,Path(tmp),("--hybrid",))
                r["group"]=group
                observations.append(r)
                print(json.dumps({k:r.get(k) for k in ("id","group","passed","distinct_correct_atoms","elapsed_seconds","source_integrity","error")}),flush=True)
    groups={g:{"passed":sum(x["passed"] for x in observations if x["group"]==g),"total":len(cases),
               "correct_atoms":sum(x.get("distinct_correct_atoms",0) for x in observations if x["group"]==g),
               "expected_atoms":sum(len(c["expected"]) for c in cases)}
            for g,cases in [("baseline",CASES),("prior_holdout",HOLDOUT),("fresh",FRESH)]}
    report={"scope":"advisory hybrid decomposition; not application construction acceptance","model":a.model,"binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"groups":groups,"observations":observations}
    a.report.write_text(json.dumps(report,indent=2)+"\n",encoding="utf-8")
    print(json.dumps(groups),flush=True)
    return int(not all(x["passed"] for x in observations))

if __name__=="__main__":
    raise SystemExit(main())
