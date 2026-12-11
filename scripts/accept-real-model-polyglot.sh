#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
readonly image='docker.io/ollama/ollama@sha256:937b59fe25ffdcc9da5bb392243d72f18b2b8e5ddfdd7a29f015ef8e79fb5ba3'
readonly name="composer-polyglot-model-${GITHUB_RUN_ID:-local}-$$"
readonly volume="$name-cache"
cleanup() {
  docker rm -f "$name" >/dev/null 2>&1 || true
  docker volume rm "$volume" >/dev/null 2>&1 || true
}
trap cleanup EXIT
docker pull --platform linux/amd64 "$image"
docker volume create "$volume" >/dev/null
docker run --detach --pull never --name "$name" --memory 5g --cpus 2 --pids-limit 256 \
  --cap-drop ALL --security-opt no-new-privileges \
  --publish 127.0.0.1:11434:11434 --env OLLAMA_HOST=0.0.0.0:11434 \
  --mount "type=volume,source=$volume,target=/root/.ollama" "$image" serve >/dev/null
for _ in $(seq 1 45); do
  if docker exec "$name" ollama list >/dev/null 2>&1; then break; fi
  sleep 2
done
timeout 600 docker exec "$name" ollama pull qwen2.5:3b-instruct
python3 - <<'PY'
import json, urllib.request
with urllib.request.urlopen("http://127.0.0.1:11434/api/tags",timeout=10) as response:
    models=json.load(response)["models"]
assert any(m["name"]=="qwen2.5:3b-instruct" and m["digest"]=="357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b" for m in models)
print("PASS pinned model manifest")
PY
bash scripts/accept-polyglot-domain-parity.sh "${1:-real-model}"
