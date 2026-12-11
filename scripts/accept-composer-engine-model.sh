#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
engine="${1:-composer-engine:acceptance}"
engine_id="$(docker image inspect --format '{{.Id}}' "$engine")"
[[ "$engine_id" =~ ^sha256:[0-9a-f]{64}$ ]]
readonly model_image='docker.io/ollama/ollama@sha256:937b59fe25ffdcc9da5bb392243d72f18b2b8e5ddfdd7a29f015ef8e79fb5ba3'
readonly model='qwen2.5:3b-instruct'
readonly prefix="composer-model-${GITHUB_RUN_ID:-local}-$$"
readonly volume="$prefix-cache"
readonly fetch="$prefix-fetch"
readonly serve="$prefix-offline"
cleanup() {
  docker rm -f "$fetch" "$serve" >/dev/null 2>&1 || true
  docker volume rm "$volume" >/dev/null 2>&1 || true
}
trap cleanup EXIT
docker pull --platform linux/amd64 "$model_image"
docker volume create "$volume" >/dev/null
start_server() {
  local name="$1" network="$2"
  docker run -d --pull never --name "$name" --network "$network" \
    --memory 5g --cpus 2 --pids-limit 256 --cap-drop ALL --security-opt no-new-privileges \
    --env OLLAMA_HOST=127.0.0.1:11434 \
    --mount "type=volume,source=$volume,target=/root/.ollama" \
    "$model_image" serve >/dev/null
  for _ in $(seq 1 45); do
    if docker exec "$name" ollama list >/dev/null 2>&1; then return 0; fi
    sleep 2
  done
  docker logs "$name" >&2
  return 1
}
# Network is allowed only for model prefetch. No host ports, credentials or socket.
start_server "$fetch" bridge
timeout 600 docker exec "$fetch" ollama pull "$model"
docker rm -f "$fetch" >/dev/null
# Construction remains offline. The separate read-only registry discovery
# mode needs outbound metadata access; no source is compiled or executed.
mode="${2:-construction}"
case "$mode" in
  construction) network=none; harness=test_engine_real_model.py ;;
  discovery) network=bridge; harness=test_engine_discovery.py ;;
  heldout) network=bridge; harness=test_engine_heldout.py ;;
  *) printf 'Invalid acceptance mode\n' >&2; exit 2 ;;
esac
start_server "$serve" "$network"
if [[ "$mode" == heldout ]]; then
  docker run --rm --pull never --network "container:$serve" --memory 1g --cpus 2 --pids-limit 128 --cap-drop ALL --security-opt no-new-privileges \
    --mount "type=bind,source=$root/tests,target=/suite/tests,readonly" \
    --mount "type=bind,source=$root/scripts,target=/suite/scripts,readonly" \
    --entrypoint python "$engine_id" /suite/tests/test_engine_heldout.py discover
  exit 0
fi
docker run --rm --pull never --network "container:$serve" \
  --memory 1g --cpus 2 --pids-limit 128 --cap-drop ALL --security-opt no-new-privileges \
  --mount "type=bind,source=$root/tests/$harness,target=/tmp/model-acceptance.py,readonly" \
  --entrypoint python "$engine_id" /tmp/model-acceptance.py
