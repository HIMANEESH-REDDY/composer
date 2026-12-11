# Bounded capability-gap decisions - 2026-12-06

Base: cd6eaf9af2569141577a2c6b55086039b1e6bb61. Scope: advisory diagnostics for the discovered Python/JavaScript process graph; no new source, dependency, generation or execution authorization.

## Verification

- Clean starting workspace at 8b30427: cargo test --workspace --locked --offline -j 2; 473 passed, 0 failed, 99 ignored.
- Standalone Rust classifier prototype: red 0/2 (exit 101), green 2/2 (exit 0). The initial Rust invocation required explicitly selecting stable; no toolchain installation or configuration changes made.
- Final workspace on the updated base: cargo test --workspace --locked --offline -j 2; 480 passed, 0 failed, 99 ignored, exit 0. Four new classifier tests pass, including all 128 combinations of seven evidence flags; exactly one combination permits *consideration* of generation.
- Actual catalog-intake failure replay consumes the retained failure report; decoder had passed preflight, trimming had failed materialization, and review/discovery uncertainty remains. The classifier does not choose generation.
- Live Docker control: cargo test --workspace --locked --offline -j 2 live_candidate_preflight_rejects_zero_edge_mismatch -- --ignored --nocapture; 1 passed, 0 failed, 5.24 seconds, exit 0. The original fixture uses the immutable local Python image sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7. A defective local authored parity program passes its original case but fails independent zero-input case; the correct program passes all three cases. No publication.
- cargo clippy --workspace --all-targets --locked --offline -j 2 -- -D warnings: exit 0. Two pre-existing collapsible-if warnings and one test-only owned-path comparison fixed without changing asserted behavior.
- cargo fmt --all -- --check and git diff --check: exit 0.
- Initial integration compile failed because the new materialization error type lacked Debug; corrected and reverified.

Final log SHA-256:
- workspace: e157e8112350b8a975b230fc238de4eb747ec65fc3cddad0c4731ec0987f3462
- live: a8bec88c2c94508af788dfa63b5e5ccd3c0ccea8a9b77e4ad75039d25d701188
- clippy: bb5bdd80fb56d9e880bce2a3c14dda418ee79395b5576ef2bd69a02426d46919

## Scope and limitations

Discovery signals, exact approval availability, remaining eligible candidates, provisioning failures and component preflight results drive a deterministic advisory decision. Unknown rejection reasons are uncertain. A direct independent output mismatch is distinct from unresolved preflight failures; other materialization errors (including library-adapter errors that are still strings) remain conservatively unresolved. Successful component preflight is not whole-application acceptance. A bounded clean empty search is not a proof of global absence. No generation authorization, automatic generation or publication policy changes. No fresh unfamiliar-source application or repeatability trial counted. The live control proves the existing isolated preflight path, not a live complete discovery-to-generation route. Manual review only, no independent release certification. The three-app repeatability and pending catalog delivery evidence remain unchanged.