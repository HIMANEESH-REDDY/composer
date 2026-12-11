# Consolidated runtime acceptance - 2026-11-30

Tested source commit: f6f9eaeaf60886776431fb58fba5f706cd6e508e, Windows development machine. Used the Rust test executables from the consolidated workspace library build; no Rust source changes in this pass.

Previously recorded workspace library results: 286 passed, 0 failed, 42 ignored. Two native construction gates subsequently passed. This pass explicitly ran five further ignored tests.

| Test | Result |
| --- | --- |
| pinned_bevy_workspace_matches_cargo | Passed, 101 members, excluded paths rejected |
| public_workspace_topology_matches_cargo | Passed: Tokio 10, Tower 4, Bevy 101, rustls 14, Nushell 46 |
| live_relational_scheduler_gate | Passed |
| live_generated_native_abi | Passed: C and Python clients, incorrect return signature rejected |
| live_go_module_python_pipeline | Passed: local Go module import and Python pipeline |

The initial topology run failed because fixture metadata contained absolute paths from before the local workspace relocation. Original metadata was retained as a local backup. Fresh Cargo metadata was generated with --offline --locked --no-deps --format-version 1 and both tests then passed without changing Rust code or acceptance assertions.

The ABI and Go/Python tests used the following exact local Docker image IDs:
- GCC: sha256:169ad652c36ea40af75d6a66682f527dbf0ad02982295d0a8c76f2ee803efeae
- Go: sha256:1ae0735f00daffa3aaf1363a5184c0d2dc55c78e3db4ec70241cdac97bf84b59
- Python: sha256:e48f59cdba69a3cbd9ed2cf0f348d90d45a8d350d98134cf1070bc106ee9ed90

Remaining ignored tests: 35 not executed in this consolidated acceptance series. Workspace topology is not dependency closure, upstream build, or application execution evidence. Native ABI and Go/Python results cover bounded fixtures, not arbitrary language interfaces. Fresh live model acceptance was not attempted with less than 1 GiB free physical memory after runtime tests. Older conflicting recovery snapshots remain local, not silently discarded or published.
