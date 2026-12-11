#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
log="${1:?current-run discovery log required}"
mode="${2:-baseline}"
[[ "$mode" == baseline || "$mode" == heldout ]]
engine=composer-engine:acceptance
verifier="$(docker image inspect --format '{{.Id}}' rust:1.99-slim)"
engine_id="$(docker image inspect --format '{{.Id}}' "$engine")"
# The host only provisions a unique job directory and constrained worker launcher.
job="$(mktemp -d)"
control="$(mktemp -d)"
broker_pid=''
cleanup() {
  if [[ -n "$broker_pid" ]]; then kill "$broker_pid" 2>/dev/null || true; wait "$broker_pid" || true; fi
  rm -rf -- "$job" "$control"
}
trap cleanup EXIT
mkdir -p "$job/cargo/registry" "$control/bin"
cp scripts/composer_verifier_broker.py "$control/bin/docker"
chmod 755 "$control/bin/docker"
cp "$log" "$job/discovery.log"
python3 scripts/composer_verifier_broker.py "$control/verifier.sock" "$job" "$verifier" "$engine_id" &
broker_pid=$!
for _ in $(seq 1 50); do [[ -S "$control/verifier.sock" ]] && break; sleep 0.2; done
[[ -S "$control/verifier.sock" ]]
# Same absolute job path on both sides, never mount the host Docker socket.
# Network is needed for metadata-only candidate recovery and package prefetch;
# the broker's compiler and runtime workers have --network=none.
docker run --rm --pull never --network bridge --cap-drop ALL \
  --security-opt no-new-privileges --memory 2g --cpus 2 --pids-limit 128 \
  --user "$(id -u):$(id -g)" \
  --mount "type=bind,source=$job,target=$job" \
  --mount "type=bind,source=$control,target=/broker,readonly" \
  --mount "type=bind,source=$root/tests,target=/suite/tests,readonly" \
  --mount "type=bind,source=$root/scripts,target=/suite/scripts,readonly" \
  --env "COMPOSER_VERIFIER_SOCKET=/broker/verifier.sock" \
  --env "TMPDIR=$job" --env "HOME=$job" --env "CARGO_HOME=$job/cargo" --env "COMPOSER_ACCEPTANCE_MODE=$mode" \
  --entrypoint /bin/sh "$engine_id" -ec '
    test ! -S /var/run/docker.sock
    test "$(id -u)" -ne 0
    export PATH="/broker/bin:$PATH"
    if [ "$COMPOSER_ACCEPTANCE_MODE" = heldout ]; then
      python /suite/tests/test_engine_heldout.py assemble "$TMPDIR/discovery.log"
    else
      python /suite/tests/test_engine_assembly.py "$TMPDIR/discovery.log" /usr/local/bin/composer-assemble-discovery composer-engine:acceptance
    fi
  '
echo "PASS engine-owned assembly coordination via restricted worker launcher (no host Docker socket)"
