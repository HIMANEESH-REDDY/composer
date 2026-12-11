"""Regression through the actual pretrained parser and the surface analysis seam."""
import importlib
import sys
import spacy
nlp = spacy.load("en_core_web_sm", disable=["ner"])
analyze = importlib.import_module(sys.argv[1]).analyze
cases = [
 ("Dispatchers validate permits and notify drivers.", {"coordination":"action"}),
 ("Volunteers photograph exhibits and upload images.", {"coordination":"action"}),
 ("Reviewers approve drafts and editors publish summaries.", {"coordination":"action"}),
 ("When a shipment arrives, receivers scan the manifest.", {"actor":"receivers","condition":"When a shipment arrives"}),
 ("Librarians inspect drills and saws.", {"coordination":"object"}),
 ("Field officers measure rainfall and report flooding.", {"coordination":"unresolved"}),
]
failures=[]
for source, expected in cases:
 result=analyze(nlp,source)
 for field,value in expected.items():
  if result[field]!=value: failures.append((source,field,result[field],value))
print("REGRESSION_FAILURES",failures,flush=True)
raise SystemExit(bool(failures))
