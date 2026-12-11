# Live LLM construction acceptance — 2026-11-30

Model: local Ollama qwen2.5:3b-instruct. Windows executable built from the original Composer working tree; temporary executable copies avoided Windows build-file locking. No independent runtime values were supplied to the model.

- Targeted assisted-composition regression suite: 22 passed, 0 failed.
- CLI build: exit 0 after refreshing stale composer-core source timestamps.
- Architecture: library reservation passed three consecutive runs before the final business-logic-only correction; parcel, museum and water monitoring matrix passed 3/3. These plans had 134 or 144 unresolved decisions and no execution proof.
- Runtime credit-ledger benchmark: earlier attempts failed due to invalid arguments and a type-correct subtraction in place of requested addition. Added explicit argument and narrowly recognized arithmetic/read-only constraints derived from the request; compiler checks and independent runtime expectations were retained.
- After correction, all 7 HTTP, invalid-input, persistence, restart and SQLite assertions passed twice. The first run exited 1 due to an open SQLite connection during Windows cleanup. After explicitly closing the harness connection and subprocess pipes, the repeat exited 0 in 14.22 seconds.
- Commands: `python tests/test_live_architecture_matrix.py BINARY qwen2.5:3b-instruct` and `python tests/test_live_llm_construction.py BINARY qwen2.5:3b-instruct --only fullstack`.

Scope: controlled scalar-state HTTP/SQLite application, with explicit operation names and initial state supplied by the caller. The model's effects are constrained by explicitly recognized user language, not independent test results. This does not prove unrestricted application generation, automatic upstream integration, general semantic correctness or complete architecture execution. Concurrent working-tree changes remain uncommitted; no new push was made in this session.
