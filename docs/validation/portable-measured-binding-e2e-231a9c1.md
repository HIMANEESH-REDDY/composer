# Measured portable binding and first-party isolated execution qualification

Base 231a9c19aa4ae18717d1a5c94a93889c021eaba0.

Corrected a binding omission: the reviewed behavioral contract-file digest
was measured but not part of the implementation fingerprint. The new
domain composer-portable-reviewed-implementation-v2 binds that digest
alongside the capsule inventory, entrypoint and source/target language.
Previously generated measured implementation fingerprints differ and must
be remeasured and independently approved; no automatic approval migration.
A stale review of a changed contract file fails measurement. Updating the
review digest yields a different binding, not acceptance under old approval.

A first-party opt-in integration test prepares a real measured binding
from a frozen fixture capsule, an explicitly empty staged dependency
directory, reviewed JSON cases and the exact cached Python image.
Approval is a synthetic test-only digest, not an owner authorization for
third-party code. Wrong approval, stale and updated changed contracts,
changed staged dependency bytes and changed source bytes are rejected
before the test executes anything. The original restored binding is
registered in the durable ledger. The existing isolated JSON preflight
checks two fixed uppercase cases in the pinned image. Repeated artifact
measurement after execution equals the original. The host constructs
test evidence and encodes the verified expected value as CV01 for the
first input. The durable ledger accepts it once and rejects substituted
output and replay after reopening.

Initial Windows locked offline results:
- composer-integration --lib adapter_evidence::: 11 passed, 0 failed,
  one read-only runtime test ignored.
- composer-orchestration --lib portable_execution_binding::: 13 passed,
  0 failed; internal child entrypoint and live test ignored by default.
- composer-orchestration --lib live_measured_binding_durable_admission
  -- --ignored --nocapture: 1 passed, 0 failed, 2.85 seconds.
- Total 25 passed, zero failed; enclosing command exit 0, 129.59 seconds.

Scope: the existing verifier checks actual JSON output equality but does
not return captured CV01 output bytes. The integration test uses a CV01
encoding of the verified expected value, explicitly labelled as such.
This is not a production CV01 execution route, runtime-loaded-code
attestation, proof of arbitrary dependency closure, or independent
production certification. Staging must be frozen and trusted. No
production scheduler or dispatch route was changed. No dependency
modification, discovered third-party execution or production deployment.
Remote CI skipped to avoid additional unapproved upstream trials.

## Post-rebase qualification

Concurrent list-nonempty projection and identifier-pipeline evidence at 671dda3913c70a60874d6f152d20fdfb4dda8025 preserved. Combined tested tree 137921527d0ea51bc9ed707e0455666e1a03d893 passed 11 adapter-evidence tests, 13 portable binding tests, one explicit live measured-binding test (two isolated JSON cases; 2.94 s), and 8 library-process tests: 33 passed, zero failed. 19 library runtime tests and one standalone read-only measurement test not run; the internal child entrypoint executed through its parent tests. Combined exit zero; 123.76 seconds. Receipt-only amendment changes no compiled source.
