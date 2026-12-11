# Contract-aware isolated dispatch

Base 10528b9; Windows, locked offline. Concrete scheduler dispatch checks
network, storage, minimum memory, worker deadline and reviewed expected
output before invoking existing exact binding/case approval and receipt
admission. Five incompatible policies/expectations rejected before
registration. Existing generic first-party live tests use this entrypoint.

31 passed, zero failed, two ignored across portable, adapter and native
receipt tests. Both Python and JavaScript multi-file workers admitted,
failure controls and exact container cleanup verified.
CI run 48334841165 failed on err_expect in offline bundle fixture.
Corrected that diagnostic; strict local orchestration Clippy all targets
passed, plus two offline bundle regressions passed.

No automatic authorization, production graph dispatch, runtime attestation,
restart recovery, new external execution or deployment. Trusted host only.