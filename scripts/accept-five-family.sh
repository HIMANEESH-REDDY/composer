#!/usr/bin/env bash
set -euo pipefail
tmp="$COMPOSER_NATIVE_CACHE_ROOT"
export COMPOSER_UUID_GO_PROXY="$tmp/go-proxy"
export COMPOSER_REVIEWED_CARGO_CACHE="$tmp/cargo-review"
export COMPOSER_ZLIB_PC_CACHE="$tmp/zlib-pc"
mkdir -p "$COMPOSER_UUID_GO_PROXY/github.com/google/uuid/@v" "$COMPOSER_REVIEWED_CARGO_CACHE/src" "$COMPOSER_ZLIB_PC_CACHE"
python3 - <<'PY'
import os, hashlib, urllib.request
from pathlib import Path
root=Path(os.environ["COMPOSER_UUID_GO_PROXY"])/"github.com/google/uuid/@v"
pins={"info":"d87bbbc4753d56dc51be553f939421d2da5cdfd3c733c888cddbafaef56d7060",
      "mod":"73da47b6338b00a082fd451aa35a3273d3adc09b8e9bba98dab01091e402af6e",
      "zip":"d0f02f377217f42702e259684e06441edbf5140dddcc34ba9bea56038b38a6ed"}
for ext,pin in pins.items():
    name="v1.6.0."+ext
    with urllib.request.urlopen("https://proxy.golang.org/github.com/google/uuid/@v/"+name,timeout=30) as r:
        data=r.read(1048576)
    assert hashlib.sha256(data).hexdigest()==pin
    (root/name).write_bytes(data)
(root/"list").write_text("v1.6.0\n")
PY
cat > "$COMPOSER_REVIEWED_CARGO_CACHE/Cargo.toml" <<'TOML'
[package]
name = "reviewed_uuid_distance"
version = "0.1.0"
edition = "2024"
[dependencies]
strsim = "=0.11.1"
TOML
printf 'fn main() {}\n' > "$COMPOSER_REVIEWED_CARGO_CACHE/src/main.rs"
CARGO_HOME="$COMPOSER_REVIEWED_CARGO_CACHE" cargo fetch --manifest-path "$COMPOSER_REVIEWED_CARGO_CACHE/Cargo.toml" --target x86_64-unknown-linux-gnu
python3 - <<'PY'
import hashlib, json, os, tomllib
from pathlib import Path
root=Path(os.environ["COMPOSER_REVIEWED_CARGO_CACHE"])
pin="7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f"
sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
rows=tomllib.loads((root/"Cargo.lock").read_text())["package"]
assert len(rows)==2
assert any(p.get("checksum")==pin and p["name"]=="strsim" and p["version"]=="0.11.1" for p in rows)
archives=list((root/"registry/cache").glob("*/strsim-0.11.1.crate"))
assert len(archives)==1 and sha(archives[0])==pin
assert len(list((root/"registry/src").glob("*/strsim-0.11.1/Cargo.toml")))==1
(root/"review.json").write_text(json.dumps({"manifest_sha256":sha(root/"Cargo.toml"),"lock_sha256":sha(root/"Cargo.lock"),"archive_sha256":{"strsim@0.11.1":pin}}))
PY
# Direct two-family acceptance needs neither a C toolchain nor Python/npm
# packages. The same reviewed Go/Cargo sources and independent outputs apply.
if [[ "${COMPOSER_DIRECT_GO_CARGO_ONLY:-}" == 1 ]]; then
  cargo test --locked -j 2 -p composer-orchestration --lib live_real_model_five_family_application -- --ignored --nocapture
  exit 0
fi
# Installed native binary identity is the exact immutable engine image;
# export its pkg-config metadata without granting host filesystem access.
docker run --rm --pull never --network none --cap-drop ALL --security-opt no-new-privileges \
  --entrypoint sh "$COMPOSER_ENGINE_IMAGE_ID" -ec 'cat "$(pkg-config --variable=pcfiledir zlib)/zlib.pc"' > "$COMPOSER_ZLIB_PC_CACHE/zlib.pc"
export COMPOSER_ZLIB_VERSION="$(PKG_CONFIG_PATH='' PKG_CONFIG_LIBDIR="$COMPOSER_ZLIB_PC_CACHE" pkg-config --modversion zlib)"
test -n "$COMPOSER_ZLIB_VERSION"
cargo test --locked -j 2 -p composer-orchestration --lib live_real_model_five_family_application -- --ignored --nocapture
