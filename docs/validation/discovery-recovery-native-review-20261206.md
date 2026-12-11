# Requirement-grounded JavaScript discovery recovery (2026-12-06)

## Scope

Fixes the Trial 3 discovery blocker: the approved word-count source was absent from the ranked candidate list because ordinary GitHub relevance ordering did not surface it. The change adds a bounded, requirement-derived compact description search for JavaScript and reserves one of the existing eight discovery attempts for it. No repository name, approval pin, expected output or benchmark-specific candidate enters the query. No source was executed and no construction trial was started.

## Implementation

- Integration: `discover_compact_javascript_description_git` performs one bounded search (`language:JavaScript is:public size:<=256 in:description license:mit`) using the existing pinned-source and protocol inspection policy.
- Recovery: scalar requirements ending in `in`/`from`/`of` plus `text`/`string` derive an `operation subject string` query, for example `count words string`.
- Orchestration: JavaScript slots reserve one description attempt; npm and generic searches are skipped for that attempt. Python recovery is unchanged.

## Verification (actual outputs)

| Check | Result |
| --- | --- |
| Focused Rust unit tests | 7 passed, 0 failed, 2 ignored |
| Live compact retrieval | 3/3 target sources recovered in 28.13 s |
| Native discovery benchmark | 3/3 slots surfaced, 1 passed in 511.86 s |
| Exact admission | Exact repo+commit accepted; wrong commit, wrong repo and unreviewed license rejected |
| Clippy (`-D warnings`, changed crates) | Passed |
| Workspace regression | 490 passed, 0 failed, 103 ignored, 51 groups, exit 0 |
| Formatting | Passed |

Recovered word-count identity: `tenheadedlion/eleventy-plugin-wordcount-extended` at `8aaf74859a8d7546c12d6d3ede226781d17ac195`, entrypoint `src/wordcount.js`. Line-count: `jamestalmage/num-lines` at `e2b3b955da702f5d871a9ccd05d9e0f399aa130a`. Accent removal: `tyxla/remove-accents`, with the compact search returning GitHub HEAD `3a72e357300e5d192b86ad661dca9e7de7db67f8` and the combined native pool also containing the npm release pin `181808eb89732155a3a3352b3643e523ab565594`.

The live and native tests were executed in the isolated recovery worktree based on `e12aa83`. The four changed files were copied byte-for-byte to base `32e0f56` and SHA256-verified before the main workspace regression.

## Limitations

- Live search rankings can change. The tests require the named sources to appear, not fixed ranks.
- Discovery is metadata and protocol inspection only. No source was acquired, installed or executed.
- Exact admission assertions exercise the existing approval predicate; they are not owner authorization or independent review.
- Trial 3 remains failed, application acceptance remains 0/3, and no fourth trial was started.

## Next

Request explicit owner authorization for a fresh construction trial using the verified recovery path, then independently check actual application outputs and atomic publication.
