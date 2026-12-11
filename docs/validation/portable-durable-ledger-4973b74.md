# Persistent portable execution receipt ledger

Base 4973b74eac84cf1d1f3a4a8e215e7470863fcbc1.

The trusted host can open an existing private local ledger directory.
The API never creates a missing replacement directory. Request,
receipt and consumption records use exclusive create-new operations.
Existing records are not overwritten or deleted. Each JSON record is
bounded to 16 KiB; request IDs are validated lowercase hexadecimal.
Ordinary-file and directory checks reject symbolic links and Windows
reparse points at the checked paths. The trusted host must secure the
directory and ancestors from modification; these checks are not a
defense against a compromised host or concurrent hostile path changes.

Registration requires the independently supplied approved binding
digest. Result recording and admission retain the exact contract,
artifact identity, frame and evidence correspondence checks. Before
returning the decoded output, admission exclusively creates and syncs
a consumption marker. On Unix directory sync is also attempted.
A retained marker, even empty, blocks reuse. Partial request/receipt
records fail closed. A crash or storage failure may lose delivery,
rather than permit repeated admission. No distributed lock, external
transaction, receipt signature or remote attestation is claimed.

Windows locked offline qualification:
- composer-orchestration --lib portable_execution_binding::: 10 passed
  including four new durable ledger tests.
- composer-orchestration --lib adapter_dispatch::: 2 passed, 1 ignored.
- composer-orchestration --lib inferred_polyglot_graph::: 6 passed, 1 ignored.
- Combined exit zero: 18 passed, zero failed, 2 ignored, 93.31 seconds.

New tests reopen the ledger for each transition, reject consumed
receipts and duplicate registration, race eight concurrent threads
with independent ledger handles (exactly one accepts), reject
unapproved bindings and substituted output/identity, and simulate
partial records and empty consumption markers. Missing directories
are not recreated. These are in-process reopen/concurrency tests,
not separate-process restart, forced termination or power-loss
experiments. Approval and observation fixtures are synthetic.

The persistent store has no global request count quota, pruning,
durable transaction integration, rollback protection or backup
recovery. Trusted storage permissions/provisioning are caller duties.
Windows directory-entry durability after power loss is unqualified.
Actual measurement and independent behavioral verification remain
caller obligations. Production dispatch does not yet use this ledger.
No dependency changes, upstream execution or deployment.
Remote CI skipped to avoid additional unapproved upstream trials.
