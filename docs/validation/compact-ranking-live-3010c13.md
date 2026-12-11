# Live compact-destination ranking repeat

Exact executable built from 3010c131f743059951fc0796f6968e6c6c22abf9:
Windows cargo build --offline --locked -j 1 -p composer-cli
--bin composer-discovered-graph passed, 58.39 seconds, enclosing
command 60.19 seconds. Executable hash verified and copied before
discovery. The same earlier case-conversion and byte-count request
was repeated with only target/output paths changed, same model digest
and 20-second metadata allotment per slot; external timeout 120s.
Both report hashes, request hashes and executable hashes rechecked.

Both runs returned partial reports with identical ordered repository,
commit and entrypoint identities (five total, three Python, two JS),
and identical attempted query sequences. The relevant python-casefy
snakecase callable moved from position 3 with score 0 to position 1
with score 144, with declared compatible types and no behavior
verification. This demonstrates the intended live ranking change.
The four previously reviewed mismatches remain, so static precision
is still 1/5 and relevant-slot coverage 1/2. The JavaScript slot
still retrieves bytes.js and strip-bom. Both metadata budgets expired
(20037 ms and 20034 ms in the repeat). Previous wall time 76.172s,
repeat 74.703s; one pair does not establish latency improvement.
Five cache hits, 58 misses, 50 entries stored in repeat.

The previous language-drift query and shortened count utf query
remain unchanged. The previously blocked query-generation edit was
not retried. Neither candidate retrieval nor behavior is qualified
by this ranking change. No new dependency changes, third-party
execution, production deployment, or approval. Target unchanged and
publication absent. CI skipped for evidence-only commit to avoid
unapproved upstream trials. Retained Windows directory:
C:/Users/himan/composer-reranked-discovery-3010c13.

## Repeat receipt

{
  "executable_sha256": "aba09ffff5a3e3f63e59702e2cf3a466dfc8459e30c7b73a5416d67f8f848ce2",
  "model": "qwen2.5:3b-instruct",
  "model_digest": "357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b",
  "request_sha256": "aa130caa885dd6f9d15fbb0b01100a95932cca900373ef617ca62e503828b830",
  "deadline_seconds": 120,
  "metadata_budget_ms": 20000,
  "elapsed_seconds": 74.703,
  "exit_code": 0,
  "execution_authorized": false,
  "behavior_verified": false,
  "partial": true,
  "metadata_cache": {
    "bytes": 133760,
    "hits": 5,
    "misses": 58,
    "not_found_hits": 0,
    "stored": 50
  },
  "slots": [
    {
      "slot": 0,
      "candidates": [
        {
          "repository": "https://github.com/dmlls/python-casefy.git",
          "commit": "7498ff5c98c0eaa68fbd5b0c7796c84fc2071b30",
          "entrypoint": "casefy/casefy.py"
        },
        {
          "repository": "https://github.com/Cphayim/camel-and-snake.git",
          "commit": "d688bf280f9c4b206d6036ba9b1174462167fba8",
          "entrypoint": "camel_and_snake/converter.py"
        },
        {
          "repository": "https://github.com/makukha/caseutil.git",
          "commit": "79b91361862dc1af6a9bb6643dcb4b07fce9684f",
          "entrypoint": "docsubfile.py"
        }
      ]
    },
    {
      "slot": 1,
      "candidates": [
        {
          "repository": "https://github.com/visionmedia/bytes.js.git",
          "commit": "9ddc13b6c66e0cb293616fba246e05db4b6cef4d",
          "entrypoint": "index.js"
        },
        {
          "repository": "https://github.com/sindresorhus/strip-bom.git",
          "commit": "b80d7bc94e79b4744d92a2dc6328c91d9afe9775",
          "entrypoint": "index.js"
        }
      ]
    }
  ],
  "report_sha256": "cbe5ffc312f947d3b1e669fecef2f02252ad2cf3319af354b254fdf4a84d39db"
}
