# Engineering session evidence - 2026-11-28

## Local changes (not committed)
- The reverse trigram -> strsim transfer now gets past the original import gate and compiles its direct/dev dependencies. Stable run failed on the target's original nightly-only benchmark, E0554. Reused the existing pinned nightly verifier in the semantic benchmark only for the reverse target, with three required successful trials; no test scope reduction or compiler bypass.
- Exact nightly image pull succeeded. Full nightly run not yet executed.
- NSIS download now retries the exact pinned version at most three times and checks the installed compiler version. Actionlint passed on both workflows; clean Windows installer acceptance is not yet executed.
- The 30-target hosted evidence audit is in heldout30-hosted-log-audit-20261128.json. It is a scoped log audit, not a human release review.

## Evidence and remaining gates
- P1: exact-head hosted recovery job 140676120248 demonstrated first-source behavioral failure, second-source success, version isolation, and all-failure non-publication.
- P0: hosted discovery job 140676121767 demonstrated registry discovery and one independently tested integration; not arbitrary autonomous code adoption or verified registry-to-Git correspondence.
- P4: Windows Docker daemon responded, but runsc was not registered. Probe classified runsc_runtime_not_registered; no VM isolation claim or independent human audit.
- P5: ten local debug CLI --help subprocess measurements in ms: 1078.54, 21.46, 22.83, 23.17, 25.70, 22.02, 21.97, 18.51, 23.67, 20.27. Median 22.425 ms; executable 15,144,960 bytes. First invocation materially slower. No release performance or integration memory conclusion.
- Memory fell to 0.79 GiB free after the image pull. Do not force new builds or shut down user processes. Rerun nightly acceptance with sufficient memory.

Existing local edits were preserved; no new commits, pushes or PRs.

## Follow-up verified on 2026-11-28
- Reverse trigram -> strsim transfer: three fresh disposable target copies, pinned nightly, 1024 MiB verifier memory limit, independently checked contracts and full target suites all passed (27.64, 22.32, 22.23 s). Original inputs preserved by benchmark. Evidence: trigram-reverse-nightly-20261128.json. Earlier stable forward trial records are separate; combined benchmark not rerun as one invocation.
- Discovery metadata subprocesses now drain stdout/stderr concurrently with a strict per-stream cap and existing deadline; repository deduplication applies only after a candidate passes checks. Regression suite: 7 passed, 0 failed (includes subprocess fixture); cargo fmt check passed.
- Discovery integration test now reuses the existing isolated CLI runner rather than cargo run on every operation. Live public discovery result recorded separately when verified.

- Follow-up live external discovery completed with exit 0: strsim 0.11.1 selected and compiled/tested against independent trigram target, textdistance alternate discovered, excluded-owner control passed. See external-discovery-live-20261128.json. Git registry provenance and general semantic discovery are still limited. Container RAM sample 381.5 MiB of 1024 MiB, not peak.

## Query-only discovery and nested module follow-up
- Optional --function: real query 'jaro similarity' returned five public candidates; reviewed strsim 0.11.1 independently verified on trigram. New AST traversal supports nested public scalar functions; lexical ranking is advisory. Nine discovery regression tests passed before later graph changes.
- Corrected Windows exact-case matching and Tree-sitter inline module scopes after first real geometry extraction failed and range closure expanded to 19 files. Final intelligence suite 23/23; actual pinned capsule file counts 8, 5, 4. Real full multi-file benchmark exit 0: geometry 104 tests, totient 85 tests; three no_std attempts refused, not counted as successes. Docker Desktop was started with normal CLI command after engine became unavailable; settings untouched.
- Evidence: query-discovery-and-nested-imports-20261128.json. No commit or push.

## Parallel capability-engine follow-up
- Added opt-in generic and exported macro discovery, macro-specific contract checking, explicit upstream default-feature disabling, and structured Cargo.lock graph evidence. Existing scalar discovery and default reuse behavior preserved.
- CLI cargo check and integration library tests passed (71/71). Actual live public benchmark exit 0: itertools 0.15.0 equal (5.651 s), hex-literal 1.1.0 hex (1.872 s), both integrated into separately staged pinned cfg-if target, original untouched, wrong oracle rejected and no output published. Generic request specified equal; macro discovery query did not specify symbol.
- Host Linux tests only: no freestanding no_std claim, no macro expansion discovery, no arbitrary semantic autonomy, no authenticated crate-to-Git mapping. Evidence: extended-api-public-20261128.json.

## Contract-driven autonomous selection follow-up
- Added compose-discovered-rust: live discovery, exact-version reviewed API inventory (no capability alias mappings), bounded candidate ranking and existing offline recovery. Generic/macro and feature options pass through. Existing command preserved.
- Two complete real public benchmark invocations passed against pinned cfg-if, both domains. Jaro failed the independent similarity oracle; Jaro-Winkler recovered in the same package. Hex macro succeeded. Five unreviewed live suggestions excluded per invocation. Both targets preserved.
- Recovery reports retain the actual failed-test marker and assertion; diagnostic regression initially failed on wrapped compiler errors, corrected, final 74/74. Final live rerun recorded the expected failed assertion and exit 0.
- Still bounded to reviewed APIs, lexical discovery, a single tested target, no general cross-repository autonomous fallback or arbitrary semantic inference claim. Evidence: contract-driven-public-20261128.json. No commit or push.

## Cross-repository contract-driven follow-up
- Added bounded exact-release reviewed cache lookup using existing Tree-sitter public API traversal and Cargo info --offline, plus repository-diverse ordering. Unreviewed discoveries are not executable. No new dependency introduced.
- Integration library regression suite 75/75; formatting, diff and actionlint checks pass.
- Generic query 'itertools equal' on pinned byteorder: three fresh staged target copies passed, with original nightly-only benchmarks retained via the pinned nightly image; first stable run rejected E0554. Successful verifier times 28.924, 28.940, 29.146 s.
- Cross-repository stress test on pinned trigram: query 'jaro winkler' intentionally conflicts with independently authored Jaro oracle. First run rejected strsim::jaro_winkler by assertion, selected textdistance::str::jaro, passed original suite and preserved input. This is verified recovery rather than general intent inference.
- Exact claims from registry .cargo_vcs_info.json still do not cryptographically link archive to Git commit.
- Snapshot evidence cross-repo-autonomy-20261128.json distinguishes completed trials from pending trial results; full 3/3 gate requires exit 0 and three records.

- Separate read-only source correspondence audit passed 3/3: strsim 11 files (3 Rust), textdistance 43 (34 Rust), itertools 88 (76 Rust). Every regular archive entry compared against pinned Git blobs except listed normalized/generated metadata, manifest, and lockfile. Archive hashes recorded. Not publisher authentication or a mandatory runtime provenance gate. Added CI acceptance step.

## Mandatory reviewed archive pins and compiler typed wrapper
- Outstanding cross-repository benchmark completed 3/3 (75.564, 80.760, 73.218 s; successful verifier only), exit 0. Earlier engine, before the new mandatory provenance checks.
- Autonomous inventory schema 2 requires approved exact SHA-256 for every package/version. Before and after offline verification compare cached archive hash and every regular extracted source file using pinned upstream tar and flate2; resolved lock checksum must agree. Legacy manual commands remain compatible. No full transitive supply-chain or host TOCTOU claim.
- Extended bounded explicit target type facade; original cfg-if missing_docs lint exposed a wrapper regression, fixed by adding real doc comment. Corrected live suite exit 0: strsim 13 archive entries, hex-literal 10. Both reviewed checks and independent tests passed, scalar fallback confirmed. Unit suite 76/76 before final documentation/diagnostic follow-up.
- Read-only source byte audit covers four releases; hex-literal nested package path corrected and verified. No publisher authentication claim.
- Evidence: mandatory-provenance-20261128.json. Multi-capability acceptance in progress; no commit or push.

- Final integration regression 76/76, exit 0. Multi-capability real rustc-hash acceptance passed: invalid reviewed digest and incompatible explicit f32 return rejected without publication, correct typed strsim facade and hex-literal macro integrated through two staged invocations. Both independent contracts executed successfully in final target, original preserved, 19 resolved lock packages. Successful verification times 6.849 and 7.310 s. Not a single atomic batch or three repetitions. No commits/pushes.

## Strict atomic contract batch
- New compose-discovered-batch (2-5 standalone contracts): typed reviewed candidate pool permits non-lexical matches; strict offline Cargo lock resolution checks every registry package archive and extracted source before and after a locked no-repair all-targets test. Private intermediate copies; single final rename after all stages, exact test bytes retained. Existing commands preserved.
- Initial Windows CLI stack overflow (including --help), transient crashed-executable lock, and legacy V1 checksum issue corrected. CLI build/help/version smoke passed. Final integration library regression 77/77. Registry index digest match 4/4. Separate Git correspondence for either (12 files) and rustc-std-workspace-core (2 files) passed; generated files excluded only from Git comparison.
- Real cfg-if batch: 3/3 successful runs, final exit 0. Rust E0308 rejected lexical Levenshtein candidate, non-matching reviewed Jaro passed, then itertools equal passed; both original independent contracts executed in final stage. All four registry packages (123 archive files) matched each run. Missing either pin caused step 2 rejection, no published destination, scratch removed, original unchanged. Scope: single previously used target; test deliberately mismatches query and oracle. No general semantic ranking, publisher authentication, arbitrary workspace/Git dependency coverage, immutable host cache snapshot or process-crash recovery claim. No commit or push.
- Evidence: atomic-contract-batch-20261128.json; usage: atomic-contract-batch-20261128.md.
