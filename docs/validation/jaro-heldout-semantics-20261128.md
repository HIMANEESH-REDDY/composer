# Jaro held-out semantic acceptance ? 28 November 2026

Local Windows run of tests/test_unseen_semantics_public.py using the existing offline Docker Cargo verifier; BENCH_EXIT=0.

## Verified

- Three independent pinned strsim-rs to trigram Jaro transfers passed contract and full-suite tests (102.11 s, 79.97 s, 82.30 s).
- Misleading-name and incompatible-signature candidate suggestions refused.
- The wrong-but-compiling candidate was rejected by an actual test failure (detects_semantic_mismatch: observed 0.9166666666666666, oracle expected 0.5). The target was not published.
- The reverse trigram to strsim transfer was REJECTED, not accepted: Wiring(Unsupported: capsule has unresolved imports or unfollowed symbol references). This remains an explicit limitation, not a reverse semantic success.
- Original target files remained unchanged for each transfer.

## Source evidence

- Upstream: https://github.com/rapidfuzz/strsim-rs, dacc84c0dc61eff0ee0ff66962bcf2e17018ad26
- Forward target and reverse source: https://github.com/ijt/trigram, 45af254dcd7b5c8aac4feb336192204791cd1e2f
- Structured case results: jaro-heldout-semantics-20261128.json
- Local run output: %TEMP%\composer-jaro-full-20261128.log

## Limitations

Engineer-selected APIs and authored contract tests; no proof of autonomous adoption, general compatibility or hostile-code isolation. The reverse dependency refusal remains unresolved. This is not a claim that all Composer CI jobs or the Windows installer pass. No commit or push was made.
