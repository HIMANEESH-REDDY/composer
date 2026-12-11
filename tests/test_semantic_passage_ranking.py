"""Offline passage-level ranking experiment; never executes candidate code.

Fixed scoring rules, exact reviewed corpus, original regression queries and
additional paraphrases. No API-name mappings or target-test output as features.
"""
import json, math, os, re
from collections import Counter
from pathlib import Path
import test_semantic_wrapper_ranking_replay as wrapper
import test_semantic_ranking_replay as replay

S,B,C = replay.S,replay.B,replay.C
FRESH = [
    (S,"Reward a shared leading substring when estimating how alike two spellings are","textdistance","str::jaro_winkler"),
    (S,"Estimate matching based on common consecutive pairs of characters rather than single characters","strsim","sorensen_dice"),
    (S,"Compare strings by the minimum number of character edits divided by the maximum length","strsim","normalized_levenshtein"),
    (B,"Calculate the integrity value from two cumulative modular sums","adler2","adler32_slice"),
    (B,"Compute the IEEE cyclic redundancy checksum of raw bytes","crc32fast","hash"),
    (C,"Check whether a Unicode code point is legal at the beginning of an identifier","unicode-ident","is_xid_start"),
    (C,"Test a Unicode character for validity in the remainder of an identifier","unicode-ident","is_xid_continue"),
]
def passages(row):
    """Separate semantic views and bounded overlapping windows, no rewriting."""
    raw=[row["docs"],row["source"],row["enriched"]]
    result=[]
    for view in raw:
        # Preserve complete descriptions and short passages from longer evidence.
        words=view.split()
        if words:
            result.append(" ".join(words[:100]))
        if len(words)>48:
            for i in range(0,min(len(words),160),32):
                window=" ".join(words[i:i+48])
                if window: result.append(window)
    return list(dict.fromkeys(result))[:15]

def tokenize(s):
    s=re.sub(r"([a-z0-9])([A-Z])",r"\1 \2",s)
    return re.findall(r"[a-z0-9]+",s.lower())

def bm25(query, documents):
    ts=[tokenize(d) for d in documents]
    q=set(tokenize(query))
    n=len(ts)
    avg=sum(map(len,ts))/max(n,1) or 1
    df=Counter(w for doc in ts for w in set(doc))
    scores=[]
    for doc in ts:
        counts=Counter(doc)
        score=0.0
        for w in q:
            tf=counts[w]
            if not tf: continue
            idf=math.log(1+(n-df[w]+0.5)/(df[w]+0.5))
            score+=idf*tf*2.2/(tf+1.2*(0.25+0.75*len(doc)/avg))
        scores.append(score)
    return scores

def main():
    os.environ.update(HF_HUB_OFFLINE="1",TRANSFORMERS_OFFLINE="1",HF_HUB_DISABLE_TELEMETRY="1",
                      TOKENIZERS_PARALLELISM="false",OMP_NUM_THREADS="2",MKL_NUM_THREADS="2")
    corpus=replay.load_corpus()
    cases=replay.DEVELOPMENT+replay.HOLDOUT+FRESH
    splits=[len(replay.DEVELOPMENT),len(replay.HOLDOUT),len(FRESH)]
    docs=[r["source"] for r in corpus]
    chunks=[passages(r) for r in corpus]
    matrices={}
    # Low-cost independent lexical baseline. Compute IDF only in eligible pool.
    lexical=[]
    for sig,q,_,_ in cases:
        eligible=[i for i,r in enumerate(corpus) if r["signature"]==sig]
        scores=[0.0]*len(corpus)
        for i,x in zip(eligible,bm25(q,[corpus[i]["enriched"] for i in eligible])): scores[i]=x
        lexical.append(scores)
    matrices["bm25_enriched"]=lexical
    if os.environ.get("COMPOSER_PASSAGE_LEXICAL_ONLY")!="1":
        import torch
        from transformers import AutoModel,AutoTokenizer
        torch.set_num_threads(2)
        for label,env in [("code","COMPOSER_CODE_MODEL"),("text","COMPOSER_SEMANTIC_MODEL")]:
            path=Path(os.environ[env]).resolve()
            tok=AutoTokenizer.from_pretrained(path,local_files_only=True,trust_remote_code=False)
            model=AutoModel.from_pretrained(path,local_files_only=True,trust_remote_code=False,use_safetensors=True).eval()
            cfg=path/"1_Pooling"/"config.json"
            pooling=json.loads(cfg.read_text()) if cfg.is_file() else {}
            if any(pooling.get(k) for k in ("pooling_mode_max_tokens","pooling_mode_mean_sqrt_len_tokens","pooling_mode_weightedmean_tokens","pooling_mode_lasttoken")):
                raise ValueError("unsupported pooling")
            def encode(items):
                out=[]
                with torch.inference_mode():
                    for i in range(0,len(items),8):
                        t=tok(items[i:i+8],padding=True,truncation=True,max_length=256,return_tensors="pt")
                        h=model(**t).last_hidden_state
                        mask=t["attention_mask"].unsqueeze(-1)
                        pooled=h[:,0] if pooling.get("pooling_mode_cls_token") else (h*mask).sum(1)/mask.sum(1).clamp(min=1)
                        out.append(torch.nn.functional.normalize(pooled,p=2,dim=1))
                return torch.cat(out)
            q=encode([c[1] for c in cases])
            base=q@encode(docs).T
            flat=[p for group in chunks for p in group]
            scores=q@encode(flat).T
            maxima=[]; means=[]; offset=0
            for group in chunks:
                view=scores[:,offset:offset+len(group)]
                maxima.append(view.max(dim=1).values)
                means.append(view.mean(dim=1))
                offset+=len(group)
            mx=torch.stack(maxima,dim=1)
            mean=torch.stack(means,dim=1)
            matrices[label+"_source"]=base.tolist()
            matrices[label+"_passage_max"]=mx.tolist()
            matrices[label+"_passage_mean"]=mean.tolist()
            matrices[label+"_passage_blend"]=((base+mx)/2).tolist()
            del model,tok,q,base,scores,mx,mean,maxima,means,view
            print("MODEL_DONE "+label,flush=True)
        for name,views in [("passage_rrf",["code_passage_blend","text_passage_blend","bm25_enriched"]),
                           ("baseline_rrf",["code_source","text_source","bm25_enriched"])]:
            result=[]
            for i,(sig,*_) in enumerate(cases):
                eligible=[j for j,r in enumerate(corpus) if r["signature"]==sig]
                row=[0.0]*len(corpus)
                for view in views:
                    ordered=sorted(eligible,key=lambda j:(-matrices[view][i][j],corpus[j]["package"],corpus[j]["symbol"]))
                    for rank,j in enumerate(ordered,1): row[j]+=1/(60+rank)
                result.append(row)
            matrices[name]=result
    reports={}
    for name,values in matrices.items():
        assert len(values)==len(cases) and all(len(v)==len(corpus) and all(math.isfinite(x) for x in v) for v in values)
        rows=[]
        for i,(sig,q,pkg,sym) in enumerate(cases):
            eligible=[j for j,r in enumerate(corpus) if r["signature"]==sig]
            ordered=sorted(eligible,key=lambda j:(-values[i][j],corpus[j]["package"],corpus[j]["symbol"]))
            rank=next(k for k,j in enumerate(ordered,1) if (corpus[j]["package"],corpus[j]["symbol"])==(pkg,sym))
            rows.append(dict(query=q,expected=pkg+"::"+sym,top=corpus[ordered[0]]["package"]+"::"+corpus[ordered[0]]["symbol"],rank=rank))
        a,b,c=splits
        reports[name]=dict(development_top1=sum(r["rank"]==1 for r in rows[:a]),regression_top1=sum(r["rank"]==1 for r in rows[a:a+b]),fresh_top1=sum(r["rank"]==1 for r in rows[a+b:]),rows=rows)
        print(name,reports[name]["development_top1"],reports[name]["regression_top1"],reports[name]["fresh_top1"],flush=True)
    print("EVIDENCE_JSON "+json.dumps(dict(splits=splits,candidate_count=len(corpus),strategies=reports)),flush=True)
if __name__=="__main__":
    main()