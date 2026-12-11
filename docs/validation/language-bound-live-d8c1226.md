# Independent live language-bound query qualification

Built exact commit d8c1226afe6c77abfc50862c0956acacc0458391 in
a separate Windows worktree using cargo build --offline --locked
-j 1 -p composer-cli --bin composer-discovered-graph. Build
passed in 72 seconds (enclosing command 76.16s); SHA256 in receipt.
The existing concurrent query patch records 14 passing distinct
local tests. No new source edit or repeat of previously blocked edit.

Repeat of the earlier case-conversion and UTF-8 byte-count workload,
same model digest, 20s per-slot metadata budget, 120s outer timeout,
only output and target paths changed. CLI exit 0 in 66.954 seconds,
partial report; both budgets exhausted (20069ms and 20058ms).
The Python Rust-language hint is absent; attempted queries were
convert camelcase and snake case. JavaScript first and only query
was count utf 8 bytes (the final query dispatch still replaces the
hyphen with a space). Earlier truncated count utf was not attempted.
Wrapper printing failed after receipt creation because Windows
cp1252 could not encode an emoji in a package description. The
CLI's recorded exit code, exact receipt/report hashes and complete
candidate inventory were independently rechecked; wrapper exit 1
is not a CLI failure. No additional run was needed.

Read-only static relevance review at exact retrieved revisions:
Python:
- python-casefy casefy/casefy.py: plausible snakecase callable;
  retains score 144 and first callable position.
- caseutil src/caseutil/cases.py, revision
  79b91361862dc1af6a9bb6643dcb4b07fce9684f, Git blob
  47f44a31c1aef8e30fb2b48d7ab02b0310979cff:
  to_snake tokenizes, lowercases and joins with underscores;
  plausible relevant scalar conversion, not contract qualified.
- camel-and-snake converter.py: wrong scalar behavior.
- caseutil docsubfile.py: wrong entrypoint.
JavaScript:
- strip-bom index.js: wrong operation, still ranks first.
- miktam/sizeof index.js, revision
  eea97ce853db3820e55eb219d41510698b72fca3, Git blob
  d830ee589cfbe9751ecf6227165cdd897493491b:
  module exports sizeof; primitive string branch delegates to
  utf8ByteLength, with explicit UTF-8 counting and native Buffer
  path. Plausibly relevant for strings on static inspection;
  dependency closure, provenance, complete semantics and behavior
  not qualified. Static unary inspector reports no callable evidence
  for this entrypoint, leaving it second behind the mismatched BOM
  module. Investigate this independently as the next ranking defect.

By this bounded static review, plausible relevant entries 3/6 (50%)
versus 1/5 (20%) in prior repeat, slot coverage 2/2 versus 1/2.
These are static relevance judgments, not behavioral acceptance,
recall or generalization. One paired comparison cannot establish
repeatability or speedup (74.703s versus 66.954s). Both reports
remain partial and cannot authorize preparation or dispatch.

Retained directory C:/Users/himan/composer-query-repeat-d8c1226.
Target unchanged, output absent. No third-party execution,
dependency changes, deployment or source approval. Evidence-only
commit, CI skipped to avoid unapproved additional trials.

## Compact receipt

{
  "executable_sha256": "93e4f047ee83e043a43236c3b3ec5c2d759269714cb4139b54432f40eaf1f7b2",
  "model": "qwen2.5:3b-instruct",
  "model_digest": "357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b",
  "request_sha256": "b7e72bf53627ff5f073241143d0bc176797fee73928304f9c807056dc250a3e5",
  "deadline_seconds": 120,
  "metadata_budget_ms": 20000,
  "elapsed_seconds": 66.954,
  "exit_code": 0,
  "execution_authorized": false,
  "behavior_verified": false,
  "partial": true,
  "metadata_cache": {
    "bytes": 119030,
    "hits": 15,
    "misses": 60,
    "not_found_hits": 0,
    "stored": 49
  },
  "report_sha256": "56e0611459ba4f3317d23adbd8a85e9534edb94bfdd7ae3e36d47536a58e17ed"
}
