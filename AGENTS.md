# Composer agent instructions

## Architecture and workflow
- Rust workspace: core owns invariants, repository acquires immutable source, intelligence analyzes source using Tree-sitter, integration verifies capsules/dependencies, orchestration coordinates construction; apps/cli and apps/api are entry points.
- Read architecture docs and relevant source/tests before changes. Preserve dirty files and unrelated work; inspect nested AGENTS.md before editing.
- Prefer maintained upstream implementations and reuse existing adapters. Record design tradeoffs, known failures and evidence in docs/architecture or docs/validation. No benchmark-specific hardcoding or simulated success.
- Public metadata/model suggestions are advisory. Never treat them as license review or execution authorization. Pin source identities, check archive integrity, enforce reviewed caches/images, protect credentials, and do not run untrusted upstream build scripts on the host.
- Independent acceptance contracts remain outside model prompts. Verify exact outputs, failure handling and atomic publication; do not weaken security or acceptance for convenience.

## Current delivery scope (P0)
- Freeze new language/runtime families, orchestration layers, and feature expansion until the existing Python/JavaScript path delivers three unfamiliar applications with independently specified and verified behavior (development acceptance, not release certification): number-to-words, Roman parity, and HTML entity processing.
- Work backward from the unchanged end-to-end runner (tests/run_cross_registry_remaining.py). Prioritize actual publication and independent behavior, then diagnose only blockers encountered on that path. Use small authored fixtures to isolate failures; never credit them as unfamiliar-source acceptance.
- For isolated development trials, permit explicit owner authorization of exact source and dependency identities after LLM-assisted advisory review and deterministic integrity, license, and security checks. Use the acceptance runner's --owner-authorization with externally supplied --reviews and exact reviewed cache digests; never generate approval from a model verdict or invent owner consent. Require immutable runtime IDs, full component contracts, all five graph cases and atomic publication. Do not inject a benchmark-specific candidate catalog or weaken runtime, oracle, dependency or security gates.
- Independent human source/security certification remains mandatory for production release; owner-authorized development outcomes must never be represented as independent certification. See docs/architecture/owner-authorized-development.md.
- Measure construction with payload-free stage timing and separate advisory selection benchmarks from live behavioral acceptance; never expose independent expected outputs to the model. See docs/validation/candidate-selection-pilot-20261205.md.
- Completion claims require runnable application artifacts or substantive real integration tests with independently checked actual outputs and retained evidence. Distinguish a replay of a known fixture from a fresh unfamiliar-source construction. Compilation, mocked tests and successful model replies alone are never application acceptance.
- After every completed run, record the real verdict and retain reproducible evidence; review and commit scoped, verified changes and sanitized evidence directly to main, then push with a normal fast-forward update and confirm the remote commit. Record failures honestly, never commit secrets or unverified fixes, and never force-push.
- Track the numerator of verified applications separately from discovery, unit tests, static review, and CI. For an external blocker, record the required owner action once and work on a reproducible delivery-path failure rather than repeatedly expanding discovery. Broader architecture work resumes after the three-app gate.

## Commands and gates
- cargo test --workspace --locked --offline
- cargo fmt --all -- --check
- cargo test -p composer-orchestration --lib autonomous_sources --locked --offline
- cargo test -p composer-orchestration --lib registry_polyglot --locked --offline
- cargo test -p composer-orchestration --lib unified_construction --locked --offline
- Run relevant Python and opt-in live Docker/model fixtures documented in docs/architecture. Distinguish ignored, mocked, live, failed and unavailable tests.
- Before releases verify build, dependency/security CI, independent acceptance, reproducible packaging, performance and rollback. Review versioning/changelog and measure accuracy/latency/resources against prior baselines when relevant; report actual results and blockers.
- Optimize resource/API cost and usability/accessibility. Make reversible engineering decisions independently; seek authorization for destructive, costly or irreversible changes.

## Known boundaries
- Unified native CLI still requires reviewed stages/catalog. The discovered Python/JavaScript graph route binds an inferred architecture before discovery, provisions reviewed manifest dependencies when enabled, and uses one native publication transaction. Exact source approvals and independent interface/behavior contracts remain mandatory.
- Native resolvers and CI scans already exist; do not duplicate them. A passing compilation or metadata query is not a verified constructed application.
- Discovered process graphs emit advisory capability-gap decisions from bounded discovery, exact approval and preflight evidence. Generation is never authorized by these diagnostics; incomplete search, dependency failures and unknown execution failures remain blockers. See docs/validation/capability-gap-decisions-20261206.md.
