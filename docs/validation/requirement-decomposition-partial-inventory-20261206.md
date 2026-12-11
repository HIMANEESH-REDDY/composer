# Requirement decomposition: partial named inventory regression (2026-12-06)

Scope: bounded fix in existing assisted inference, not universal decomposition acceptance.
Baseline: de8f486e359b2b2b35a472080714d32c92f4819b. Local checkout also contained an unrelated uncommitted ignored library diagnostic test, preserved and excluded from the commit.

- Added an independently specified equipment application requirement: catalog and checkout in the first sentence, audit export in a later sentence, and explicit audit-to-checkout dependency.
- Red: cargo test -p composer-orchestration --lib partial_named_inventory_does_not_drop_later_product_requirements --locked --offline: 0 passed, 1 failed; unmatched endpoint for audit export.
- Change: use the first-clause list as a coverage guard, not a frozen inventory for mixed prose. Preserve the named-only path for standalone lists or complete explicitly declared graphs; reject comma-containing mixed clauses as complete graph declarations.
- Green: cargo test -p composer-orchestration --lib assisted::tests --locked --offline: 32 passed, 0 failed.
- Broader: cargo test -p composer-orchestration --lib --locked --offline -- --test-threads=2: 216 passed, 0 failed, 65 ignored (including the unrelated local diagnostic test).
- rustfmt --check --edition 2024 crates/orchestration/src/assisted.rs: exit 0.

The new regression uses a controlled model response; it proves routing and graph coverage for the specified fixture, not live semantic recall. No new application publication, live LLM benchmark, independent human security certification, or 100-requirement acceptance is claimed. The existing three-application gate remains unchanged. Docker engine was restarted and responded, but local free memory was 1.34 GiB during build and 2.94 GiB after tests; no concurrent live inference was launched.
