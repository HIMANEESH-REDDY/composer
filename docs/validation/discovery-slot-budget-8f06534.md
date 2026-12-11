# Independent advisory discovery metadata budgets

Base 8f06534eea4760d5fc0086e681265fff4b650559.
Advisory discovery grants each slot its own metadata deadline after
model inference, default 20 seconds; configurable 1..120000 ms
with COMPOSER_DISCOVERY_SLOT_METADATA_MS. Nested metadata deadlines
cannot extend an outer deadline. Bounded subprocess timeout is capped
by remaining time; expired budgets reject new metadata commands.
Subprocess cleanup and model inference are outside the hard guarantee.
Incomplete/empty slots do not stop later advisory slots. Existing
construction mode retains its prior error behavior and timing.
Partial reports explicitly reject preparation and dispatch; legacy
reports without a partial field remain compatible.

Actual Windows locked offline tests:
- external_discovery::tests: 16 passed, 0 failed.
- discovered_polyglot_graph::tests: 19 passed, 0 failed, 13 ignored.
- adapter_dispatch::tests: 2 passed, 0 failed, 1 ignored.
- Standalone composer-discovered-graph build: passed, 52.78 seconds.
- Combined command exit zero, 239.28 seconds.
- SHA256 9ed7e686d35da4d5d4281cbe09e1341c7bb6d54d53ab0fd3edcbe8b0227dbfb3.

Live read-only diagnostic: exact cached Qwen2.5:3b-instruct, same
previously explored HTML decoding and BOM-removal interfaces, no
repository names or approvals supplied. Configured 12000 ms per slot,
90-second external timeout. Returned exit zero, 57.828 seconds,
both slots reached, five candidate files (Python 3, JS 2).
The report is partial=true, execution_authorized=false and
behavior_verified=false. Both metadata deadlines exhausted:
12024 and 12035 ms. Cache stats: 5 hits, 37 misses, 28 stored,
61338 payload bytes. No output application, original target unchanged.
The reduced Python inventory is a coverage tradeoff, not a claim
of preserved recall. Prior external timeout was 60 seconds; the
new test is not a controlled same-budget latency comparison.
No candidate relevance or unfamiliar capability generalization
established. No upstream source executed or approved.

Retained bundle: C:/Users/himan/composer-budget-discovery-8f06534.
The executable and request hashes were reverified; report retained.
Next: bound inference as well, eliminate expired inner-loop
iterations, tune allocation for useful candidate recall, and
qualify unfamiliar requirements.

## Compact receipt

{
  "executable_sha256": "9ed7e686d35da4d5d4281cbe09e1341c7bb6d54d53ab0fd3edcbe8b0227dbfb3",
  "model": "qwen2.5:3b-instruct",
  "model_digest": "357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b",
  "request_sha256": "f06c43d49a5f799cb8a3dad7b8ef9b2d0acdea76b6c9bc396adad4de905a5c1f",
  "deadline_seconds": 90,
  "metadata_budget_ms": 12000,
  "elapsed_seconds": 57.828,
  "exit_code": 0,
  "events": 95,
  "slots_started": [
    0,
    1
  ],
  "execution_authorized": false,
  "behavior_verified": false,
  "partial": true,
  "final_slot_counts": [
    3,
    2
  ],
  "metadata_cache": {
    "bytes": 61338,
    "hits": 5,
    "misses": 37,
    "not_found_hits": 0,
    "stored": 28
  },
  "slot_budgets": [
    {
      "slot": 0,
      "metadata_budget_ms": 12000,
      "metadata_elapsed_ms": 12024,
      "metadata_budget_exhausted": true,
      "query_inference_failed": null,
      "queries_attempted": 2,
      "eligible_candidates": 3
    },
    {
      "slot": 1,
      "metadata_budget_ms": 12000,
      "metadata_elapsed_ms": 12035,
      "metadata_budget_exhausted": true,
      "query_inference_failed": null,
      "queries_attempted": 1,
      "eligible_candidates": 2
    }
  ]
}

## Integrated qualification

Rebased on ecd9f3f34109e756e37573709e79d945011d93c1, preserving
concurrent verifier changes and validation receipts. All four modified
source files remain byte-identical to the original tested patch.
Reran the three focused suites on the combined tree: 16 + 19 + 2
passed, zero failed, 14 opt-in ignored. Rebuilt the standalone
executable successfully (47.09 seconds). Combined command exited
zero in 139.64 seconds. New executable SHA256:
2525fa544a005e445c95dd72e103f266881dc984afe301b88fc1e8f8c0084c4f.
The earlier live diagnostic was executed with the pre-rebase executable,
not this integrated binary. CI skipped to avoid initiating upstream
trials. No additional construction, pin change or deployment.
