# Combined archive-audit application acceptance — 2026-11-30

Command: python -u tests/test_live_combined_archive_application.py target/debug/composer-inferred-batch.exe target/debug/composer-infer-fields.exe target/debug/composer.exe qwen3.5:0.8b qwen2.5:3b-instruct

The successful run used isolated copies of the three corrected binaries. Exit 0; elapsed 103.50 seconds.

- Inferred upstream batch selected strsim and adler2 from a reviewed inventory; two independent contracts passed, with strict reviewed archive closure evidence.
- Trusted transport bridge attached after both exports were integrated; all Rust targets retested in offline restricted Docker using vendor files extracted from checksum-pinned archives.
- Three real upstream runtime records matched independent Jaro similarity and Python zlib Adler-32 expectations.
- Local model inferred the scalar JSON field mapping; deterministic adapter generation, three adapter records independently checked.
- Generated scalar business operations ran over HTTP with SQLite persistence; six mutation checks and two read checks after restart passed. Independent database row matched expected totals.
- Atomic source-bundle publication in a disposable directory succeeded. Original target snapshot preserved. No changed test oracle.

Prior attempts: first failed because the transport referenced a capability before integration; moved transport attachment after batch completion and retested all targets. Second passed upstream runtime and adapter but stale composer.exe lacked draft-inferred-fullstack. Fresh CLI build and command preflight succeeded before the final run.

Scope: bounded fixture with caller-reviewed inventory, explicit typed capability contracts, trusted transport and supplied initial state, local model-generated scalar operations and independently authored expectations. This is not arbitrary end-to-end architecture inference, unrestricted upstream selection, general ABI discovery, production deployment or repeatability evidence beyond one complete pass. Test output was disposable; no permanent application deployment. Concurrent repository work preserved.
