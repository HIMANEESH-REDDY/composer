# Bounded two-PostgreSQL acceptance

This verifier adds an optional two_phase contract to the existing
ApplicationPostgresContract used by the staged, independently verified
application pipeline. It is **not** general-purpose distributed transaction
orchestration.

## Preconditions and isolation

- The pre-existing persistent-service contracts, dependency waves and
  independent primary PostgreSQL row expectations must pass first.
- Docker images are selected by immutable, already-installed image IDs.
- Both PostgreSQL servers run as disposable containers, with separate
  tmpfs-backed data directories, a private internal Docker network, no
  published host ports, bounded CPU/RAM and no production connection strings.
- Every transaction uses a verifier-generated ID and fixed SQL operations
  over the reviewed public.state(key,value) table. Caller-supplied SQL
  statements, arbitrary table names and external credentials are unsupported.
- The primary database begins at the independently asserted post-service
  state. The secondary database begins empty.

## Protocol and failure evidence

The verifier performs PREPARE TRANSACTION on the primary instance and
independently checks that it remains uncommitted. With controlled failure
injection enabled, it issues ROLLBACK PREPARED, independently checks that
both databases retain their prior values and rejects the application
transaction without publication.

Otherwise it prepares the second database and verifies both prepared
transactions are invisible to ordinary readers. Before either COMMIT
PREPARED, it writes a verifier-owned, bounded COMMIT decision (transaction
IDs, ephemeral container IDs and expected rows, but no passwords or SQL)
through a create-new temporary file, file sync and same-directory atomic
rename. On Unix it also syncs the directory. The normal path commits
both participants; the injected interruption path stops after committing
the first and relies on a reloaded decision to commit the second. Both
paths replay the journal to verify idempotence. Independent row assertions
and absence of prepared transactions remain mandatory.

A separate live test uses a short-lived **coordinator subprocess** to commit
the first database and exit immediately with a nonzero code. A different
subprocess then reloads the saved decision and completes the second database
commit. It verifies both participants and replays recovery again. The test
runs twice with new disposable database instances and rejects a corrupted
journal before touching the participants. The journal hash detects accidental
corruption, not malicious modification by someone controlling the trusted
scratch directory.

The live acceptance fixture must demonstrate three distinct outcomes:
an incorrect worker write is rejected; a deliberately interrupted prepare
sequence is rolled back and rejected; and a correct two-instance prepare
and commit passes with a verifier-owned evidence record.

## Important limitations

The new record demonstrates **process-level** decision recovery only while
both disposable database containers, their original IDs and the journal
remain accessible. It does not establish recovery after Windows host power
loss (file contents are flushed, but Windows directory-metadata durability
is unproven here), Docker service crash/restart, loss of the journal,
or a malicious journal replacement. It does not implement autonomous
discovery and reattachment to pending journals on application startup.

Once COMMIT has been recorded, the verifier will not choose rollback. If
recovery fails, the enclosing application transaction is rejected and the
disposable databases are destroyed; this is not a production recovery plan.
Journal files are inside the verifier-owned temporary pipeline directory,
which is removed on ordinary completion but can survive abrupt termination.
Existing or production PostgreSQL databases are never targeted.

There is no PostgreSQL replication, multi-host cluster, generic transaction
routing, cross-service compensation engine or long-lived durable application
database. Do not infer crash-safe **production** distributed transactions
from a bounded same-host acceptance test.