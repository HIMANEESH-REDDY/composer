# Native fixture lifecycle and scheduler failure controls

Base e68e18600aa5deaac81935aaf28320b735da10fb.

The opt-in native CV01 fixture runner now creates a container separately,
validates its returned full ID, starts it with bounded binary pipes, and
removes that ID on success or failure. A successful Docker listing must
confirm removal before returning the result. Creation ambiguity fails
closed after an attempted cleanup of the uniquely named fixture.
The adapter maps deadline and output-limit errors to Resource, and
execution or cleanup errors to Execution instead of panicking on worker
failure. The measured fixture declaration includes the revised lifecycle,
isolation flags, mode and deadline; the fixture fingerprint domain is v2.
Old fixture fingerprints are not migrated to new approvals.

Initial Windows locked offline qualification:
cargo test --offline --locked -j 1 -p composer-orchestration --test native_cv01_receipts -- --ignored --nocapture --test-threads=1
2 passed, zero failed, 20.98 seconds; combined command exit 0, 98.89 s.
The existing two-worker native transformation and durable admission
passed in 13.01 s with unchanged output digests. Four live Python controls
through the approved driver failed as intended: stalled worker 3.8315 s
(3-second post-spawn deadline plus setup and cleanup), stdout cap 1.1826 s,
stderr cap 1.1624 s, nonzero exit 1.1665 s. Each control verified removal
of its exact container ID, terminal stage failure, blocked dependent,
and no admitted output. No fixture containers remained in the filtered
listing.

Only first-party fixed scripts and cached pinned images were executed,
with synthetic test approvals. Measurement still uses test assertions
and is not hardened against arbitrary adapter panic. The supervisor
bounds the attached CLI after spawn, not every possible daemon operation.
Daemon failure, late creation after a timeout, OS-level process-tree
containment, resource stress, runtime attestation, persistent scheduler
recovery and generic production worker adapters remain unqualified.
Production code and dependency pins are unchanged. No third-party code
execution or deployment. Remote CI skipped.

## Post-rebase qualification

Concurrent orchestration changes at 30980c92711745048831416f5b4e87b388175785 preserved. Combined tree 8c658c53f83edd35c7420236d2bb4c6d92f9ccfa passed both native integration tests again: zero failures, 11.69 seconds, combined exit zero in 88.30 seconds. Successful pipeline 3.9974 s; stall 3.7833 s, stdout 1.1243 s, stderr 1.1290 s, reject 1.1190 s. All four failure cases again blocked downstream execution and verified container removal. No matching fixture containers remained. Documentation-only amendment does not modify compiled source.
