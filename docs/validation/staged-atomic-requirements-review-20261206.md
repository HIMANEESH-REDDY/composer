# Staged atomic requirement decomposition — failed live experiments (2026-12-06)

## Scope

Keep the original advisory one-pass API and CLI default. The staged candidate is exposed only through the separate advisory API and explicit CLI --staged flag; it is not connected to construction or admission. Segmentation proposes exact ordered fragments; Rust validates non-whitespace coverage, order, UTF-8 byte spans and word boundaries. Classification receives only the validated fragments and original specification, and returns typed labels in fragment order. Rust checks exact cardinality; Ollama's schema is also constrained to that count. Neither output authorizes execution or claims independent verification. The existing bounds, retries and provider transport are retained. The baseline and staged source checks are currently duplicated intentionally to keep the baseline implementation unchanged.

## Test-first and build evidence

- Baseline 1876af4: retained original one-pass Qwen3.5 0.8B report, 0/3 complete cases, 10/19 distinct correct atoms.
- Red: separates_boundary_proposal_from_kind_classification failed before staged implementation (no classification input fragments on the old single-step retry).
- Green: initial three atomic tests passed.
- Red: classifier_schema_requires_exactly_one_label_per_fragment observed minItems=1 instead of 3.
- Green: final five atomic tests passed, including original API preservation.
- cargo build -p composer-cli --bin composer-decompose-requirements --locked --offline: exit 0.
- Freshly built orchestration test binary: 228 passed, 0 failed, 65 ignored; exit 0.
- Scoped rustfmt, git diff --check, Python test script compilation: exit 0.
- Final cargo test --workspace --locked --offline: 485 passed, 0 failed, 99 ignored, exit 0 (full verification command including formatting took 93.24 seconds).
- cargo fmt --all -- --check: exit 0.

## Live experiments

The replay group is the exact retained 3-spec baseline; the 3 additional authored holdout specs cover museum loans, irrigation cooperative and repair workshop. Expected anchors and kinds were not sent to the model. These are authored checks, not independently human-adjudicated labels or proof of model-pretraining novelty. The scorer requires distinct correctly typed atoms for each expected anchor and exact output atom count; a valid source partition alone cannot pass.

| Configuration | Replay | Holdout | Complete cases | Runtime |
|---|---:|---:|---:|---:|
| One-pass Qwen3.5 0.8B (prior report) | 10/19 | not run | 0/3 | 57.83 s |
| Initial staged Qwen3.5 0.8B | 0/19 | 3/21 | 0/6 | 156.63 s |
| Staged exact-count schema Qwen2.5 3B Instruct | 6/19 | 6/21 | 0/6 | 90.09 s |

Both live runners exited 1. Initial staged run: 3/6 source-valid drafts; rejected two label-count mismatches and one missing source suffix. One prohibition was classified functional. Final staged 3B run: 5/6 source-valid drafts; no label-count errors, one rejected non-verbatim partition; all complete cases failed. The model often left coordinated actions merged and classified optional items as dependencies or context. Both the model and decoding schema changed, so their separate effects cannot be inferred. The first initial staged candidate did not have the final exact-count schema or opt-in CLI flag; its report records that executable's digest. Final run command:

    python tests/test_live_staged_atomic_requirements.py target/debug/composer-decompose-requirements.exe qwen2.5:3b-instruct docs/validation/staged-atomic-requirements-qwen3b-20261206.json

Raw output, per-case expected anchors, durations and executable digest are retained in the two JSON reports. No new runnable application was constructed. Neither staged model configuration is accepted, and the one-pass baseline is not promoted either.

## Review and next gate

Standards review: scoped advisory change, existing transport and security gates intact, no new dependency. Spec review: separation of stages and exact evidence/label cardinality verified, semantic decomposition and reliable constraint/exclusion preservation not verified. No independent reviewer or subagent was used. Next: deterministic source-boundary candidates, conservative handling of explicit scope and prohibition, and classification keyed to individual fragments instead of free positional label lists; evaluate those against a new separately labeled holdout. Do not expand architecture or promote any candidate based on these failures.
