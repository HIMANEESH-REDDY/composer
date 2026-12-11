# Transaction-scoped protocol inspection cache ? 2026-12-05

The instrumented, pre-cache HTML trial H7 was launched with rebuilt CLI SHA-256
`E20F4D2917AEA34E2131B3BC68EE1274320C3605D97AB14B8E32A6C8798595DA`,
the original owner-authorized review packet, pinned runtime images and unchanged
component/graph fixtures. Local trial directory: h7-3224ce (under the user's
home directory). The runner saves completed stage spans when the child process
returns. Do not interpret a started process as construction acceptance.

During H7, implement the bounded successful-inspection cache in
`inspection_cache.rs` and use it at all discovered-graph orchestration protocol
inspection call sites. Exact repository spelling, commit, language and entrypoint
form the key; no aliasing or error caching. The 1024-entry limit falls back to
the ordinary inspection path. New transactions start empty. Cache hits are
recorded in per-slot discovery diagnostics and, on success, graph discovery
evidence. Actual network inspection timing spans are emitted on misses.
The lower-level registry discovery APIs still perform their own protocol
inspections; eliminating those duplicates is a separate measured change.
Static protocol observations are advisory only. Exact source approval,
checkout/capsule validation, dependency provisioning, component preflight,
graph verification and atomic publication are unchanged.

Standalone Rust cache tests: 2 passed, 0 failed, exit 0. The initial
test-only source failed to compile because the cache type was absent; the
implemented type compiled and its assertions passed. These tests establish
reuse, identity separation, new-transaction isolation and failure retry,
not full native graph integration. Formatting passed; Python scorer/timing
regressions 5/5 passed. The optimized native build and full workspace
verification were not started while the original live trial was active.
H7 encountered concurrent local inference and free RAM below 1 GiB;
no unrelated process was terminated. Do not compare H7 timings as a
controlled performance result without accounting for contention.

Three consecutive complete successful applications remain a separate gate.
Do not claim a live speedup or production certification from isolated cache
tests. Preserve the previous recovery worktree changes.
