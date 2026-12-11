# Retained public candidate recovery ? 2026-12-05

Baseline: b087fd68e513ef132beee5723e8988c84f760499.
The initial public Cargo search for Levenshtein distance returned strsim,
but the model shortlisted levenshtein, fuzzy-score and fuzzt instead.
The initial shortlist diagnostic failed (exit 101). These are public
candidates, not necessarily technically unsuitable libraries; only exact
reviewed releases are eligible for the existing admission gate.

The new regression admission_reconsiders_retained_public_candidates_before_new_search
failed before implementation with "unexpected new search before retained
candidates". After implementation the focused registry suite passed 22
tests, failed 0 and ignored 6 opt-in live tests.

Recovery now retains the bounded public pool per validated stage and
re-ranks unattempted members before fresh search. The model sees public
metadata and previously attempted names, never the review inventory or
independent execution cases. Existing pinning, batch limits, runtime
verification and publication remain unchanged.

## Local live evidence

Pinned qwen2.5:3b-instruct manifest
357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b.

    cargo test --locked --offline -p composer-orchestration --lib live_edit_distance_public_discovery_and_retained_recovery -j 2 -- --ignored --nocapture

Three consecutive runs passed, respectively 14.54s, 6.75s and 5.64s.
All initially selected the same three names above; all recovered
levenshtein-diff and strsim from the original pool on the next batch.
The test refused any fresh registry search during recovery. The expected
crate was checked outside the model. This is a repeated known-stage
diagnostic, not independent unfamiliar-app evidence or five-language
application verification.

## Remaining release gates

On the baseline CI run 47528307693, the two-stage application passed 3/3,
but the five-language application failed in JavaScript stage selection.
Requirement grounding and five-language execution still require fresh
verification. No independent reviewer was available for this change.
