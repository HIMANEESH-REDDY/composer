"""Local pretrained encoder, no remote code, downloads, or generated commands."""
import json
import sys
from pathlib import Path
import torch
from transformers import AutoModel, AutoModelForSequenceClassification, AutoTokenizer

torch.set_num_threads(2)
model_path, reranker_path, context_mode, payload = sys.argv[1:]
query, documents = json.loads(payload)
tokenizer = AutoTokenizer.from_pretrained(model_path, local_files_only=True, trust_remote_code=False)
model = AutoModel.from_pretrained(model_path, local_files_only=True, trust_remote_code=False, use_safetensors=True)
model.eval()
pool_path = Path(model_path) / "1_Pooling" / "config.json"
pool_config = json.loads(pool_path.read_text(encoding="utf-8")) if pool_path.is_file() else {}
if any(pool_config.get(k) for k in ("pooling_mode_max_tokens", "pooling_mode_mean_sqrt_len_tokens", "pooling_mode_weightedmean_tokens", "pooling_mode_lasttoken")):
    raise ValueError("unsupported pooling mode")
use_cls = bool(pool_config.get("pooling_mode_cls_token"))
if use_cls and pool_config.get("pooling_mode_mean_tokens"):
    raise ValueError("ambiguous pooling configuration")
tokens = tokenizer([query, *documents], padding=True, truncation=True, max_length=256, return_tensors="pt")
with torch.inference_mode():
    embeddings = model(**tokens).last_hidden_state
    mask = tokens["attention_mask"].unsqueeze(-1)
    pooled = embeddings[:, 0] if use_cls else (embeddings * mask).sum(1) / mask.sum(1).clamp(min=1)
    pooled = torch.nn.functional.normalize(pooled, p=2, dim=1)
    scores = pooled[1:] @ pooled[0]
embedding_scores = scores.tolist()
del model, tokens, embeddings, pooled, mask, tokenizer, scores
reranker_scores = None
if reranker_path:
    import gc
    gc.collect()
    tokenizer = AutoTokenizer.from_pretrained(reranker_path, local_files_only=True, trust_remote_code=False)
    model = AutoModelForSequenceClassification.from_pretrained(
        reranker_path, local_files_only=True, trust_remote_code=False, use_safetensors=True
    )
    model.eval()
    if model.config.num_labels != 1:
        raise ValueError("expected single-logit relevance cross-encoder")
    reranker_scores = []
    with torch.inference_mode():
        for start in range(0, len(documents), 4):
            batch = documents[start:start+4]
            tokens = tokenizer([query] * len(batch), batch, padding=True,
                               truncation=True, max_length=256, return_tensors="pt")
            reranker_scores.extend(model(**tokens).logits.reshape(-1).tolist())
print(json.dumps({"embedding": embedding_scores, "reranker": reranker_scores}, allow_nan=False))