# Inferred batch acceptance — 2026-11-30

Windows development machine, local Ollama qwen3.5:0.8b.

Commands:
    cargo test -p composer-orchestration --lib inferred_batch::tests --locked --offline --jobs 1
    cargo build -p composer-cli --bin composer-inferred-batch --locked --offline --jobs 1
    python -u tests/test_live_document_integrity_application.py target/debug/composer-inferred-batch.exe qwen3.5:0.8b

Results:
- Identifier preservation regression: 1 passed, 0 failed.
- CLI build: exit 0.
- Title similarity: model query jaro_similarity, unchanged by guard;
  five discovery candidates; strsim / jaro selected.
- Checksum: model query Rust Adler 32 algorithm implementation;
  guard preserved the explicitly requested Adler-32 identifier as adler32;
  four discovery candidates; adler2 / adler32_slice selected.
- Both independent contracts passed, strict closure proof present for
  each stage, reviewed archives verified, atomic publication completed.
- Original target and independent contract bytes preserved.
- Combined queued build and acceptance: 117.90 seconds, exit 0.
- Free physical memory before run: 2820540 KiB.

Earlier inferred run failed at stage two when incompatible text-similarity
APIs were proposed for checksum; compiler rejected them and nothing was
published. The corrected run reused the same independent behavior oracles.

Limitations: the model produced an incorrect prose description of the
Adler-32 algorithm and return type. That description was not executable;
the reviewed signature, corrected query and independent contracts governed
integration. The successful run uses two supplied capability slots,
explicit typed signatures and a reviewed inventory. This is not evidence
of unrestricted autonomous application construction or accurate model
generated business logic. Full workspace regression not established.
