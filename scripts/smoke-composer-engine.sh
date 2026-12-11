#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
image="${1:-composer-engine:local}"
docker info >/dev/null
docker build --file packaging/Dockerfile.engine --tag "$image" .
id="$(docker image inspect --format '{{.Id}}' "$image")"
[[ "$id" =~ ^sha256:[0-9a-f]{64}$ ]]
# No host socket, privileged mode, or network is needed for this bounded smoke.
docker run --rm --network none --cap-drop ALL --security-opt no-new-privileges \
  --entrypoint /bin/sh "$id" -ec '
    test "$(id -u)" -ne 0
    composer --help
    test -x /usr/local/bin/composer-construct-unified
    rustc --version
    cargo --version
    python --version
    node --version
    npm --version
    go version
    cc --version
    c++ --version
    pkg-config --version
    docker --version
    printf "fn main() {}\n" > /tmp/probe.rs
    rustc /tmp/probe.rs -o /tmp/rust-probe
    /tmp/rust-probe
    printf "package main\nfunc main() {}\n" > /tmp/probe.go
    GOTOOLCHAIN=local GOPROXY=off GOSUMDB=off go build -o /tmp/go-probe /tmp/probe.go
    /tmp/go-probe
    printf "int main() { return 0; }\n" > /tmp/probe.cpp
    c++ /tmp/probe.cpp -o /tmp/cpp-probe
    /tmp/cpp-probe
    python -c "assert 2 + 2 == 4"
    node -e "if (2 + 2 !== 4) process.exit(1)"
  '
printf 'PASS engine image CLI and compiler smoke: %s\n' "$id"
printf 'NOT verified: real model, independent upstream construction, Docker child workloads, deployment.\n'
