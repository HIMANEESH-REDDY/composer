"""Measure requirements-only source selection; never count it as app execution."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import time

FIXTURE = Path(__file__).with_name("requirements-only-polyglot-holdout.json")

def main():
    p=argparse.ArgumentParser()
    p.add_argument("binary",type=Path)
    p.add_argument("model")
    p.add_argument("report",type=Path)
    p.add_argument("--count",type=int,choices=range(1,11),default=10)
    p.add_argument("--api-aware",action="store_true")
    args=p.parse_args()
    applications=json.loads(FIXTURE.read_text(encoding="utf-8"))["applications"]
    results=[]
    for case in applications[:args.count]:
        start=time.monotonic()
        record={"id":case["id"],"discovery_verified":False,"application_verified":False}
        try:
            # Only natural language goes to Composer. Neither expected values nor
            # package names, component catalogs or expected language metadata.
            command=[str(args.binary.resolve(strict=True)),args.model,case["requirement"]]
            if args.api_aware:
                command.append("--api-aware")
            run=subprocess.run(command,
                text=True,encoding="utf-8",errors="replace",capture_output=True,timeout=300 if args.api_aware else 240)
            if run.returncode:
                raise RuntimeError(run.stderr[-2000:])
            proof=json.loads(run.stdout)
            assert proof["component_catalog_supplied"] is False
            assert proof["execution_authorized"] is False
            assert proof["application_verified"] is False
            selected=proof["selections"]
            record["observed_languages"]=[x["language"] for x in selected]
            record["selections"]=selected
            assert len(selected)==len(case["languages"])
            assert sorted(record["observed_languages"])==sorted(case["languages"])
            for item in selected:
                source=item["selected"]
                assert source and source["metadata"] in item["candidates"]
                assert source["metadata"]["language"]==item["language"]
                assert re.fullmatch("[0-9a-f]{40}",source["commit"])
                if args.api_aware and item["language"] in ("Rust","Python"):
                    assert item.get("selected_api") in item.get("observed_apis",[])
                    assert item.get("selected_api")
            record["discovery_verified"]=True
        except Exception as exc:
            record["error"]=str(exc) or type(exc).__name__
        record["seconds"]=round(time.monotonic()-start,2)
        results.append(record)
        summary={"model":args.model,"planned":len(applications),"attempted":len(results),
                 "discovery_verified":sum(r["discovery_verified"] for r in results),
                 "applications_verified":0,"results":results,
                 "scope":"static API-aware discovery only; no application execution" if args.api_aware else "public metadata discovery only; no application execution"}
        args.report.write_text(json.dumps(summary,indent=2,ensure_ascii=False)+"\n",encoding="utf-8")
        print(json.dumps({k:v for k,v in record.items() if k!="selections"},ensure_ascii=False),flush=True)
    return int(any(not r["discovery_verified"] for r in results))
if __name__=="__main__":
    raise SystemExit(main())
