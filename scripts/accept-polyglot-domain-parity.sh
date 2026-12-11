#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
mkdir -p "$tmp/wheels" "$tmp/npm" "$tmp/npm-project" "$tmp/home"
python3 -m venv "$tmp/venv"
export COMPOSER_NATIVE_PYTHON="$tmp/venv/bin/python"
export COMPOSER_NATIVE_CACHE_ROOT="$tmp"
export COMPOSER_IDNA_WHEELHOUSE="$tmp/wheels"
export COMPOSER_IS_ODD_NPM_CACHE="$tmp/npm"
export COMPOSER_ENGINE_IMAGE_ID="$(docker image inspect --format '{{.Id}}' composer-engine:acceptance)"
if [[ "${1:-}" == direct-go-cargo ]]; then
  COMPOSER_DIRECT_GO_CARGO_ONLY=1 bash scripts/accept-five-family.sh
  exit 0
fi
# Fetch public artifacts only, never install third-party code on the host.
"$COMPOSER_NATIVE_PYTHON" -I -m pip --isolated download --only-binary=:all: --no-deps --no-cache-dir --dest "$tmp/wheels" idna==3.11
printf '%s  %s\n' 771a87f49d9defaf64091e6e6fe9c18d4833f140bd19464795bc32d966ca37ea "$tmp/wheels/idna-3.11-py3-none-any.whl" | sha256sum -c -
printf '%s\n' '{"name":"composer-domain-probe","version":"1.0.0","private":true,"dependencies":{"is-odd":"3.0.1"}}' > "$tmp/npm-project/package.json"
(
  cd "$tmp/npm-project"
  export HOME="$tmp/home" NPM_CONFIG_USERCONFIG="$tmp/home/empty-user.npmrc" NPM_CONFIG_GLOBALCONFIG="$tmp/home/empty-global.npmrc"
  npm install --package-lock-only --ignore-scripts --no-audit --no-fund --registry=https://registry.npmjs.org/ --cache "$tmp/npm"
  node -e '
    const p=require("./package-lock.json").packages;
    const expected={"node_modules/is-odd":"sha512-CQpnWPrDwmP1+SMHXZhtLtJv90yiyVfluGsX5iNCVkrhQtU3TQHsUWPG9wkdk9Lgd5yNpAg9jQEo90CBaXgWMA==","node_modules/is-number":"sha512-Wu1VHeILBK8KAWJUAiSZQX94GmOE45Rg6/538fKwiloUu21KncEkYGPqob2oSZ5mUT73vLGrHQjKw3KMPwfDzg=="};
    if(Object.keys(p).length!==3 || Object.entries(expected).some(([name,hash])=>p[name]?.integrity!==hash)) process.exit(1);
  '
  npm cache add is-odd@3.0.1 --ignore-scripts --registry=https://registry.npmjs.org/ --cache "$tmp/npm"
  npm cache add is-number@6.0.0 --ignore-scripts --registry=https://registry.npmjs.org/ --cache "$tmp/npm"
  test ! -e node_modules
)
if [[ "${1:-}" == five-family ]]; then
  # A stale direct-only flag must not silently turn the full gate into a
  # two-component smoke test.
  env -u COMPOSER_DIRECT_GO_CARGO_ONLY bash scripts/accept-five-family.sh
elif [[ "${1:-}" == real-model ]]; then
  passed=0
  for attempt in 1 2 3; do
    echo "REAL_MODEL_TRIAL $attempt"
    if cargo test --locked -j 2 -p composer-orchestration --lib live_real_model_polyglot_discovery -- --ignored --nocapture; then
      passed=$((passed+1))
    fi
  done
  echo "REAL_MODEL_TRIAL_SUMMARY $passed/3"
  test "$passed" -eq 3
else
  cargo test --locked -j 2 -p composer-integration --lib live_domain_label_parity_pipeline -- --ignored --nocapture
fi
