# Selective semantic inference pilot (2026-12-06)

## Scope
Advisory experiment over the 44 previously retained real spaCy dependency graphs, not a fresh parser run or a production integration. The existing parser, model closure, Rust runtime and construction gates are unchanged. The standard-library runner sends only source and parser output to the pinned local Qwen3.5 0.8B model via loopback; reference fields stay in the evaluator. Ambiguity reasons are missing actor/predicate, unresolved coordination, missing initial condition, or a compound noun attached to a coordinated object. One bounded inference request per flagged clause. Returned roles must be verbatim source spans; established roles are retained unless missing or an initial condition was omitted. Invalid proposals leave the parser output unchanged. This is a narrow source-evidence check, not a semantic proof; a matching span can still have the wrong grammatical role, and the routing heuristics can miss confident parser errors on new data.

## Verification
Test-first routing regression failed with the initial no-op stub (exit 1). Four routing/admission assertions then passed on the implementation and again on the retained script; the injected test responses validate routing/rejection, not live model semantics. Python syntax compilation and source diff checks passed.

Actual local model run: 4.99 GiB available RAM before execution. Model identity checked against digest de63045f29755d4721c09d54c9b45c2dadb644f4fd7d604d4cac90d96049971c. The unchanged 44 clauses produced:
- 13/44 model calls (29.5%); 31 skipped.
- All 12 previously incorrect clauses flagged, plus one previously correct clause. This is retrospective routing recall, not holdout generalization.
- 12 structurally admitted proposals, one rejected for failure to preserve initial condition.
- Complete records 32/44 before and after. No previously correct record regressed.
- Actor 39/44 unchanged; predicate improved 37/44 to 39/44; condition 43/44 unchanged; coordination 35/44 unchanged.
- Two previously incorrect predicates recovered, but both actor roles remained missing. No additional complete record recovered.
- Sum of model-call wall times 35.187 seconds, whole remote invocation 36.78 seconds. Benchmark exit 1.

The retained report was rechecked against all 44 original sources, expected values and error lists, including unchanged results after rejected/skipped requests and aggregate counts. No new reference cases or independent human adjudication were obtained. The model's structural admission rate is not a semantic acceptance rate. Do not integrate this experiment. Runtime security/approval constraints are untouched. No new constructed application and no fresh Rust workspace test; no Rust changes were made. Standards/spec review by implementing assistant only.

Reproduction using the exact retained baseline and existing pinned local model:
    python tests/run_selective_structure_regression.py docs/validation/contextual-dependency-revision-20261206.json
    python tests/run_selective_structure_pilot.py docs/validation/contextual-dependency-revision-20261206.json <new-report.json>

Next: evaluate source-indexed candidate role selections rather than unconstrained role text on independently labeled cases, with a matched all-model baseline and selective routing coverage. No production promotion without independent acceptance; prioritize the pending actual application construction gate.
