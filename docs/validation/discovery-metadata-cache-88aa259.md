# Request-scoped public discovery metadata cache

Base 88aa259bcfe2b8c3fc8e779b6ec4aed6095d913b.
Only the read-only discovery entry opens a thread-local, request-scoped
cache. Exact GitHub repository GET response keys include the full
argument vector; search pages are not cached. Successful npm JSON
and valid PyPI responses, including explicit HTTP 404, may be reused.
Transport errors, other HTTP errors and invalid PyPI/npm JSON are not
cached. GitHub successful raw responses are revalidated by callers.
Mutable repository metadata is a snapshot within one request only.
The cache has 256 entries and an 8 MiB key/response payload budget
(not total allocator memory). No persistent storage, approval, or
construction-path cache scope. Existing metadata validation still runs.
Completed discovery reports expose cache statistics; the interrupted
report does not provide those final statistics.

Actual Windows offline locked tests:
- git_discovery::tests: 7 passed, zero failed.
- discovered_polyglot_graph::tests: 18 passed, zero failed, 13 ignored.
- standalone composer-discovered-graph build passed (60 seconds).
- combined command exit zero, 175.47 seconds.
- executable SHA256 beb5689feaecb08ec68126c6dee3515200dc10979a597815d0cfa2bbb19464fb.
The unit tests cover request/nested-scope isolation, repeated
successful and missing results, no transient-failure caching, byte
and entry limits, HTTP classification, and repository GET eligibility.

Repeat diagnostic: same request apart from target/output paths,
same exact cached Qwen2.5:3b-instruct digest, same external 60-second
deadline, both trace flags enabled. Both discovery attempts timed
out and reached five Python checkpoints; neither reached JavaScript.
Previous versus cached:
- completed GitHub metadata calls: 55 -> 47.
- cumulative GitHub metadata time: 40.653 -> 37.197 seconds.
- completed GitHub Python search spans: 5 -> 5.
- cumulative GitHub Python search time: 34.704 -> 31.660 seconds.
- elapsed including timeout cleanup: 67.157 -> 64.500 seconds.
- last checkpoint: 9 files from 3 repositories in both.
- exact identities at all five checkpoints match: True.
- 161 -> 149 trace events.
- completed PyPI command calls: 11 -> 12. Old curl --fail marked
  HTTP errors as subprocess failures; new explicit HTTP status
  handling does not. Zero subprocess failures does not mean
  twelve packages were found.

This is one paired observational comparison, not proof of a
repeatable speedup or retrieval accuracy. Model queries are not
logged, so identical query generation is not established. The
sixth query was incomplete at both deadlines, and per-request
cache hit counts were not returned. No final report, behavioral
acceptance or unfamiliar-capability evidence. The independent
component budgets remain unimplemented.

Retained diagnostic: C:/Users/himan/composer-cached-discovery-88aa259.
Target unchanged; no application published. No third-party source
executed, no new construction trial, dependency pin change or
deployment. Concurrent trial 06 result receipt preserved.
CI intentionally skipped to avoid additional upstream trials.

## Compact receipt

{
  "executable_sha256": "beb5689feaecb08ec68126c6dee3515200dc10979a597815d0cfa2bbb19464fb",
  "model": "qwen2.5:3b-instruct",
  "model_digest": "357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b",
  "request_sha256": "582b33b4acd61d8559ded17e4c4baecf9c668f4750bc61d1136067eea9c7d02e",
  "deadline_seconds": 60,
  "elapsed_seconds": 64.5,
  "exit_code": 124,
  "events": 149,
  "totals": {
    "infer_slot_queries": {
      "count": 1,
      "elapsed_ms": 14123,
      "failures": 0
    },
    "pypi_metadata": {
      "count": 12,
      "elapsed_ms": 7138,
      "failures": 0
    },
    "pypi_search": {
      "count": 6,
      "elapsed_ms": 7166,
      "failures": 0
    },
    "github_metadata": {
      "count": 47,
      "elapsed_ms": 37197,
      "failures": 0
    },
    "github_python_search": {
      "count": 5,
      "elapsed_ms": 31660,
      "failures": 0
    }
  },
  "execution_authorized": false,
  "behavior_verified": false
}
