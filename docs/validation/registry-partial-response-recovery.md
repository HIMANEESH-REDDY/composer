# Registry recovery partial-response resilience

Base: 16bc4d84289a28a47264a6d85166498afede97d9.

The five-family registry bridge workflow (run 47961990145) failed at public discovery stage s3. The log does not identify the underlying transport status. Inspection identified a reproducible defect: any individual public lookup/search error discarded all previously accumulated candidates. The correction preserves only valid candidates from successful probes, keeps existing bounds, and reports incomplete discovery when all useful probes fail. Registry metadata remains advisory; review, pinned identity, closure, and behavioral admission gates are unchanged.

Observed Windows validation:
- cargo test -p composer-orchestration --lib registry_polyglot::recovery::tests --locked --offline -j 2: 19 passed, 0 failed, 3 ignored.
- Same compiled orchestration test executable, --test-threads=2: 238 passed, 0 failed, 73 ignored.
- cargo clippy -p composer-orchestration --all-targets --locked --offline -j 2 -- -D warnings: exit 0.
- cargo fmt --all -- --check and git diff --check: exit 0.
- Separate direct GitHub public metadata request for Go UUID repositories: HTTP 200, four repositories including google/uuid. This is a connectivity check, not a live engine ranking test.

The two new regression tests inject partial failures (including malformed responses) and confirm candidate preservation and fail-closed empty results. No unfamiliar application, five-language replay, or production release was verified here. Exact original CI failure cause remains unknown. Full workspace tests and independent CI for the new commit remain unverified at this point.
