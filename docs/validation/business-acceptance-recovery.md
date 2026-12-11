# Business acceptance recovery checkpoint

The experimental PostgreSQL aggregate lowering and typed workflow inference are
candidate implementations, not promoted production capabilities.

Current evidence:
- Reference SQLite HTTP acceptance: 33/33 cases; both aggregate mutations rejected.
- Catalog admission mock tests: 6/6.
- Semantic repair controls: 2/2.
- Rust orchestration tests and CLI type-check gates passed in the previous
  implementation checkpoint; this does not establish linked execution.
- Windows acceptance runner parsed and executed its preflight.
- Docker server responded with version 29.9.2 and a local pinned PostgreSQL
  16 image was listed. No database container was provisioned during this checkpoint.
- MSVC C++ Build Tools and Windows SDK libraries remain missing. The remote
  PowerShell is not elevated, and other Rust builds plus low available RAM
  prevent safe installer/model startup. No unrelated processes were stopped.

From an elevated PowerShell with sufficient free RAM and no active Cargo jobs:
run scripts/verify-business-acceptance.ps1 with -RestoreBuildTools, -StartDocker,
and -PostgresImageId set to the full local PostgreSQL image ID. The script checks
each gate and stops on failure; it does not push or operate on a production DSN.
The ordinary PostgreSQL compiler still fails closed for typed business rules.
Only promote after fresh linked tests, generated application verification,
real-model acceptance and actual PostgreSQL contention evidence.
