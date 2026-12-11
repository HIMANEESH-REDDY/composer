"""Explicit offline cross-encoder, separate from the pinned NightJar backend."""
import json
import sys
import time
started = time.monotonic()

path, payload = sys.argv[1:]
is_session, requests = semantic_requests(payload)
require_nightjar_headroom()
import torch
from transformers import AutoModelForSequenceClassification, AutoTokenizer
torch.set_num_threads(2)
tokenizer = AutoTokenizer.from_pretrained(path, local_files_only=True, trust_remote_code=False)
model = AutoModelForSequenceClassification.from_pretrained(path, local_files_only=True, trust_remote_code=False, use_safetensors=True)
model.eval()
if model.config.num_labels != 1:
    raise ValueError("expected single-logit relevance cross-encoder")
def infer(query, documents):
    scores = []
    with torch.inference_mode():
        for start in range(0, len(documents), 4):
            batch = documents[start:start+4]
            tokens = tokenizer([query]*len(batch), batch, padding=True, truncation=True, max_length=256, return_tensors="pt")
            scores.extend(model(**tokens).logits.reshape(-1).tolist())
    return scores

emit_semantic_results(is_session, requests, infer, started)
