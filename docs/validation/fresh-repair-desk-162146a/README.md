# Five-family registry and fresh relational acceptance

Base: 162146a908e3c09e1f0231fac082d32c140fd4d9.

CI run 47972263502: three Python/JavaScript construction trials passed (three pipeline cases each); the five-language test failed with "crate version missing" during registry-backed recovery. A live crates.io lookup for levenshtein-distance returned id=levenshtein-distance, max_stable_version=null, max_version=0.0.0; its only returned version (0.1.1) was yanked. This reproduces the metadata condition, not the exact unlogged candidate from CI.

Correction: only an explicit null stable release with matching crate identity in an unpinned lookup is treated as unavailable. Missing fields, wrong identities and pinned-release failures remain errors. The regression checks that the next reviewed stable candidate can be selected and that malformed and pinned responses fail closed.

Windows validation: registry_polyglot suite 28 passed, 0 failed, 7 ignored; strict orchestration Clippy, formatting and diff checks passed. Full workspace on base 162146a: 501 passed, 0 failed, 112 ignored. New five-family live execution remains unverified.

Fresh first-party relational repair-desk workload: frozen requirement and independent 22-case HTTP/database oracle, no upstream execution. Qwen2.5:3b-instruct and Gemma3:4b both rejected the requirement during inference. A candidate planner prompt change clarified foreign-key existence, but Gemma still treated omitted temporal, external and aggregate features as uncertainties. No output published on any of the three attempts; no behavioral case reached execution. The unproven prompt change is excluded from the commit. Do not count any of these as completed application construction. Local Docker daemon unavailable.
