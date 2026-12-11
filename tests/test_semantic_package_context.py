"""Compare package metadata against helper-only relevance using reviewed archives."""
import json
import os
import argparse
from pathlib import Path
import test_semantic_ranking_replay as replay
from test_semantic_rust_model_replay import NEW, rank_rows, split_metrics, memory_gate, evaluation_fingerprint

def prepare_corpus(path):
    corpus=replay.load_corpus()
    cases=replay.DEVELOPMENT+replay.HOLDOUT+NEW
    fingerprint=evaluation_fingerprint(corpus,cases)
    # Separate the trusted, archive-verified extraction from model loading.
    # The caller records the exact fingerprint independently of this file.
    with path.open("x",encoding="utf-8") as f:
        json.dump({"corpus":corpus,"fingerprint":fingerprint},f,ensure_ascii=True)
    print("CORPUS_FINGERPRINT",fingerprint,flush=True)

def read_corpus(path, expected):
    if len(expected)!=64 or any(c not in "0123456789abcdef" for c in expected):
        raise ValueError("explicit SHA-256 corpus fingerprint required")
    if path.stat().st_size>2*1024*1024:
        raise ValueError("oversized corpus")
    payload=json.loads(path.read_text(encoding="utf-8"))
    cases=replay.DEVELOPMENT+replay.HOLDOUT+NEW
    corpus=payload["corpus"]
    if payload["fingerprint"]!=expected or evaluation_fingerprint(corpus,cases)!=expected:
        raise ValueError("corpus fingerprint mismatch")
    return corpus

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--prepare-corpus",type=Path)
    parser.add_argument("--corpus",type=Path)
    parser.add_argument("--fingerprint")
    args=parser.parse_args()
    if args.prepare_corpus:
        if args.corpus or args.fingerprint:
            parser.error("prepare-corpus is exclusive")
        prepare_corpus(args.prepare_corpus)
        return
    if bool(args.corpus)!=bool(args.fingerprint):
        parser.error("corpus and fingerprint must be provided together")
    memory_gate(2)
    os.environ.update(HF_HUB_OFFLINE="1",TRANSFORMERS_OFFLINE="1",TOKENIZERS_PARALLELISM="false",OMP_NUM_THREADS="2",MKL_NUM_THREADS="2")
    corpus=read_corpus(args.corpus,args.fingerprint) if args.corpus else replay.load_corpus()
    cases=replay.DEVELOPMENT+replay.HOLDOUT+NEW
    memory_gate(2)
    from transformers import AutoModelForSequenceClassification, AutoTokenizer
    import torch
    torch.set_num_threads(2)
    path=Path(os.environ["COMPOSER_SEMANTIC_RERANKER"]).resolve()
    tok=AutoTokenizer.from_pretrained(path,local_files_only=True,trust_remote_code=False)
    model=AutoModelForSequenceClassification.from_pretrained(path,local_files_only=True,trust_remote_code=False,use_safetensors=True).eval()
    assert model.config.num_labels==1
    results={}
    for view in ("enriched","package_context"):
        scores=[]
        with torch.inference_mode():
            for _,q,_,_ in cases:
                row=[]
                for i in range(0,len(corpus),2):
                    docs=[r[view] for r in corpus[i:i+2]]
                    inp=tok([q]*len(docs),docs,padding=True,truncation=True,max_length=256,return_tensors="pt")
                    row.extend(model(**inp).logits.reshape(-1).tolist())
                scores.append(row)
        rows=rank_rows(corpus,cases,scores)
        results[view]=dict(earlier=split_metrics(rows[:-len(NEW)]),new=split_metrics(rows[-len(NEW):]),rows=rows)
    print("EVIDENCE_JSON "+json.dumps(dict(candidate_count=len(corpus),corpus_sha256=evaluation_fingerprint(corpus,cases),reranker_revision=path.name,strategies=results)),flush=True)

if __name__=="__main__":
    main()
