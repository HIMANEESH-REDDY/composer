# Discovery trace qualification

Base 320cf15049f0977a6a27849d6912e0ccedb2c833.
Opt-in COMPOSER_DISCOVERY_TRACE=1 adds flushed start and finish
events for slot inference, provider search and bounded metadata
commands; filtered candidate identity checkpoints are explicitly
partial, non-authorizing and not valid preparation reports.
Existing COMPOSER_STAGE_TIMING completed-span format is unchanged.
No credentials, command arguments or raw responses are recorded.

Initial test compilation failed on an ambiguous test vector type;
the explicit serde_json::Value annotation corrected it.
Windows locked offline qualification:
- construction_timing::tests: 2 passed, 0 failed.
- discovered_polyglot_graph::tests: 18 passed, 0 failed, 13 opt-in ignored.
- external_discovery::tests: 13 passed, 0 failed.
- standalone composer-discovered-graph build passed (66 seconds).
- combined corrected command exit 0, 170.90 seconds.
- executable SHA256 df36d2bf821707d6a1305128e33b5935696a6046e3682e1708a0c5b3c624c74b.

Live diagnostic only: same two previously explored requirements
as timeout baseline, no supplied repository names or approvals.
Qwen2.5:3b-instruct, exact cached model digest in receipt. Both
trace flags enabled. External timeout 60 seconds, measured elapsed
67.157 seconds including process timeout cleanup. Exit 124, no
final stdout report. Retained 161 trace events and five checkpoints.
Last completed checkpoint: nine candidate files across three
repositories, all for Python slot zero. Includes the previously
identified CodeCrafter HTML module, autonomously retrieved this run;
candidate relevance and behavior not verified. JavaScript slot not
reached. Last unmatched start: second PyPI metadata call inside
Python query six. This is not proof that that particular call hung.

Completed inclusive timings: model query inference 12038 ms (1);
GitHub Python search 34704 ms (5); GitHub metadata 40653 ms (55,
all successful); PyPI search 5597 ms (5); PyPI metadata 6077 ms
(11, all unsuccessful). Nested durations overlap and must not
be summed. Unsuccessful metadata does not establish outage or
package absence; exact failure classification is not traced.
Repeated metadata fan-out is the primary measured cost. A single
slow request has not been established. Candidate retrieval rate,
latency improvement, and unfamiliar generalization are unqualified;
the diagnostic deadline differs from the 240-second baseline.

Retained executable, request, trace, stdout, receipt and temporary
Ollama log: C:/Users/himan/composer-traced-discovery-320cf15.
No source execution, no approved sources, no published application;
original target unchanged. Concurrent Cargo retry changes preserved.
Next: memoize repeat metadata within a request, classify misses,
reserve a bounded discovery budget for each slot, and qualify
coverage/latency on the same and unfamiliar requests. No dependency
pin changes, authenticated approval, public construction or deployment.
New CI not yet verified.

## Compact receipt

{
  "executable_sha256": "df36d2bf821707d6a1305128e33b5935696a6046e3682e1708a0c5b3c624c74b",
  "model": "qwen2.5:3b-instruct",
  "model_digest": "357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b",
  "request_sha256": "94c6a65bc466a12be17dd0eae16ae67ce249b6cc6d1865d48889f3ac2c8e7afc",
  "deadline_seconds": 60,
  "elapsed_seconds": 67.157,
  "exit_code": 124,
  "events": 161,
  "totals": {
    "infer_slot_queries": {
      "count": 1,
      "elapsed_ms": 12038,
      "failures": 0
    },
    "pypi_metadata": {
      "count": 11,
      "elapsed_ms": 6077,
      "failures": 11
    },
    "pypi_search": {
      "count": 5,
      "elapsed_ms": 5597,
      "failures": 0
    },
    "github_metadata": {
      "count": 55,
      "elapsed_ms": 40653,
      "failures": 0
    },
    "github_python_search": {
      "count": 5,
      "elapsed_ms": 34704,
      "failures": 0
    }
  },
  "execution_authorized": false,
  "behavior_verified": false
}
