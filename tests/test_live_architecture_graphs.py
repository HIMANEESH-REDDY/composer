"""Held-out graph acceptance, independently defined topology; no oracle in prompt."""
import json,pathlib,shutil,subprocess,sys,tempfile
CASES=[
 ("museum","Build a museum conservation application with an object registry, a condition scanner, a treatment planner, a climate monitor, and an audit report. The condition scanner depends on the object registry. The treatment planner depends on the condition scanner. The audit report depends on the climate monitor. The audit report depends on the treatment planner.",
  ("object-registry","condition-scanner","treatment-planner","climate-monitor","audit-report"),
  [("condition-scanner","object-registry"),("treatment-planner","condition-scanner"),("audit-report","climate-monitor"),("audit-report","treatment-planner")]),
 ("textile","Build a textile sample tracking application with a fabric catalog, a dye registry, a shade evaluator, a sample ledger, and a batch report. The shade evaluator depends on the fabric catalog. The shade evaluator depends on the dye registry. The sample ledger depends on the shade evaluator. The batch report depends on the sample ledger.",
  ("fabric-catalog","dye-registry","shade-evaluator","sample-ledger","batch-report"),
  [("shade-evaluator","fabric-catalog"),("shade-evaluator","dye-registry"),("sample-ledger","shade-evaluator"),("batch-report","sample-ledger")]),
 ("waterworks","Build a water quality management application with a sampling registry, a sensor reader, a calibration service, a quality checker, an alert router, a maintenance planner, a usage ledger, a compliance report, and an export service. The sensor reader depends on the sampling registry. The calibration service depends on the sampling registry. The quality checker depends on the sensor reader. The quality checker depends on the calibration service. The alert router depends on the quality checker. The maintenance planner depends on the alert router. The usage ledger depends on the sensor reader. The compliance report depends on the quality checker. The compliance report depends on the usage ledger. The export service depends on the compliance report. The export service depends on the maintenance planner.",
  ("sampling-registry","sensor-reader","calibration-service","quality-checker","alert-router","maintenance-planner","usage-ledger","compliance-report","export-service"),
  [("sensor-reader","sampling-registry"),("calibration-service","sampling-registry"),("quality-checker","sensor-reader"),("quality-checker","calibration-service"),("alert-router","quality-checker"),("maintenance-planner","alert-router"),("usage-ledger","sensor-reader"),("compliance-report","quality-checker"),("compliance-report","usage-ledger"),("export-service","compliance-report"),("export-service","maintenance-planner")]),
 ("ceramics","Build a ceramics workshop scheduling application. A kiln registry stores available kilns. A firing scheduler depends on the kiln registry. A glaze compatibility service depends on the kiln registry. A firing approval service depends on the firing scheduler. Firing approval depends on glaze compatibility.",
  ("kiln-registry","firing-scheduler","glaze-compatibility","firing-approval"),
  [("firing-scheduler","kiln-registry"),("glaze-compatibility","kiln-registry"),("firing-approval","firing-scheduler"),("firing-approval","glaze-compatibility")]),
 ("seedbank","Build a seed bank application with an accession catalog, a germination monitor, a distribution planner, and a viability report. The germination monitor reads accession data from the catalog. The distribution planner reads the catalog and germination results. The viability report combines catalog records with germination results.",
  ("catalog","germination","distribution","viability"),
  [("germination","catalog"),("distribution","catalog"),("distribution","germination"),("viability","catalog"),("viability","germination")]),
 ("acoustic","Build an acoustic field survey application with a recording catalog, a species classifier, a site registry, and a survey report. The classifier consumes cataloged recordings. The report combines classified species observations with site registry entries.",
  ("recording","classifier","site","report"),
  [("classifier","recording"),("report","classifier"),("report","site")]),
]
def verify(plan, expected, edges, exact=False):
    nodes=[n for n in plan["subsystems"] if n["id"].startswith("inferred-")]
    assert len(nodes)==len(expected),[n["id"] for n in nodes]
    mapped={}
    for term in expected:
        found=[n for n in nodes if term in n["id"]]
        assert len(found)==1,(term,[n["id"] for n in nodes])
        mapped[term]=found[0]
    assert len({n["id"] for n in mapped.values()})==len(expected)
    for child,parent in edges:
        assert mapped[parent]["id"] in mapped[child]["depends_on"],(child,parent,nodes)
    if exact:
        actual={(child,parent) for child,n in mapped.items() for parent,p in mapped.items() if p["id"] in n["depends_on"]}
        assert actual==set(edges),(actual,set(edges))
    decisions={d["id"]:d for d in plan["decisions"]}
    wave={}
    for w in plan["execution_waves"]:
        for id in w["decision_ids"]:
            assert id not in wave
            wave[id]=w["index"]
    assert set(wave)==set(decisions)
    for d in decisions.values():
        assert d["status"]=="planned"
        assert all(wave[p]<wave[d["id"]] for p in d["dependencies"])
    for n in nodes:
        acceptance=n["id"]+"-acceptance"
        assert "security-acceptance" in decisions[acceptance]["dependencies"]
        assert acceptance in decisions["testing-acceptance"]["dependencies"]
    return {"nodes":[n["id"] for n in nodes],"edges_verified":len(edges),"decisions":len(decisions),"waves":len(plan["execution_waves"]),"executed":False}
def main():
    binary=pathlib.Path(sys.argv[1]).resolve(strict=True)
    selected=[case for case in CASES if len(sys.argv)<4 or case[0] in sys.argv[3:]]
    if not selected: raise ValueError("unknown graph acceptance case")
    passed=0
    with tempfile.TemporaryDirectory(prefix="composer-graph-acceptance-") as tmp:
        root=pathlib.Path(tmp); exe=root/binary.name; shutil.copy2(binary,exe)
        for name,requirement,expected,edges in selected:
            print(f"RUNNING {name}",flush=True)
            p=root/"requirement.txt"; p.write_text(requirement,encoding="utf-8")
            try:
                r=subprocess.run([str(exe),sys.argv[2],str(p)],capture_output=True,text=True,timeout=240)
                if r.returncode: raise RuntimeError(r.stderr.strip())
                result=verify(json.loads(r.stdout),expected,edges,exact=True)
                passed+=1
                print(json.dumps(dict(case=name,passed=True,**result)),flush=True)
            except Exception as e:
                print(json.dumps(dict(case=name,passed=False,error=str(e))),flush=True)
    print(f"GRAPH ACCEPTANCE {passed}/{len(selected)}",flush=True)
    return int(passed!=len(selected))
if __name__=="__main__": raise SystemExit(main())
