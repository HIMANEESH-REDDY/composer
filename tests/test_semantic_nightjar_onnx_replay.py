"""Pinned publisher INT8 export trial; never replaces the full-precision result."""
import hashlib
import json
import math
import os
import re
from pathlib import Path
import sys
from time import perf_counter
from test_semantic_rust_model_replay import REPO, REVISION, NEW, rank_rows, split_metrics, evaluation_fingerprint, memory_gate
import test_semantic_ranking_replay as replay

FILE="onnx/model_quantized.onnx"
SHA="4232e176e2ebc27e80e340e83c806420df3d2f5b72bf4db2f005f23ce37f7e65"
EXPORT_SOURCE="b9522c84bad8b17d61373e2ebd7cf53d80c406d4"

def verify(root):
    if root.name != REVISION:
        raise ValueError("wrong pinned revision")
    manifest=json.loads((root/"onnx/manifest.json").read_text(encoding="utf-8"))
    if (manifest["revision"],manifest["pooling"],manifest["normalize"],manifest["dimensions"]) != (EXPORT_SOURCE,"cls",True,768):
        raise ValueError("unexpected export contract")
    if manifest["sha256"]["model_quantized.onnx"]!=SHA:
        raise ValueError("unexpected export digest")
    with (root/FILE).open("rb") as f:
        if hashlib.file_digest(f,"sha256").hexdigest()!=SHA:
            raise ValueError("invalid export bytes")

STOPWORDS={"a","an","the","and","or","but","for","to","of","in","on","with","by","from",
           "as","at","is","are","be","this","that","it","its","while","not","without","rather","instead"}

def lexical_terms(value):
    return {word for word in re.findall(r"[a-z0-9]+",value.lower())
            if len(word)>1 and word not in STOPWORDS}

def lexical_parts(query):
    if any(mark in query for mark in ('"', "'", "`")):
        return query,""
    matches=list(re.finditer(r"\s+(?:rather than|instead of|without|not)\s+",query,re.I))
    if len(matches)!=1:
        return query,""
    match=matches[0]
    positive=query[:match.start()].strip()
    negative=query[match.end():].strip(" .?!")
    if len(lexical_terms(positive))<2 or not lexical_terms(negative):
        return query,""
    raw_negative=set(re.findall(r"[a-z0-9]+",negative.lower()))
    if raw_negative & {"and","or","but"}:
        return query,""
    return positive,negative

def lexical_specificity(query_terms,evidence,candidate):
    if not query_terms:
        return 0.0
    total=matched=0.0
    n=len(evidence)
    for term in query_terms:
        df=sum(term in row for row in evidence)
        weight=math.log((n+1)/(df+1))+1
        total+=weight
        if term in evidence[candidate]:
            matched+=weight
    return matched/total if total else 0.0

def safe_hybrid_rows(corpus,cases,raw,alpha=0.5):
    evidence=[lexical_terms(row["enriched"]) for row in corpus]
    identities=[(row["signature"],row["package"],row["symbol"]) for row in corpus]
    rows=[]
    for i,(signature,query,package,symbol) in enumerate(cases):
        eligible=[j for j,row in enumerate(corpus) if row["signature"]==signature]
        base=sorted(eligible,key=lambda j:(-raw[i][j],corpus[j]["package"],corpus[j]["symbol"]))
        positive,negative=lexical_parts(query)
        positive_terms,negative_terms=lexical_terms(positive),lexical_terms(negative)
        lexical={j:lexical_specificity(positive_terms,evidence,j)
                   -lexical_specificity(negative_terms,evidence,j) for j in eligible}
        shortlist=base[:3]
        shortlist=sorted(shortlist,key=lambda j:(-(raw[i][j]+alpha*lexical[j]),-raw[i][j],
                                                   corpus[j]["package"],corpus[j]["symbol"]))
        ranked=shortlist+base[3:]
        expected=(signature,package,symbol)
        rank=next(k for k,j in enumerate(ranked,1) if identities[j]==expected)
        top=ranked[0]
        rows.append(dict(query=query,rank=rank,expected=f"{package}::{symbol}",
                         selected=f"{corpus[top]['package']}::{corpus[top]['symbol']}",
                         eligible_count=len(eligible),top_score=raw[i][top]+alpha*lexical[top],
                         expected_score=raw[i][identities.index(expected)]))
    return rows

def acceptance_six():
    from test_semantic_multidomain_public import CASES
    from test_semantic_helper_public import CASES_NEW
    picked=[CASES[0],CASES[1],CASES[2],CASES_NEW[0],CASES_NEW[1]]
    converted=[(case[2],case[1],case[3],case[4]) for case in picked]
    converted.append((replay.B,
        "Compute the checksum formed from two running sums modulo 65521 rather than a polynomial CRC",
        "adler2","adler32_slice"))
    return converted

def prepare():
    from huggingface_hub import snapshot_download
    root=Path(snapshot_download(repo_id=REPO,revision=REVISION,
        allow_patterns=[FILE,"onnx/manifest.json","tokenizer.json","tokenizer_config.json"],max_workers=1))
    verify(root)
    print("VERIFIED_INT8_EXPORT",root,flush=True)

def main(contrast=False):
    memory_gate(2)
    root=Path(os.environ["COMPOSER_RUST_MODEL"]).resolve()
    verify(root)
    corpus=replay.load_corpus()
    cases=replay.DEVELOPMENT+replay.HOLDOUT+NEW
    memory_gate(2)
    import numpy as np
    import onnxruntime as ort
    from tokenizers import Tokenizer
    tok=Tokenizer.from_file(str(root/"tokenizer.json"))
    cfg=json.loads((root/"tokenizer_config.json").read_text(encoding="utf-8"))
    pad=cfg["pad_token"]
    if isinstance(pad,dict): pad=pad["content"]
    pad_id=tok.token_to_id(pad)
    if pad_id is None: raise ValueError("missing padding token")
    tok.enable_truncation(max_length=256)
    tok.enable_padding(pad_id=pad_id,pad_token=pad)
    opts=ort.SessionOptions()
    opts.intra_op_num_threads=2
    opts.inter_op_num_threads=1
    opts.enable_mem_pattern=False
    started=perf_counter()
    session=ort.InferenceSession(str(root/FILE),sess_options=opts,providers=["CPUExecutionProvider"])
    if {v.name for v in session.get_inputs()}!={"input_ids","attention_mask"} or [v.name for v in session.get_outputs()]!=["last_hidden_state"]:
        raise ValueError("unexpected ONNX model interface")
    def encode(values):
        rows=[]
        for i in range(0,len(values),2):
            enc=tok.encode_batch(values[i:i+2])
            hidden=session.run(["last_hidden_state"],{"input_ids":np.asarray([e.ids for e in enc],dtype=np.int64),"attention_mask":np.asarray([e.attention_mask for e in enc],dtype=np.int64)})[0]
            v=hidden[:,0,:]
            if v.shape!=(len(enc),768) or not np.isfinite(v).all() or np.any(np.linalg.norm(v,axis=1)==0):
                raise ValueError("invalid embedding")
            rows.extend(v/np.linalg.norm(v,axis=1,keepdims=True))
        return np.asarray(rows)
    q=encode([c[1] for c in cases])
    strategies={}
    if contrast:
        from test_semantic_contrast import contrast_parts, contrast_scores
        clauses=[contrast_parts(c[1]) for c in cases]
        active=[i for i,p in enumerate(clauses) if p is not None]
        positives=encode([clauses[i][0] for i in active]) if active else None
        negatives=encode([clauses[i][1] for i in active]) if active else None
    for view in ("docs","source","enriched","package_context"):
        vectors=encode([r[view] for r in corpus])
        raw=(q@vectors.T).tolist()
        rows=rank_rows(corpus,cases,raw)
        if view=="docs":
            safe=safe_hybrid_rows(corpus,cases,raw)
            six=acceptance_six()
            six_raw=(encode([case[1] for case in six])@vectors.T).tolist()
            six_rows=safe_hybrid_rows(corpus,six,six_raw)
            raw_metrics=split_metrics(rows)
            safe_metrics=split_metrics(safe)
            six_metrics=split_metrics(six_rows)
            if six_metrics["top1"]!=len(six):
                raise AssertionError(("NightJar acceptance regression",six_rows))
            if safe_metrics["top1"]<raw_metrics["top1"] or safe_metrics["top3"]<raw_metrics["top3"]:
                raise AssertionError(("safe fusion regressed model recall",raw_metrics,safe_metrics))
            strategies["nightjar_safe_hybrid_docs"]=dict(
                alpha=0.5,shortlist=3,full=safe_metrics,acceptance=six_metrics,
                raw_full=raw_metrics,rows=safe,acceptance_rows=six_rows)
        if contrast:
            adjusted=[r[:] for r in raw]
            if active:
                pos=(positives@vectors.T).tolist()
                neg=(negatives@vectors.T).tolist()
                for k,i in enumerate(active):
                    adjusted[i]=contrast_scores(raw[i],pos[k],neg[k])
            cr=rank_rows(corpus,cases,adjusted)
            strategies["contrast_"+view]=dict(earlier=split_metrics(cr[:-len(NEW)]),new=split_metrics(cr[-len(NEW):]),rows=cr,adjusted_queries=len(active))
        strategies["nightjar_int8_"+view]=dict(earlier=split_metrics(rows[:-len(NEW)]),new=split_metrics(rows[-len(NEW):]),rows=rows)
    print("EVIDENCE_JSON "+json.dumps(dict(model=REPO,revision=REVISION,export_source=EXPORT_SOURCE,quantization="dynamic_int8",sha256=SHA,corpus_sha256=evaluation_fingerprint(corpus,cases),seconds=perf_counter()-started,strategies=strategies)),flush=True)
if __name__=="__main__":
    if sys.argv[1:]==["--prepare"]:prepare()
    elif not sys.argv[1:]:main()
    elif sys.argv[1:]==["--contrast"]:main(contrast=True)
    else:raise SystemExit("use --prepare, --contrast or no arguments")
