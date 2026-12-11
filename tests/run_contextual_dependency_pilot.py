"""Isolated dependency-parser comparison. No semantic or execution authority."""
import argparse
import ast
import hashlib
import json
from pathlib import Path
from time import perf_counter
from importlib.metadata import version
import spacy

FIELDS = ("actor", "predicate", "condition", "coordination")
FRESH = [
 ("new", "Survey teams measure slopes and document cracks.", "Survey teams", "measure", None, "action"),
 ("new", "Curators catalog pottery and antique furniture.", "Curators", "catalog", None, "object"),
 ("new", "Operators pause and restart.", "Operators", "pause", None, "action"),
 ("new", "If the freezer warms, staff inspect the samples.", "staff", "inspect", "If the freezer warms", "none"),
 ("new", "When a reservation expires, attendants release the seat.", "attendants", "release", "When a reservation expires", "none"),
 ("new", "The museum was founded in 1974.", "The museum", "was", None, "none"),
 ("new", "The workshop has two storage rooms.", "The workshop", "has", None, "none"),
 ("new", "Gardeners select pots and ceramic trays.", "Gardeners", "select", None, "object"),
 ("new", "Reviewers approve drafts and editors publish summaries.", "Reviewers", "approve", None, "action"),
 ("new", "The supervisor must not disclose private records.", "The supervisor", "must", None, "none"),
 ("new", "Unless approval arrives, staff hold the shipment.", "staff", "hold", "Unless approval arrives", "none"),
 ("new", "Nurses and technicians review schedules.", "Nurses and technicians", "review", None, "unresolved"),
]

def baseline_cases(path):
    tree = ast.parse(path.read_text(encoding="utf-8"))
    for node in tree.body:
        if isinstance(node, ast.Assign) and any(isinstance(t,ast.Name) and t.id=="CASES" for t in node.targets):
            cases=ast.literal_eval(node.value)
            if len(cases)!=24: raise ValueError("baseline case count changed")
            return cases
    raise ValueError("baseline cases absent")

def subtree_span(doc, node):
    indices=sorted(t.i for t in node.subtree)
    if indices != list(range(indices[0],indices[-1]+1)):
        return None
    return doc[indices[0]:indices[-1]+1].text

def analyze(nlp, source):
    doc=nlp(source)
    tokens=[]
    cursor=0
    for t in doc:
        if t.idx<cursor or source[cursor:t.idx].strip() or source[t.idx:t.idx+len(t.text)]!=t.text:
            raise ValueError("token coverage lost")
        cursor=t.idx+len(t.text)
        tokens.append({"text":t.text,"pos":t.pos_,"tag":t.tag_,"dep":t.dep_,"head":t.head.i,"start":t.idx,"end":cursor})
    if source[cursor:].strip(): raise ValueError("uncovered suffix")
    roots=[t for t in doc if t.dep_=="ROOT"]
    actor=predicate=condition=None
    coordination="unresolved"
    if len(roots)==1:
        root=roots[0]
        subjects=[t for t in root.children if t.dep_ in ("nsubj","nsubjpass")]
        if len(subjects)==1: actor=subtree_span(doc,subjects[0])
        aux=[t for t in root.children if t.dep_ in ("aux","auxpass","cop") and t.i<root.i]
        # Retain legacy benchmark's first surface verbal predicate, including auxiliaries.
        if root.pos_ in ("VERB","AUX"):
            predicate=min([root]+aux,key=lambda t:t.i).text
        elif aux:
            predicate=min(aux,key=lambda t:t.i).text
        if doc and doc[0].lower_ in ("if","when","unless"):
            marks=[t for t in doc if t.i==0 and t.dep_ in ("mark","advmod") and t.head.dep_=="advcl" and t.head.head==root]
            if len(marks)==1:
                branch=marks[0].head
                span=subtree_span(doc,branch)
                if span and source.startswith(span):
                    condition=span.rstrip(",").strip()
        # Classify conjunctions from grammatical links, not word lists.
        kinds=[]
        for cc in doc:
            if cc.lower_!="and": continue
            if condition is not None and cc.idx<len(condition): continue
            head=cc.head
            conjuncts=[t for t in head.children if t.dep_=="conj" and t.i>cc.i]
            if cc.dep_!="cc" or len(conjuncts)!=1:
                kinds.append("unresolved"); continue
            other=conjuncts[0]
            if head.pos_ in ("VERB","AUX") and other.pos_ in ("VERB","AUX"):
                kinds.append("action")
            elif head.pos_ in ("NOUN","PROPN","PRON") and other.pos_ in ("NOUN","PROPN","PRON") and head.dep_ in ("dobj","obj","pobj","attr","dative"):
                kinds.append("object")
            else:
                kinds.append("unresolved")
        coordination=kinds[0] if kinds and len(set(kinds))==1 else "unresolved" if kinds else "none"
    return dict(actor=actor,predicate=predicate,condition=condition,coordination=coordination,tokens=tokens)

def main():
    p=argparse.ArgumentParser()
    p.add_argument("baseline",type=Path);p.add_argument("report",type=Path)
    args=p.parse_args()
    if args.report.exists():raise SystemExit("refusing overwrite")
    if version("spacy")!="3.8.11" or version("en-core-web-sm")!="3.8.0":raise SystemExit("version mismatch")
    cases=baseline_cases(args.baseline)+FRESH
    t=perf_counter()
    nlp=spacy.load("en_core_web_sm",disable=["ner"])
    load_seconds=perf_counter()-t
    rows=[]
    for group,source,*expected in cases:
        ref=dict(zip(FIELDS,expected))
        t=perf_counter();got=analyze(nlp,source);elapsed=perf_counter()-t
        errors=[k for k in FIELDS if got[k]!=ref[k]]
        rows.append(dict(group=group,source=source,expected=ref,actual=got,errors=errors,seconds=elapsed))
    groups={}
    for group in ("replay","fresh","new"):
        subset=[r for r in rows if r["group"]==group]
        groups[group]=dict(cases=len(subset),complete=sum(not r["errors"] for r in subset),fields={k:sum(k not in r["errors"] for r in subset) for k in FIELDS})
    report=dict(scope="isolated syntactic comparison; no intent or execution authority",spacy=version("spacy"),model=version("en-core-web-sm"),baseline_sha256=hashlib.sha256(args.baseline.read_bytes()).hexdigest(),load_seconds=load_seconds,groups=groups,observations=rows)
    args.report.write_text(json.dumps(report,indent=2)+"\n",encoding="utf-8")
    print(json.dumps(groups),flush=True)
    print("errors:",[(r["source"],r["errors"]) for r in rows if r["errors"]],flush=True)
    return int(any(r["errors"] for r in rows))
if __name__=="__main__":raise SystemExit(main())
