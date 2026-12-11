"""Replay exact archive-verified Composer candidate documents without running upstream code.

Compare fixed scoring strategies on a development set and separately report a
frozen additional query set. Ranking alone is not integration acceptance.
"""
import json
import os
import tempfile
from pathlib import Path
from time import perf_counter

from test_semantic_multidomain_public import SOURCES, CASES
from test_pinned_public_multifile import CACHE, run
from test_contract_driven_public import candidate

# Additional descriptions are authored independently of the model scores.
S = "ported(&str,&str)->f64"
B = "ported(&[u8])->u32"
C = "ported(char)->bool"
HOLDOUT = [
    (S, "Score two texts by the proportion of neighboring letter pairs they have in common", "strsim", "sorensen_dice"),
    (S, "Return a similarity in the unit interval based on the fewest insertions, deletions and substitutions", "strsim", "normalized_levenshtein"),
    (S, "Match nearby characters while accounting for transpositions without a prefix bonus", "strsim", "jaro"),
    (S, "Increase a transposition-aware similarity score when the beginning of both words matches", "strsim", "jaro_winkler"),
    (B, "Calculate a 32-bit integrity check with the polynomial used in gzip", "crc32fast", "hash"),
    (B, "Compute the checksum formed from two running sums modulo 65521", "adler2", "adler32_slice"),
    (C, "Can this character occupy the first position of a Unicode identifier?", "unicode-ident", "is_xid_start"),
    (C, "Can this character occur after the first character in a Unicode identifier, including digits?", "unicode-ident", "is_xid_continue"),
]
DEVELOPMENT = [(sig, query, pkg, sym) for _, query, sig, pkg, sym, _ in CASES]

def load_corpus():
    with tempfile.TemporaryDirectory(prefix="composer-rank-eval-") as tmp:
        root = Path(tmp)
        inv = root / "inventory.json"
        corpus = root / "corpus.json"
        inv.write_text(json.dumps(dict(schema_version=2,
            approved_sources=[candidate(p,v,s,r,c) for p,v,r,c,h,syms in SOURCES for s in syms],
            archive_sha256={p+"@"+v:h for p,v,r,c,h,syms in SOURCES})), encoding="utf-8")
        env = dict(COMPOSER_EVAL_INVENTORY=str(inv), COMPOSER_EVAL_REGISTRY=str(CACHE), COMPOSER_EVAL_CORPUS=str(corpus))
        # The helper executes only trusted Composer's extraction code.
        old = {k:os.environ.get(k) for k in env}
        os.environ.update(env)
        try:
            run("cargo","test","--locked","--offline","--jobs","1","-p","composer-integration","--lib",
                "semantic_retrieval::evaluation::export_semantic_evaluation_corpus","--","--exact","--ignored",timeout=120)
            return json.loads(corpus.read_text(encoding="utf-8"))
        finally:
            for k,v in old.items():
                if v is None: os.environ.pop(k,None)
                else: os.environ[k]=v

def add_fusion_strategies(matrices, corpus, cases):
    import math
    base = ("cross_docs", "cross_source", "cross_enriched", "code_source", "text_source")
    for view in base:
        values=matrices[view]
        if len(values)!=len(cases) or any(len(row)!=len(corpus) or any(not math.isfinite(v) for v in row) for row in values):
            raise ValueError("inconsistent or non-finite candidate scores")
    if any(not any(r["signature"]==case[0] for r in corpus) for case in cases):
        raise ValueError("query has no eligible candidates")
    # Fixed, equal-weight multi-view strategies, never tuned by query/domain.
    for name, views in [
        ("cross_dual_mean", ["cross_source", "cross_enriched"]),
        ("cross_three_mean", ["cross_docs", "cross_source", "cross_enriched"]),
    ]:
        matrices[name] = [[sum(matrices[v][i][j] for v in views)/len(views)
                           for j in range(len(corpus))] for i in range(len(cases))]
    # Rank fusion handles differently scaled scores without learned weights.
    # Only type-eligible candidates participate in each query's rank list.
    for name, views in [
        ("rrf_dual", ["cross_source", "cross_enriched"]),
        ("rrf_three", ["cross_source", "cross_enriched", "code_source"]),
        ("rrf_all_views", ["cross_docs", "cross_source", "cross_enriched", "code_source", "text_source"]),
    ]:
        matrix = []
        for i, (sig, _, _, _) in enumerate(cases):
            eligible = [j for j,r in enumerate(corpus) if r["signature"] == sig]
            scores = [0.0]*len(corpus)
            for view in views:
                ordered = sorted(eligible, key=lambda j: (-matrices[view][i][j], corpus[j]["package"], corpus[j]["symbol"]))
                for rank,j in enumerate(ordered,1):
                    scores[j] += 1.0/(60+rank)
            matrix.append(scores)
        matrices[name]=matrix
    return matrices

def main():
    os.environ.update(HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", HF_HUB_DISABLE_TELEMETRY="1",
                      TOKENIZERS_PARALLELISM="false", OMP_NUM_THREADS="2", MKL_NUM_THREADS="2")
    corpus=load_corpus()
    import torch
    from transformers import AutoModel, AutoTokenizer, AutoModelForSequenceClassification
    torch.set_num_threads(2)
    cases=DEVELOPMENT+HOLDOUT
    model_paths={"code":Path(os.environ["COMPOSER_CODE_MODEL"]).resolve(),
                 "text":Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()}
    matrices={}
    queries=[q for _,q,_,_ in cases]
    docs=[r["docs"] for r in corpus]
    sources=[r["source"] for r in corpus]
    enriched=[r["enriched"] for r in corpus]
    for label,path in model_paths.items():
        started=perf_counter()
        tok=AutoTokenizer.from_pretrained(path,local_files_only=True,trust_remote_code=False)
        model=AutoModel.from_pretrained(path,local_files_only=True,trust_remote_code=False,use_safetensors=True).eval()
        cfg=path/"1_Pooling"/"config.json"
        pooling=json.loads(cfg.read_text()) if cfg.is_file() else {}
        if any(pooling.get(k) for k in ("pooling_mode_max_tokens","pooling_mode_mean_sqrt_len_tokens","pooling_mode_weightedmean_tokens","pooling_mode_lasttoken")):
            raise ValueError("unsupported pooling")
        def encode(values):
            chunks=[]
            with torch.inference_mode():
                for i in range(0,len(values),8):
                    inputs=tok(values[i:i+8],padding=True,truncation=True,max_length=256,return_tensors="pt")
                    hidden=model(**inputs).last_hidden_state
                    mask=inputs["attention_mask"].unsqueeze(-1)
                    pooled=hidden[:,0] if pooling.get("pooling_mode_cls_token") else (hidden*mask).sum(1)/mask.sum(1).clamp(min=1)
                    chunks.append(torch.nn.functional.normalize(pooled,p=2,dim=1))
            return torch.cat(chunks)
        q=encode(queries)
        d=q@encode(docs).T
        c=q@encode(sources).T
        matrices[label+"_docs"]=d.tolist()
        matrices[label+"_source"]=c.tolist()
        e=q@encode(enriched).T
        matrices[label+"_mean"]=((d+c)/2).tolist()
        matrices[label+"_enriched"]=e.tolist()
        matrices[label+"_enriched_mean"]=((d+e)/2).tolist()
        del e
        del model,tok,q,d,c
        print(f"MODEL {label} seconds={perf_counter()-started:.2f}",flush=True)
    path=Path(os.environ["COMPOSER_SEMANTIC_RERANKER"]).resolve()
    tok=AutoTokenizer.from_pretrained(path,local_files_only=True,trust_remote_code=False)
    model=AutoModelForSequenceClassification.from_pretrained(path,local_files_only=True,trust_remote_code=False,use_safetensors=True).eval()
    assert model.config.num_labels==1
    for label,documents in [("cross_docs",docs),("cross_source",sources),("cross_enriched",enriched)]:
        matrix=[]
        with torch.inference_mode():
            for query in queries:
                scores=[]
                for i in range(0,len(documents),4):
                    batch=documents[i:i+4]
                    inp=tok([query]*len(batch),batch,padding=True,truncation=True,max_length=256,return_tensors="pt")
                    scores.extend(model(**inp).logits.reshape(-1).tolist())
                matrix.append(scores)
        matrices[label]=matrix
    del model,tok
    add_fusion_strategies(matrices, corpus, cases)
    reports={}
    for mode,matrix in matrices.items():
        rows=[]
        for i,(sig,query,pkg,sym) in enumerate(cases):
            eligible=[j for j,r in enumerate(corpus) if r["signature"]==sig]
            assert any((corpus[j]["package"],corpus[j]["symbol"])==(pkg,sym) for j in eligible)
            ranking=sorted(eligible,key=lambda j:(-matrix[i][j],corpus[j]["package"],corpus[j]["symbol"]))
            rank=next(k for k,j in enumerate(ranking,1) if (corpus[j]["package"],corpus[j]["symbol"])==(pkg,sym))
            rows.append(dict(query=query,expected=f"{pkg}::{sym}",top=f"{corpus[ranking[0]]['package']}::{corpus[ranking[0]]['symbol']}",rank=rank,split="development" if i<len(DEVELOPMENT) else "additional"))
        reports[mode]=dict(development_top1=sum(r["rank"]==1 for r in rows[:len(DEVELOPMENT)]),
                           additional_top1=sum(r["rank"]==1 for r in rows[len(DEVELOPMENT):]),
                           top2=sum(r["rank"]<=2 for r in rows),
                           top3=sum(r["rank"]<=3 for r in rows),
                           mean_reciprocal_rank=sum(1.0/r["rank"] for r in rows)/len(rows),
                           rows=rows)
    print("EVIDENCE_JSON "+json.dumps(dict(development_count=len(DEVELOPMENT),additional_count=len(HOLDOUT),
          candidate_count=len(corpus),model_revisions={k:p.name for k,p in model_paths.items()},reranker_revision=path.name,strategies=reports)),flush=True)
    for mode,r in reports.items():
        print(mode,r["development_top1"],r["additional_top1"],flush=True)

if __name__=="__main__":
    main()
