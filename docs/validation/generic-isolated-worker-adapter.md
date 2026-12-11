# Generic single-file isolated worker adapter

Qualified on Windows, base 64042a5. The exported adapter accepts reviewed
single-file Python/Node scripts, immutable image IDs, bounded arguments
and a reviewed timeout. The existing scheduler independently checks binding
and exact-case approval; adapter measurement is not authorization.

Locked offline qualification:
- portable_scheduler: 7 passed, 0 failed.
- isolated_worker_adapter: 2 passed, 0 failed.
- native_cv01_receipts (ignored opt-in tests explicitly enabled): 3 passed,
  0 failed, 16.83 s. Python/Node output digests matched the existing
  first-party fixture receipts; stall, stdout/stderr overflow and rejection
  controls blocked downstream admission. Exact container ID cleanup verified.
- Filtered Docker listing after tests showed no composer-isolated containers.
- All three commands exited zero. Four unused legacy test-helper warnings.

Scope: trusted host configuration, Docker CLI/daemon and staging filesystem;
not remote runtime attestation. No multi-file dependencies, arbitrary
runtimes, restart or daemon-failure recovery, production architecture
integration or unfamiliar-application acceptance. Ambiguous create fails
closed; late daemon-side creation cannot be ruled out. No third-party
execution, dependency changes or deployment.