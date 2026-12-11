# Captured worker output and portable receipt evidence

Base 0968c9d4915de1e06614c8b7ce51b14e87011058.

The existing isolated JSON verifier now returns actual parsed values and
the exact bytes read by the bounded output reader through the optional
preflight_verified_process_outputs API. Each captured case has a one-based
index. Capture succeeds only if every reviewed case passes. The original
preflight API still discards results. Output reading now caps actual bytes
read, and mismatch diagnostics omit expected/actual payloads.

The first-party live measured-binding fixture captures exact JSON bytes
from two Python Docker cases and encodes the observed output as CV01.
The evidence includes SHA-256 of the original JSON bytes. The test checks
the receipt's CV01 and evidence digests, rejects substituted evidence
(including an equivalent JSON value with altered formatting), rejects
substituted output and replay, and checks that a negative preflight with
a mismatching second case returns an error rather than partial results.
The negative preflight is a test-only first-party control, not approved
upstream execution. Staging is measured again and matches before execution.

Windows locked offline qualification:
- composer-integration --lib polyglot::: 11 passed, 0 failed, 10 ignored.
- composer-orchestration --lib portable_execution_binding::: 13 passed,
  0 failed, 2 ignored (internal child entrypoint and explicit live test).
- composer-orchestration --lib live_measured_binding_durable_admission
  -- --ignored --nocapture: 1 passed, 0 failed, 4.73 seconds.
- Total 25 passed; combined command exit 0, 113.71 seconds.
  Ten other live runtime tests not run; internal child fixture invoked
  by parent tests. Remote CI skipped.

Scope: capture is JSON, not native worker CV01 transport. The test's
scalar conversion and evidence construction remain fixture-specific.
The portable ledger does not automatically invoke this capture API,
and scheduler/dispatch receipt integration remains outstanding.
No claim of runtime attestation, full dependency closure, or
production readiness. Capture retains up to 32 cases of at most 1 MiB
raw JSON each, in addition to parsed values. Existing runtime disk/log
limits and trusted staging assumptions are unchanged. No dependency
modifications, third-party source execution or production deployment.
Concurrent validation-only changes preserved; compiled source unchanged
by rebase.
