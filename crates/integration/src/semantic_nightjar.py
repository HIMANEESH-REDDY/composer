"""Pinned, opt-in CPU INT8 encoder. No network, dynamic model code or reranker."""
import hashlib
import json
import sys
import time
started = time.monotonic()
from pathlib import Path

model_path, reranker_path, context_mode, payload = sys.argv[1:]
model = Path(model_path)
if model.name != "model_quantized.onnx" or model.parent.name != "onnx" or reranker_path:
    raise ValueError("expected explicit pinned NightJar INT8 file without reranker")
root = model.parent.parent
pins = {
    "onnx/model_quantized.onnx": "4232e176e2ebc27e80e340e83c806420df3d2f5b72bf4db2f005f23ce37f7e65",
    "onnx/manifest.json": "8c4c6ea22e7ae23b949dbfaf61e69bfcf0786254f8aeb088bec0e1b1e128caa8",
    "tokenizer.json": "3c580a23b9549a9da1c5f2b6d9f5d923215cc5d6b6f93b46ffa149a3c39c0f6b",
    "tokenizer_config.json": "7b122e7cfbb9cacb94f6cef07809bf88e2cd3d188db684650cc963ac255a8f7c",
}
# Load the exact verified bytes, not a path that can change between hash and use.
def pinned_bytes(relative, limit):
    with (root / relative).open("rb") as handle:
        data = handle.read(limit + 1)
    if len(data) > limit or hashlib.sha256(data).hexdigest() != pins[relative]:
        raise ValueError("invalid pinned NightJar artifact: " + relative)
    return data

require_nightjar_headroom()
model_bytes = pinned_bytes("onnx/model_quantized.onnx", 110392861)
manifest = json.loads(pinned_bytes("onnx/manifest.json", 65536))
if (manifest["revision"], manifest["pooling"], manifest["normalize"], manifest["dimensions"]) != ("b9522c84bad8b17d61373e2ebd7cf53d80c406d4", "cls", True, 768):
    raise ValueError("invalid model interface manifest")
tokenizer_json = pinned_bytes("tokenizer.json", 8*1024*1024).decode("utf-8")
cfg = json.loads(pinned_bytes("tokenizer_config.json", 1024*1024))
is_session, requests = semantic_requests(payload)
import numpy as np
import onnxruntime as ort
from tokenizers import Tokenizer
tok = Tokenizer.from_str(tokenizer_json)
pad = cfg["pad_token"]
if isinstance(pad, dict):
    pad = pad["content"]
pad_id = tok.token_to_id(pad)
if pad_id is None:
    raise ValueError("missing padding token")
tok.enable_truncation(max_length=256)
tok.enable_padding(pad_id=pad_id, pad_token=pad)
opts = ort.SessionOptions()
opts.intra_op_num_threads = 2
opts.inter_op_num_threads = 1
opts.enable_mem_pattern = False
session = ort.InferenceSession(model_bytes, sess_options=opts, providers=["CPUExecutionProvider"])
del model_bytes
if {v.name for v in session.get_inputs()} != {"input_ids", "attention_mask"} or [v.name for v in session.get_outputs()] != ["last_hidden_state"]:
    raise ValueError("unexpected ONNX interface")
def infer(query, docs):
    rows = []
    values = [query, *docs]
    for i in range(0,len(values),2):
        enc = tok.encode_batch(values[i:i+2])
        hidden = session.run(["last_hidden_state"], {"input_ids": np.asarray([e.ids for e in enc], dtype=np.int64), "attention_mask": np.asarray([e.attention_mask for e in enc], dtype=np.int64)})[0]
        v = hidden[:,0,:]
        norm = np.linalg.norm(v,axis=1,keepdims=True)
        if v.shape != (len(enc),768) or not np.isfinite(v).all() or not np.isfinite(norm).all() or np.any(norm == 0):
            raise ValueError("invalid embedding")
        rows.extend(v/norm)
    vectors = np.asarray(rows)
    return {"embedding": (vectors[1:] @ vectors[0]).tolist(), "reranker": None}

emit_semantic_results(is_session, requests, infer, started)
