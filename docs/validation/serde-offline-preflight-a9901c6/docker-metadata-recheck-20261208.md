# Pinned Docker candidate closure recheck

Observed 2026-12-08, local Windows Docker server 29.10.1. Source evidence revision: `f7e1d55c7d9da2ba5f6fab518953015985521d75`. This is a supplemental observation, not an execution approval or a correction to the historical preflight record.

Both local `rust:1.99-slim` and the exact OCI digest reference resolved to image ID `sha256:f6c4a35d21dbb3c89d7a8d056c193e94fc09037f2b58dd858b09c39a47dd02d7`, linux/amd64. No pull, retag, daemon configuration change or image replacement was performed.

The existing candidate-registry-preflight directory was mounted read-only at `/inputs`. Its placeholder workspace and isolated Cargo home were copied to a temporary filesystem inside the exact image. Container controls: `--rm --pull=never --network none --read-only --cap-drop ALL --security-opt no-new-privileges --memory 512m --cpus 1 --tmpfs /tmp:rw,nosuid,nodev,size=256m`. The only Cargo operation was `cargo metadata --locked --offline --format-version 1` with `CARGO_NET_OFFLINE=true` and the temporary Cargo home. No compiler, build script, macro or candidate application was invoked.

## Observed results

- Docker command exit: 0; terminal session elapsed 36.22 seconds (includes setup, copy and teardown).
- Registry package count: 34; local package count: 3 (`thiserror`, `thiserror-impl`, `thiserror_no_std_test`).
- `serde`, `serde_core`, `serde_derive`: all resolved to 1.0.230.
- Container lock SHA-256 and unchanged host lock SHA-256: `66365ab892aa0fd1d7ff92053d8ab7660b7cab9d7928860a4f7b107c6dcefb87`.

## Limits

This check establishes daemon availability, cached image identity and isolated offline metadata resolution for the candidate lock. Package count is not a new per-archive checksum audit; see the preceding archive inventory. The production strict verifier, actual candidate source compilation, behavioral acceptance, independent adapter/FFI acceptance and production publication were not exercised. Approved pins were not changed. Explicit candidate-closure execution approval remains required. Concurrent source changes were not edited.
