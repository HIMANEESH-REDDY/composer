# Portable execution binding and one-time result admission

Base 39dc533a739892e2fcc60205d8e1f4325d619b32.

PortableExecutionBinding v1 binds a caller-supplied unique request ID,
capability ID/revision and SHA-256 of the exact typed contract serialization,
repository URL and commit, implementation/runtime/dependency fingerprints,
an existing authorization packet digest, and the CV01 input digest.
The separately approved binding digest is domain-separated SHA-256.
Its computation is not approval. The versioned typed serialization is
Rust serde JSON, not a general cross-language canonical JSON standard.

PortableExecutionLedger is private, bounded, in-memory host state. It
registers only an exact independently approved binding, validates the
input frame, rejects duplicate IDs, and retains consumed IDs without
eviction (capacity 1024, then fail closed). A trusted host records a
verified observation only if it matches the approved binding, checks
the exact contract and input, validates the output frame, and binds the
output and bounded verification evidence bytes by SHA-256. Admission
compares the submitted receipt against the host-held record, rechecks
actual frame/evidence bytes and the contract, decodes the output, and
consumes the request on success. Rejected submissions do not consume it.
The receipt cannot grant authority or be accepted before host recording.

Trust boundary: the caller MUST independently obtain approval, measure
the actual artifacts, and establish behavioral verification of the exact
execution. This module checks correspondence of the supplied trusted
observations; it does not perform source measurement, authorize a
packet, verify the semantics of opaque evidence, authenticate a remote
worker, or sign a receipt. No cryptographic authentication beyond the
trusted local record comparison is claimed. A compromised host or
caller supplying fabricated measurements is outside this guarantee.
Request IDs must be generated and kept unique by the trusted caller.
Replay protection is limited to this ledger's lifetime; no durable
storage, expiry, restart recovery, transaction integration, or remote
attestation exists. No production path yet calls this ledger.

Initial Windows locked offline qualification:
- composer-orchestration --lib portable_execution_binding::: 6 passed.
- composer-orchestration --lib adapter_dispatch::: 2 passed, 1 ignored.
- composer-orchestration --lib inferred_polyglot_graph::: 6 passed, 1 ignored.
- Combined exit zero, 14 passed, 0 failed, 2 ignored; 79.66 seconds.
New tests reject unapproved bindings, unrecorded receipts, changed
repository/commit/implementation/runtime/dependency/authorization
identities, stale and same-revision edited contracts, substituted input
and output frames, substituted evidence even with recomputed hashes,
replayed receipts, oversized/empty evidence, capacity overflow and
undeclared authority fields. Test approval digests and evidence are
synthetic fixtures, not real execution authorization or behavioral proof.

No dependency modifications, discovered upstream execution, or deployment.
Remote CI skipped to avoid additional unapproved upstream trials.

## Post-rebase qualification

Concurrent typed output projection commit 99c1df2940de9eb0db4ba143ff823a33d8782276 preserved. Combined tested tree 5bbab44daec8f20171913dc4b974c273dc0239fb passed 6 portable binding, 2 dispatch, 6 inferred graph and 57 core tests (71 total, zero failures, two opt-in live tests ignored). Combined exit zero; 62.91 seconds. Receipt-only amendment does not modify compiled source.
