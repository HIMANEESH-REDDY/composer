import json
from pathlib import Path
import sys
from run_selective_structure_pilot import ambiguity, resolve
data=json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
# Behavioral test of routing and output admission; expected values not sent to model.
rows=data["observations"]
bad=next(x for x in rows if x["actual"]["predicate"] is None)
good=next(x for x in rows if x["source"]=="The archive opened in 1998.")
assert ambiguity(bad["source"],bad["actual"])
assert not ambiguity(good["source"],good["actual"])
def invented(source, actual):
 return {"actor":"invented actor","predicate":"fabricated","condition":None,"coordination":"action"}
assert resolve(bad["source"],bad["actual"],invented)["accepted"] is False
def forbidden(*args):raise AssertionError("unnecessary inference")
assert resolve(good["source"],good["actual"],forbidden)["called"] is False
print("Four routing/admission assertions passed")
