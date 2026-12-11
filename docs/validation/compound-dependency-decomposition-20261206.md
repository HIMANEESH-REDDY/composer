# Compound dependency decomposition — 2026-12-06

Scope: bounded deterministic expansion of explicit affirmative named dependency conjunctions in the existing assisted inference path. This does not establish universal natural-language decomposition or application construction acceptance.

Baseline: ca7f0bb; concurrent unrelated CommonJS fix 8b30427 was present for the final workspace run. No unrelated edits were staged.

## Reproduction and verification

- Red: cargo test -p composer-orchestration --lib compound_explicit_dependencies_preserve_each_required_edge --locked --offline. The original implementation returned zero edges instead of the four required edges for a laboratory application.
- Green: the same regression passed with explicit conjunction expansion. Both left and right endpoints are independently resolved against named capabilities. Missing, ambiguous, and self-referential endpoints fail closed. A conjunction is bounded to at most 16 endpoints per side.
- Cold-chain specification: eight named capabilities, twelve independently specified direct edges, five execution waves. All exact edges and the architecture plan validated; adding a cycle was rejected.
- Negative cases: disjunction, negation, optional and conditional language were not promoted to hard deterministic dependencies; missing, ambiguous, and self-referential endpoints were refused.
- cargo test -p composer-orchestration --lib assisted::tests --locked --offline: 35 passed, 0 failed.
- cargo test --workspace --locked --offline: 476 passed, 0 failed, 99 ignored; exit 0.
- cargo fmt --all -- --check: exit 0.
- git diff --check: exit 0.

Tests exercise the production inference and graph-validation path with controlled model responses. They are not live LLM semantic benchmarks, actual constructed applications, or independent human certification. Comma-separated and unrestricted natural-language clauses, conditional constraints and exclusions, evidence-linked atomic responsibilities, and the unfamiliar application acceptance gates remain open. No model-generated claims of verification or execution authority are accepted.
