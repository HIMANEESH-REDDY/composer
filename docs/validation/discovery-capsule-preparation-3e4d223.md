# Static capsule preparation qualification

Base 3e4d2230a206be9345f5a67643ea31d356efdb38.
New library and CLI prepare mode; existing execution constructors unchanged.

Windows offline locked regression:
    cargo test --offline --locked -j 1 -p composer-orchestration --lib discovered_polyglot_graph::tests -- --nocapture
18 passed, zero failed, 13 opt-in tests ignored. New selection control
rejects changed report bytes, out-of-bounds indices, path traversal,
duplicate candidate identity and purported discovery authorization.

    cargo build --offline --locked -j 1 -p composer-cli --bin composer-discovered-graph
Passed, exit zero, dev build 61 s. Combined command 144.28 s.
Binary SHA256 0a955bb93216358b173114207274ac13df437b22a29b7c7aee25337dc1dc60be.

    python tests/check_discovery_capsule_preparation.py --exe <exe>
Static live public-source control: sindresorhus/strip-bom, index.js.
Repository metadata selected by the operator via GitHub, then formatted
as a discovery report for the test. Not automatic Composer discovery.
Commit c691ec5724be8bb61e9df269a2577fcba41353f7
Tree 8ada0b8a6269f98b82c5c584e435b956e5914ef6
Manifest SHA256 40706ffd7aba634c65740f519d18f55e282dbe9c53ce39dfe8cab0db8c04e484
Independent GitHub blob SHA1 5ef6812a9d528c6cdb80df811761c874f8144e1c
matches extracted index.js (Git blob header and exact file bytes).
Three verified files; license evidence license; unresolved imports empty.
All file sizes/hashes independently checked by Python harness.
Existing output collision and report digest tampering rejected.
Review and execution flags false. Temporary review bundle cleaned by test.
The first CLI test was rejected because the harness used string instead
of the existing text field kind; corrected the fixture without changing
the executable. Successful corrected run 5.30 s, exit zero.

Previous commit CI: main CI run 48238863545 passed; 12 successful,
10 in progress, four queued among 26 returned workflows.
Full matrix and this change's CI unverified.

No upstream code executed, no dependency installation, no new execution
approval or production deployment. One selected public JavaScript source
control, not generalization evidence, authenticated upstream provenance
for all files, or Python live preparation qualification. Report hash
provides integrity, not authentication. Direct callable-to-process
binding and reviewed dispatch for the selected repository remain open.
