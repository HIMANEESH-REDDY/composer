# Portable approved execution driver

Base bc6278b0a18a081fdeee89fb36dbdf1a8b319720.

PortableWorkerAdapter defines a trusted host-side measurement and execution
boundary. PortableScheduler::drive_approved_case derives the dependency-ready
input, validates the expected output contract and exact binding, and
requires separately supplied independent approval digests for the binding
and exact expected-output case. The latter is domain-separated SHA-256
of the binding digest and expected CV01 frame digest. Digest computation
does not confer approval. The driver checks measured identity before
durable registration, invokes the adapter only after registration, checks
actual output size and exact reviewed byte equality, remeasures identity,
records host evidence and consumes the receipt before exposing output.
Pre-registration refusal leaves a ready stage unchanged. Post-registration
returned errors are terminal for this run. No automatic retry is granted.
Earlier lower-level trusted host transition APIs remain available.

Windows locked offline qualification:
- composer-orchestration --lib portable_scheduler::: 7 passed, zero failed,
  0.18 s; two new tests exercise refusal and failure controls.
- composer-orchestration --lib portable_execution_binding::: 13 passed,
  zero failed, two ignored (internal child entrypoint invoked by parent
  tests; existing live JSON fixture not run).
- composer-orchestration --test native_cv01_receipts -- --ignored --nocapture:
  1 passed, zero failed, 12.02 s; two actual isolated Python and Node stages
  now driven through the new adapter API.
- Total 21 passed, zero failed, combined exit zero, 162.93 s.
- No leftover native receipt containers in the filtered Docker listing.

Controls verify incorrect binding and case approvals cause zero adapter
calls, pre-execution measurement mismatch prevents launch, success
exposes the next stage, and incorrect output, changed post-execution
measurement, returned worker failure and oversized output are terminal
and block downstream stages. Live fixture output digests unchanged:
Python c483cb13ae05b388f5b6b1613b16d12c51d0f941055b7ad66a266144f6c81847
JavaScript f03f02601f43ae104817ee80b509c926482978ecbd14225aa17c02db35c2373c

Scope: generic host-side orchestration, not a generic isolated worker
implementation. Only a fixed first-party Docker fixture implements the
adapter in the live test, with synthetic approvals. The trusted adapter
enforces isolation, deadlines, resource bounds and artifact measurement;
driver size checks occur after adapter return and do not bound allocation
inside it. Adapter panic, nonreturn and daemon failure are unqualified.
Exact-case equality is not general behavioral verification.
The existing architecture scheduler, durable run restart, runtime
attestation, generic production adapter, storage quotas and resource
stress testing remain open. No dependency changes, discovered third-party
execution or deployment. Remote CI skipped. Concurrent identifier trial
failure evidence and retention regression changes at 69a9af3 preserved;
compiled Rust source and worker fixtures unchanged by rebase.
