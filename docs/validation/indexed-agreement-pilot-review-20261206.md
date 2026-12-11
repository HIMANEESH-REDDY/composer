# Indexed candidate recovery and agreement experiment (2026-12-06)

## Scope
Isolated advisory benchmark, not a production implementation. Retains the prior indexed selector and its evidence. The revision relaxes existing role constraints only when at least one grammatical role is missing, routes conflicting verbal conjunction evidence, and requests a reordered second selection before changing a non-null, non-unresolved parser field. The second response must equal the first or the correction is rejected. This is an agreement heuristic, not calibrated confidence, independent model verification, or approval for construction.

## Actual verification
A test-first regression failed against the preceding implementation (correct candidate absent). Five behavioral assertions subsequently passed, covering two missing candidate combinations, conflicting coordination routing, and rejection/preservation of the original record when injected selections disagree. These injected selections test the admission policy, not model accuracy. The retained 52 source clauses and expected records were replayed with the same pinned local Qwen3.5:0.8b model digest de63045f29755d4721c09d54c9b45c2dadb644f4fd7d604d4cac90d96049971c. The existing actual dependency graphs were reused; no reference answers were sent to the selector. Pre-inference memory was 3.57 GiB.

| Metric | Previous indexed selection | Agreement revision |
|---|---:|---:|
| Original 44 records | 38/44 | 36/44 |
| Previously fresh eight records | 4/8 | 6/8 |
| Total correct | 42/52 | 42/52 |
| Correct candidate coverage among flagged records | 16/18 | 19/19 |
| Initial selection calls | 17 | 19 |
| Additional agreement calls | 0 | 10 |
| Parser-baseline regressions | 1 | 1 |

All 19 actual proposals were admitted, including the 10 that received a second selection. No actual disagreement caused abstention on this corpus. The earlier incorrect coordination label for Engineers inspect pumps and pressure valves remained. The revised policy recovered the shipment conditional and exhibitor coordination records, but lost the previously recovered pause/resume and sort/label records. Thus the complete structural accuracy remains 80.77%; no semantic acceptance and no proof of generalization or calibrated abstention. All 52 reference records, candidate coverage calculations, admitted selections, agreement responses and 96 offered source spans were checked against the saved outputs. Model-call wall time summed to 30.485 seconds, including confirmation calls; invocation runtime 32.38 seconds. The earlier run's timing was under uncontrolled runtime conditions and cannot establish a reliable latency speedup. Benchmark exit 1. No new human-labelled reference specifications obtained.

Python compilation, five recovery/admission assertions, workspace formatting and diff checks passed. Rust workspace verification was blocked before launch by the 2 GiB free-memory guard (1.36 GiB observed). No production Rust changes. Standards and spec review performed by the implementing assistant; not independent review.

## Application gates
Existing retained evidence was inspected, not rerun:
- number-to-words-short-path-construction-20261206.json and number-to-words-native-roots-trial-02-20261206.json record two successful published trials, five graph cases each. Trial 2 records six component cases and only one successful trial on its updated binary.
- roman-parity-trial-02-success-20261206.json records one successful published trial, five graph cases and nine component contracts.
- catalog-intake-trial-03-failure-20261206.json records the final failed owner-authorized catalog construction: 18/24 native-reported component contracts, 0/6 graph cases, no publication, zero successful trials of three consumed, zero remaining authorized trials. Do not execute another construction trial under exhausted authorization. No new application constructed in this experiment. Independent release certification is absent.

## Reproduction
    python tests/run_indexed_agreement_regression.py docs/validation/indexed-structure-fresh-20261206.json
    python tests/run_indexed_agreement_pilot.py docs/validation/contextual-dependency-revision-20261206.json <new-report.json> --fresh docs/validation/indexed-structure-fresh-20261206.json

Do not integrate this failed experiment into construction. Candidate coverage improved on the exposed fixtures but the agreement heuristic did not fix semantic reliability. Prioritize the actual failed construction path and separately approved immutable inputs; independent human-adjudicated requirements and calibration data remain necessary.
