# Dependency-aware portable scheduling and durable admission

Base e811bed2092621299789eb0756c20109c2c80761.

New exported PortableScheduler API manages one bounded host-driven run
of up to 32 capability stages. It validates the exact contract dependency
graph and explicit root, edge or fan-in inputs before admitting any work.
All control and data dependencies must be admitted before a stage is
ready. Derived CV01 input is validated through the existing typed edge
and fan-in APIs. An independently approved binding must match this exact
input and stage contract before durable registration. A trusted host
records measured, independently verified native worker output and consumes
its durable receipt before the scheduler exposes that output to dependents.
Observation/admission failure is terminal within the run; the host can
mark execution failure explicitly. Failed dependencies block descendants.
No reset or automatic retry grants a new execution.

Windows locked offline results:
- cargo test --offline --locked -j 1 -p composer-orchestration --lib portable_scheduler:: -- --nocapture
  5 passed, zero failed, 0.12 s.
- cargo test --offline --locked -j 1 -p composer-orchestration --lib portable_execution_binding:: -- --nocapture
  13 passed, zero failed, two ignored (internal child entrypoint invoked
  by its parent tests, existing live JSON fixture).
- cargo test --offline --locked -j 1 -p composer-orchestration --test native_cv01_receipts -- --ignored --nocapture
  1 passed, zero failed, 13.24 s. Two actual isolated transformations.
- Total 19 passed, zero failed; combined exit zero, 157.31 s.
- No leftover native receipt test containers in the filtered listing.

Live fixture now registers both stages and admits their native outputs
through the scheduler, checks initial downstream blocking, byte-exact
mapped handoff and durable replay refusal. Its prior receipt substitution
controls remain covered by the existing ledger unit regressions; the
live test now exercises scheduling transitions instead of separately
recording and consuming receipts. Output digests unchanged:
Python c483cb13ae05b388f5b6b1613b16d12c51d0f941055b7ad66a266144f6c81847
JavaScript f03f02601f43ae104817ee80b509c926482978ecbd14225aa17c02db35c2373c

Scope: first-party fixture runner and synthetic approvals only. The
scheduler does not launch workers itself, authenticate measurements,
generate approvals, or invoke the existing architecture scheduler.
Its run state is in memory, with durable receipt replay protection only;
restart recovery, run lineage, atomic downstream transactions, generic
native execution adapter, runtime attestation, global storage quotas,
resource stress and daemon-failure cleanup remain open. No dependencies
modified, no discovered third-party execution or deployment. Remote CI
skipped. Concurrent identifier-runner test and documentation changes at
0e35a9f preserved; no compiled Rust sources or live worker fixtures
changed in the rebase.
