"""New authored structural references; not independent human adjudication."""
import json
import sys
from pathlib import Path
import spacy
from run_contextual_dependency_revision import analyze
CASES=[
 ("Restoration teams clean paintings and photograph damage.","Restoration teams","clean",None,"action"),
 ("The depot stocks valves and copper fittings.","The depot","stocks",None,"object"),
 ("If a shipment is late, coordinators contact suppliers.","coordinators","contact","If a shipment is late","none"),
 ("Technicians calibrate and test.","Technicians","calibrate",None,"action"),
 ("Librarians and archivists review requests.","Librarians and archivists","review",None,"unresolved"),
 ("Exhibitors submit plans and curators approve displays.","Exhibitors","submit",None,"action"),
 ("The studio was renovated in 2012.","The studio","was",None,"none"),
 ("When a pump stops, operators record faults and notify supervisors.","operators","record","When a pump stops","action"),
]
nlp=spacy.load("en_core_web_sm",disable=["ner"])
fields=("actor","predicate","condition","coordination")
rows=[]
for source,*expected in CASES:
 ref=dict(zip(fields,expected))
 got=analyze(nlp,source)
 rows.append(dict(group="fresh_indexed",source=source,expected=ref,actual=got,errors=[k for k in fields if ref[k]!=got[k]]))
p=Path(sys.argv[1]);assert not p.exists()
p.write_text(json.dumps({"observations":rows},indent=2)+"\n",encoding="utf-8")
print("Fresh parser records",len(rows),"complete",sum(not x["errors"] for x in rows),flush=True)
