"""Pinned Rust-inclusive upstream model evaluation; no remote model code.

Run explicitly with adequate RAM. Only reviewed candidate corpus is encoded.
No third-party Rust is executed by this rank-only experiment.
"""
import hashlib
import math
from time import perf_counter
import json
import os
from pathlib import Path
import subprocess
import sys

import test_semantic_ranking_replay as replay

REPO = "Shuu12121/NightJar-CodeSearch-Embedding"
REVISION = "d53613dac376a7177fd7089664124200f1dfd5a3"
WEIGHT_SHA256 = "9e4b5d2ce23636ca8ab75c1f4c66da70609a7238f291bf12314708526f61232c"
FILES = ["config.json", "tokenizer.json", "tokenizer_config.json",
         "1_Pooling/config.json", "model.safetensors", "README.md"]

def prepare():
    from huggingface_hub import snapshot_download
    root = Path(snapshot_download(repo_id=REPO, revision=REVISION,
                                  allow_patterns=FILES, max_workers=1))
    verify(root)
    print("PINNED_MODEL", REPO, REVISION, flush=True)
    print(root, flush=True)

def verify(root):
    if root.name != REVISION or any(not (root / name).is_file() for name in FILES):
        raise ValueError("incomplete pinned model snapshot")
    with (root / "model.safetensors").open("rb") as handle:
        digest = hashlib.file_digest(handle, "sha256").hexdigest()
    if digest != WEIGHT_SHA256:
        raise ValueError("model weight digest mismatch")
    cfg = json.loads((root / "config.json").read_text(encoding="utf-8"))
    pooling = json.loads((root / "1_Pooling/config.json").read_text(encoding="utf-8"))
    if cfg.get("model_type") != "modernbert" or not pooling.get("pooling_mode_cls_token"):
        raise ValueError("unexpected architecture or pooling")
    if any(v for k,v in pooling.items() if k.startswith("pooling_mode_") and k!="pooling_mode_cls_token"):
        raise ValueError("unsupported extra pooling")

# Contrast near-neighbor behavior rather than exact API names. Fixed before
# scoring; no model was used to author these additional descriptions.
NEW = [
 (replay.S, "Compare transposed letters using matching windows and divide the transposition count by two", "strsim", "jaro"),
 (replay.S, "Prefer the same leading letters, but only boost an already high base matching score", "strsim", "jaro_winkler"),
 (replay.S, "Ignore isolated matching letters unless the neighboring two-letter fragments overlap", "strsim", "sorensen_dice"),
 (replay.S, "Convert the minimum single-character edit count to similarity relative to the longer string", "strsim", "normalized_levenshtein"),
 (replay.B, "Compute the reflected IEEE 32-bit polynomial checksum rather than an additive checksum", "crc32fast", "hash"),
 (replay.B, "Compute a two-accumulator modular checksum whose empty-buffer value is one", "adler2", "adler32_slice"),
 (replay.C, "Check the Unicode property for starting a programming identifier, not its continuation", "unicode-ident", "is_xid_start"),
 (replay.C, "Check the Unicode continuation property that permits combining marks and decimal digits", "unicode-ident", "is_xid_continue"),
]

def rank_rows(corpus, cases, scores):
    if len(scores) != len(cases) or any(
        len(row) != len(corpus) or any(not math.isfinite(v) for v in row)
        for row in scores
    ):
        raise ValueError("invalid score matrix")
    identities = [(r["signature"], r["package"], r["symbol"]) for r in corpus]
    if len(set(identities)) != len(identities):
        raise ValueError("duplicate candidate identity")
    rows = []
    for i, (sig, query, pkg, sym) in enumerate(cases):
        eligible = [j for j, r in enumerate(corpus) if r["signature"] == sig]
        if (sig, pkg, sym) not in identities:
            raise ValueError("missing expected API in reviewed corpus")
        ranked = sorted(eligible, key=lambda j: (-scores[i][j], corpus[j]["package"], corpus[j]["symbol"]))
        rank = next(k for k,j in enumerate(ranked,1) if identities[j] == (sig,pkg,sym))
        top = ranked[0]
        rows.append(dict(query=query, rank=rank, expected=f"{pkg}::{sym}",
                         selected=f"{corpus[top]['package']}::{corpus[top]['symbol']}",
                         eligible_count=len(eligible), top_score=scores[i][top],
                         expected_score=scores[i][identities.index((sig,pkg,sym))]))
    return rows

def split_metrics(rows):
    if not rows:
        raise ValueError("empty evaluation split")
    return dict(count=len(rows), top1=sum(r["rank"]==1 for r in rows),
                top3=sum(r["rank"]<=3 for r in rows),
                mrr=sum(1/r["rank"] for r in rows)/len(rows))

def evaluation_fingerprint(corpus, cases):
    payload=json.dumps({"corpus":corpus,"cases":cases,"max_length":256,"batch_size":2},
                       sort_keys=True,ensure_ascii=True,separators=(",",":")).encode("utf-8")
    return hashlib.sha256(payload).hexdigest()

def memory_gate(min_gib):
    if os.name=="nt":
        free=int(subprocess.check_output(["powershell","-NoProfile","-Command",
            "(Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory"],text=True).strip())
        if free < min_gib*1024*1024:
            raise SystemExit(f"BLOCKED: {free} KiB; require {min_gib} GiB for selected model replay")

def evaluate(stage="all"):
    if stage not in ("all","baseline","nightjar"):
        raise ValueError("invalid stage")
    memory_gate(2 if stage=="baseline" else 3)
    root=None
    if stage!="baseline":
        root=Path(os.environ["COMPOSER_RUST_MODEL"]).resolve()
        verify(root)
    os.environ.update(HF_HUB_OFFLINE="1",TRANSFORMERS_OFFLINE="1",TOKENIZERS_PARALLELISM="false",OMP_NUM_THREADS="2",MKL_NUM_THREADS="2")
    corpus=replay.load_corpus()
    import torch
    from transformers import AutoModel, AutoTokenizer
    torch.set_num_threads(2)
    cases=replay.DEVELOPMENT+replay.HOLDOUT+NEW
    strategies={}
    models=[]
    if stage!="nightjar":
        models.append(("baseline",Path(os.environ["COMPOSER_CODE_MODEL"]).resolve()))
        if os.environ.get("COMPOSER_TEXT_MODEL"):
            models.append(("text_baseline",Path(os.environ["COMPOSER_TEXT_MODEL"]).resolve()))
    if stage!="baseline":
        models.append(("rust_inclusive",root))
    fingerprint=evaluation_fingerprint(corpus,cases)
    print("CORPUS_FINGERPRINT",fingerprint,flush=True)
    timings = {}
    for label,path in models:
        memory_gate(3 if label=="rust_inclusive" else 2)
        started = perf_counter()
        tok=AutoTokenizer.from_pretrained(path,local_files_only=True,trust_remote_code=False)
        model=AutoModel.from_pretrained(path,local_files_only=True,trust_remote_code=False,use_safetensors=True).eval()
        cfg=json.loads((path/"1_Pooling/config.json").read_text(encoding="utf-8"))
        def encode(values):
            out=[]
            with torch.inference_mode():
                for i in range(0,len(values),2):
                    x=tok(values[i:i+2],padding=True,truncation=True,max_length=256,return_tensors="pt")
                    h=model(**x).last_hidden_state
                    m=x["attention_mask"].unsqueeze(-1)
                    v=h[:,0] if cfg.get("pooling_mode_cls_token") else (h*m).sum(1)/m.sum(1).clamp(min=1)
                    out.append(torch.nn.functional.normalize(v,p=2,dim=1))
            return torch.cat(out)
        q=encode([c[1] for c in cases])
        for view in ("docs","source","enriched"):
            scores=(q@encode([r[view] for r in corpus]).T).tolist()
            rows=rank_rows(corpus,cases,scores)
            earlier=split_metrics(rows[:-len(NEW)])
            new=split_metrics(rows[-len(NEW):])
            strategies[label+"_"+view]=dict(earlier_top1=earlier["top1"],
                new_top1=new["top1"], earlier=earlier, new=new, rows=rows)
        timings[label]=perf_counter()-started
        print("MODEL_DONE",label,"seconds",round(timings[label],3),flush=True)
        del model,tok,q
        import gc
        gc.collect()
    print("EVIDENCE_JSON "+json.dumps(dict(stage=stage,corpus_sha256=fingerprint,model=REPO,revision=REVISION,weight_sha256=WEIGHT_SHA256,earlier_count=len(cases)-len(NEW),new_count=len(NEW),candidate_count=len(corpus),model_revisions={name:path.name for name,path in models},seconds=timings,strategies=strategies)),flush=True)

if __name__=="__main__":
    if sys.argv[1:]==["--prepare"]: prepare()
    elif not sys.argv[1:]: evaluate()
    elif sys.argv[1:] == ["--baseline-only"]: evaluate("baseline")
    elif sys.argv[1:] == ["--nightjar-only"]: evaluate("nightjar")
    else: raise SystemExit("use --prepare, --baseline-only, --nightjar-only or no arguments")
