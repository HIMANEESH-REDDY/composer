# Fresh two-capability advisory discovery benchmark

Executable built from 07e4ddd161d25e549ba87f036649d55bced8b11f.
Windows cargo build --offline --locked -j 1 -p composer-cli
--bin composer-discovered-graph passed (59.40 seconds, enclosing
command 61.22 seconds). Pinned executable SHA256 in receipt.

New request compared with the previous HTML/BOM benchmark:
Python camelCase identifier to snake_case, followed by JavaScript
UTF-8 byte counting. Three proposed Python and four JavaScript
contracts; three graph cases. No candidate repositories supplied.
No claim that these operations are absent from all historical work.
Cached Qwen2.5 3B Instruct, 20-second metadata budget per slot,
120-second external timeout. Discovery returned exit 0 in 76.172
seconds, explicitly partial. Both metadata budgets exhausted
(20032 ms and 20040 ms). Three Python queries, two JavaScript
queries, five distinct candidate repositories in total. Five metadata
cache hits, 57 misses, 48 stored. No execution authority.

Separate static source review of three exact retrieved pins:
- dmlls/python-casefy, 7498ff5c98c0eaa68fbd5b0c7796c84fc2071b30,
  casefy/casefy.py, Git blob 4f1d1eb69ce884a5ef28ceaf88b8029b57c78c26:
  typed snakecase function and documented intended output; plausible
  candidate, not contract or dependency qualification.
- visionmedia/bytes.js, 9ddc13b6c66e0cb293616fba246e05db4b6cef4d,
  index.js, Git blob 6f2d0f89e1258564bad95175159e1d8a6abd9ddf:
  parses textual byte quantities, not UTF-8 length.
- sindresorhus/strip-bom, b80d7bc94e79b4744d92a2dc6328c91d9afe9775,
  index.js, Git blob 5ef6812a9d528c6cdb80df811761c874f8144e1c:
  removes leading BOM, not UTF-8 length.

Python top candidate plausibly relevant on static inspection;
other two Python entries not independently reviewed. Both JS
candidates are mismatches. Thus 1/2 slots contain a statically
supported relevant candidate; 0/2 behaviorally verified. Do not
calculate precision over all five files with two unreviewed. No
unfamiliar construction or general ranking success claimed.

New reproducible observations for the next engineering iteration:
- Python first query "rust string conversion camel case to snake case":
  language drift in model hints despite an explicit Python slot.
- snakecase callable receives zero name-match score against
  snake_case requirement (as do the other compact case names).
  Need bounded identifier normalization without mistaking the
  source case for the requested destination.
- JavaScript query "count utf" drops discriminating byte-length
  vocabulary; two returned candidates solve other operations.
  Preserve operation and subject in recovery queries and assess
  static API semantics before prioritizing candidates.
- Both slots ran, but discovery completeness remains unresolved.

Retained Windows bundle C:/Users/himan/composer-fresh-discovery-07e4ddd.
Original target unchanged; output absent; previous public review
packet unchanged. No upstream execution, dependency modification,
production deployment, or authenticated approval. No production
source changes in this evidence commit. Concurrent work preserved.
CI skipped to avoid launching unapproved upstream trials.

## Compact receipt

{
  "executable_sha256": "5fb60035b0fcd87be18d8808803af6db8ae1d858dd1adb69f9b9b2f8612b8d36",
  "model": "qwen2.5:3b-instruct",
  "model_digest": "357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b",
  "request_sha256": "476837d1348d43c95e9ed9bf21e1b9154ec799be0dcb3e0238b68ccc997bd226",
  "deadline_seconds": 120,
  "metadata_budget_ms": 20000,
  "elapsed_seconds": 76.172,
  "exit_code": 0,
  "execution_authorized": false,
  "behavior_verified": false,
  "partial": true,
  "metadata_cache": {
    "bytes": 128335,
    "hits": 5,
    "misses": 57,
    "not_found_hits": 0,
    "stored": 48
  },
  "slots": [
    {
      "slot": 0,
      "candidates": [
        {
          "repository": "https://github.com/dmlls/python-casefy.git",
          "commit": "7498ff5c98c0eaa68fbd5b0c7796c84fc2071b30",
          "entrypoint": "casefy/casefy.py",
          "description": "Easily convert between string cases."
        },
        {
          "repository": "https://github.com/Cphayim/camel-and-snake.git",
          "commit": "d688bf280f9c4b206d6036ba9b1174462167fba8",
          "entrypoint": "camel_and_snake/converter.py",
          "description": "Convertor for \ud83d\udc2b camelCase <=> snake_case \ud83d\udc0d"
        },
        {
          "repository": "https://github.com/makukha/caseutil.git",
          "commit": "79b91361862dc1af6a9bb6643dcb4b07fce9684f",
          "entrypoint": "docsubfile.py",
          "description": "Case convert and verify for Python: snake_case, camelCase, kebab-case, and more."
        }
      ]
    },
    {
      "slot": 1,
      "candidates": [
        {
          "repository": "https://github.com/visionmedia/bytes.js.git",
          "commit": "9ddc13b6c66e0cb293616fba246e05db4b6cef4d",
          "entrypoint": "index.js",
          "description": "npm bytes@3.1.2: Utility to parse a string bytes to bytes and vice-versa"
        },
        {
          "repository": "https://github.com/sindresorhus/strip-bom.git",
          "commit": "b80d7bc94e79b4744d92a2dc6328c91d9afe9775",
          "entrypoint": "index.js",
          "description": "npm strip-bom@5.0.0: Strip UTF-8 byte order mark (BOM) from a string"
        }
      ]
    }
  ],
  "report_sha256": "a00b1685f89767242a930165c24dbca650bc10cfdc3c3de5399f1ce80af7e325"
}
