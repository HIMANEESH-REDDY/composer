# Source-indexed grammatical role selection (2026-12-06)

## Scope and design
Isolated advisory comparison, no production Rust changes or new runtime dependencies. The prior ambiguity router is reused. For flagged clauses, enumerate source-linked contiguous subject prefixes paired with a following predicate token, preserve existing compatible role evidence, preserve initial conditional boundaries, and restrict the local model to offered role IDs and coordination choices. The response validator rejects unknown IDs and invalid coordination choices. These are candidate spans, not verified grammatical roles. Incorrect existing parser roles can exclude the right answer, and an admitted candidate can still be semantically wrong.

## Actual benchmark and regression
Initial stub failed the test-first candidate coverage assertion; all five routing and candidate admission assertions subsequently passed. The 44 retained parser records were replayed and eight additional authored clauses were parsed with the actual pinned spaCy model in the previously reviewed network-disabled non-root Docker sandbox. The fresh parser baseline was 2/8 complete. Qwen3.5:0.8b digest de63045f29755d4721c09d54c9b45c2dadb644f4fd7d604d4cac90d96049971c was used for actual local selection. Reference labels were not supplied to the selector.

| Group | Before | After | Model calls | Candidate coverage among flagged |
|---|---:|---:|---:|---:|
| Retained replay | 32/44 | 38/44 | 13 | 13/13 |
| Fresh authored cases | 2/8 | 4/8 | 4 | 3/5 |
| Total | 34/52 | 42/52 | 17 | 16/18 |

Replay recovered seven previously wrong records, but introduced one coordination regression. Fresh cases recovered two records, with four remaining failures: wrong candidate selected for depot clause; incompatible role constraints exclude the answer in shipment and coordinated-subject clauses; multi-actor exhibitor clause not routed. Candidate coverage and routing are retrospective measurements, not independent semantic certification. Across 52 clauses, 17 model calls, 17 structurally admitted selections; 72 source-linked candidate spans checked. Actual model-call wall time 184.663 seconds; combined execution including fresh parser installation and inference 222.31 seconds. Benchmark exit 1. Semantic acceptance failed.

## Engineering verification
Python compilation and repeated five-assertion regression passed. Full Rust workspace command cargo test --workspace --locked --offline -j 1 exited 0: 490 passed, 0 failed, 103 ignored. Workspace formatting and diff checks passed. Fresh parser used the previous pinned wheel closure in the existing Docker image, with network disabled and existing isolation limits. No new security clearance or license review is claimed. No runnable application constructed; no independently human-adjudicated benchmark. Standards and spec review by implementing assistant, not an independent reviewer.

## Reproduction
Run tests/run_indexed_structure_fresh.py in the same isolated parser environment described by contextual-dependency-pilot-review-20261206.md, with run_contextual_dependency_revision.py available, and output a fresh report. Then use the pinned local model:
    python tests/run_indexed_structure_regression.py docs/validation/contextual-dependency-revision-20261206.json
    python tests/run_indexed_structure_pilot.py docs/validation/contextual-dependency-revision-20261206.json <new-report.json> --fresh docs/validation/indexed-structure-fresh-20261206.json

All original reports and source references retained. Keep this experiment out of production construction. Next: candidate recall and calibrated abstention, including contradictory parser evidence and confidently wrong coordination. Prioritize the pending actual application construction gates rather than expanding the architecture.
