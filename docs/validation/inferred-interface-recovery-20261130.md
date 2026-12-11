# Strict inferred interface batch recovery — 2026-11-30

Windows development machine, local Ollama qwen3.5:0.8b.
Commands: cargo test -p composer-orchestration --lib inferred_batch::tests --locked --offline --jobs 1; cargo build -p composer-cli --bin composer-interface-batch --locked --offline --jobs 1; python -u tests/test_live_document_integrity_application.py target/debug/composer-interface-batch.exe qwen3.5:0.8b --infer-interfaces.

Results: 3 recovery regressions passed, CLI build succeeded (one unused discovery_queries warning). Available physical memory before live run: 3204112 KiB. Process exit 0, total 236.36 seconds including build. Previously two interface regression tests and two live interface cases passed.

One application requirement, independent contracts, reviewed inventory. Model inferred title_similarity(&str,&str)->f64 and document_checksum(&[u8])->u32. Title search jaro_similarity returned five live candidates including strsim 0.11.1. Initial checksum search adler32 returned four candidates, none from the reviewed package. Linked batch exhausted at step two without publication. Automatic alternative query adler32 checksum returned five candidates including adler2 2.0.1 / adler32_slice. One batch retry succeeded, both selected package versions were present in current-run discovery, both independent contracts passed, reviewed archives and strict registry closure verified, single atomic final publication, original target unchanged.

Scope: bounded stateless Rust scalar functions, reviewed package inventory and independent caller-owned contracts required. No unrestricted construction, general dependency resolution, or publisher-authenticated registry-to-Git equivalence claimed. No evidence that typed exact-package hints were needed in this run. Latest changes local.
