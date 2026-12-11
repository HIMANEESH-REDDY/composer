# Native CV01 measured fixture receipts

Base 3cab0780d81846623f712370ae91d10be8d60337.
The opt-in orchestration integration test stages the repository-authored
Python and Node reference peers from source revision 2309552. Test-only
measurement binds actual staged script bytes, runtime entrypoint, mode,
isolation flags, deadline and independently fixed input/output hashes.
Pinned cached image identities are inspected before and after execution.
No additional staged dependencies are present. Approval is synthetic
first-party fixture data, not approval for external code.

Each stage rejects incorrect approval, changed script bytes and changed
reviewed expectations before execution. The original binding is registered,
the isolated worker runs, and exact native stdout bytes are checked against
the contract and independent expected bytes. The host records captured
CV01 bytes in the existing durable ledger, rejects substituted output
and evidence, admits once and rejects replay through a reopened ledger.
The exact admitted Python frame becomes the JavaScript input. Capability
dependency declarations are checked. No production DAG scheduler or edge
adapter is invoked.

Windows locked offline results:
- cargo test --offline --locked -j 1 -p composer-orchestration --test native_cv01_receipts -- --ignored --nocapture
  1 passed, zero failed, 3.11 s; two actual native transformations.
- cargo test --offline --locked -j 1 -p composer-orchestration --lib portable_execution_binding:: -- --nocapture
  13 passed, zero failed, two ignored (internal child entrypoint invoked
  by parent tests, and existing live JSON fixture).
- Total 14 passed, zero failed; combined exit zero, 157.47 s.
- No leftover native receipt test containers in the filtered listing.

Observed output SHA-256:
Python c483cb13ae05b388f5b6b1613b16d12c51d0f941055b7ad66a266144f6c81847
JavaScript f03f02601f43ae104817ee80b509c926482978ecbd14225aa17c02db35c2373c

Scope: trusted frozen staging, synthetic approvals and fixed independent
fixture expectations. Pre/post measurement does not attest loaded code.
Configured resource limits are not stress-tested. Daemon-failure cleanup,
production dispatch, generic native adapters, scheduler integration,
authenticated runtime measurement and durable downstream transactions
remain unqualified. No dependencies modified, no discovered third-party
execution or deployment. Remote CI skipped. Concurrent identifier UTF-8
runner scripts and validation evidence at ba9a74e preserved; neither the
compiled Rust sources nor this test's fixtures changed in the rebase.
