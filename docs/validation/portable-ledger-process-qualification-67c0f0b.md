# Portable ledger separate-process qualification

Base 67c0f0b76fd26dfd3a38ae22e9907d2f6762ffb0.

Three new repository-authored regression tests launch the Rust test
executable in independent OS processes using a dedicated ignored child
test entrypoint and disposable scratch directories. Production ledger
code is unchanged. The child entrypoint is not a production command.

Actual Windows locked offline qualification:
- composer-orchestration --lib portable_execution_binding:::
  13 passed, zero failed, one internal child entrypoint ignored by the
  parent harness (explicitly executed in spawned child processes).
  Test suite finished in 1.45 seconds.
- composer-orchestration --lib adapter_dispatch::: 2 passed, zero failed,
  one opt-in Docker runtime test ignored.
- Combined exit zero; 15 tests passed; enclosing command 98.74 seconds.

Process controls:
1. Separate register, record, accept and replay processes open the same
   scratch ledger. First admission succeeds; subsequent admission exits
   with the designated replay code; the consumption marker is retained.
2. Eight independent processes load the same receipt, rendezvous on
   fixture readiness files, then compete for admission. Exactly one
   process succeeds, seven exit with the designated replay code.
3. A first-party fault-injection process exclusively creates an incomplete
   request record, writes one byte, syncs the file, signals readiness and
   waits. The parent terminates that specific child and reaps it. A fresh
   process verifies that the partial record blocks recording and duplicate
   registration. The original incomplete byte remains unchanged.

The third test deliberately simulates an interrupted request write;
it is not an interruption hook inside the production ledger. This
qualifies process termination and restart behavior with retained local
storage, not power loss, storage rollback, hostile directory mutation,
or atomic recovery of downstream side effects. The parent uses bounded
polling for direct-child completion; cleanup is not a general production
process-tree supervisor. Synthetic approvals and evidence are used.
No global storage quota, production scheduling, remote authentication,
runtime measurement integration, dependency changes, third-party source
execution or deployment. Remote CI skipped to avoid unapproved upstream
trials.
