#!/usr/bin/env bash
# Run against the Windows loopback Ollama server from WSL without exposing a port.
set -euo pipefail
if [ "$#" -ne 2 ]; then
    echo 'usage: bash tests/run_live_llm_pipeline_wsl.sh <linux-binary> <model>' >&2
    exit 2
fi
bridge=$(mktemp -d)
trap 'rm -f "$bridge/python" "$bridge/curl"; rmdir "$bridge"' EXIT
ln -s "$(command -v python3)" "$bridge/python"
cat > "$bridge/curl" <<'SH'
#!/bin/sh
exec /mnt/c/Windows/System32/curl.exe "$@"
SH
chmod 700 "$bridge/curl"
"$bridge/curl" --version >/dev/null
PATH="$bridge:$PATH" python3 -B "$(dirname "$0")/test_live_llm_pipeline.py" "$@"
