# Candidate selection and stage timing pilot ? 2026-12-05

## Scope

This change instruments the existing discovered Python/JavaScript graph path
and native construction transaction. It does not expand the architecture,
approve a source, replace independent contracts, or certify a release.

- `COMPOSER_STAGE_TIMING=1` enables payload-free completed spans on stderr:
  model API, architecture inference, graph binding, discovery, pinned source
  inspection, candidate selection, source acquisition/analysis, dependency
  provisioning, materialization, callable and component preflight, graph
  verification, and atomic publication. A span contains a fixed stage label,
  elapsed milliseconds and result success flag, not inputs, outputs, raw
  errors, credentials or oracle values. Spans nest and are inclusive; do not
  sum all durations. A timeout may omit the in-progress span.
- `tests/run_cross_registry_remaining.py` captures completed spans under
  `stage_timing.events` in each report, including failures and timeouts.
  The existing independently specified component/graph oracles are unchanged.
- A single remaining graph candidate is scheduled without querying the model
  or building its redundant model-choice payload. Eligibility is still
  established by exact approved source identity, unused repository and
  rejection checks. Materialization, capsule verification, pinned runtime
  and independent preflight remain mandatory. Multiple candidates retain
  the advisory model and existing bounded abstention recovery.
- The pure singleton decision is not a substitute for behavioral correctness.
  Callable-level singleton optimization is not included in this slice.

## Reproduce

Run the scorer/telemetry tests:

```powershell
python -m unittest discover -s tests -p test_candidate_selection_benchmark.py -v
```

Run on an idle inference host with sufficient available RAM:

```powershell
python tests/candidate_selection_benchmark.py --models singleton qwen2.5:3b-instruct qwen3.5:0.8b --live --output selection-pilot-new.json
```

Supply a different independently labeled inventory with `--dataset <file>`.
The labels are only used by the scorer. The bundled 12-case fixture is
authored metadata selection (not unfamiliar repository behavior, an
independently authored holdout, or 200 cases). No upstream execution or
source approvals occur in this evaluation. Each model uses the same
fixed prompt and constrained ID schema, context 4096, temperature zero,
seed 42, token bound 1024 and keep_alive=0. Each nonempty inventory incurs
one model request; the empty inventory is deterministically abstained.
Wall latency includes model load, transport and response parsing.

## Actual live pilot

See `candidate-selection-pilot-20261205.json` for the retained report,
dataset hash, exact model digests and per-case outcomes.

| Policy | Correct (including correct abstention) | Incorrect abstentions | Wrong or invalid | P50 | P95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Singleton control | 6/12 | 6 | 0 | <1 ms | <1 ms |
| Qwen2.5 3B Instruct | 10/12 | 2 | 0 | 4.469 s | 6.784 s |
| Qwen3.5 0.8B | 4/12 | 8 | 0 | 5.888 s | 6.654 s |

No model replacement is justified by this small pilot. Keep the current
3B baseline pending an independently reviewed 200-case holdout and measured
native end-to-end performance. The singleton control abstains on ambiguous
choices; the production hybrid only bypasses a model for a singleton.

## Verification scope

Fresh standalone timing and singleton helper tests passed 1/1 and 2/2.
Fresh Python selection/telemetry, owner authorization, retention,
edge-contract and static manifest tests passed 18/18. Full workspace verification completed: 458 passed, 0 failed, 83 ignored
across 46 summaries, exit 0 (162.84 s). Formatting and diff checks passed. No application acceptance or production certification
is claimed. The full native stage latency distribution and repeatability
of the unchanged HTML construction remain to be measured.
