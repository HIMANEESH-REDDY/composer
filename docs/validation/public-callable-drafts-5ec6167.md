# Prepared callable drafts and public source preparation

Base 5ec6167a74209710aaa85f355ab9ceaf8b42f96b.
Adds bounded unary scalar draft generation and CLI draft mode.

Prior local qualification before the license filename fix:
- Initial Rust build rejected equality on ApiScalar (no PartialEq);
  replaced equality with pattern matching.
- cargo test --offline --locked -j 1 -p composer-orchestration --lib library_process::tests -- --nocapture
  5 passed, zero failed, 15 opt-in ignored.
- cargo test --offline --locked -j 1 -p composer-orchestration --lib library_process::tests::live_prepared_callable_drafts -- --ignored --exact --nocapture
  One live test passed in 12.61 s: two locally authored Python and
  two JavaScript contracts, invalid callable and changed parent digest
  rejected for both. Original capsules unchanged.
  Python image sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
  Node image sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694
- CLI cargo check passed (19.03 s). Standalone build recovered after
  remote timeout: 51.92 s, exit zero; executable SHA256
  2cae78e5e9a331b3a221340135091f51f5771649a866ba5366dc0e63e5d6645c.

Initial read-only public CLI test: strip-bom preparation and draft
passed; humanize preparation rejected incomplete license/provenance
evidence. Independently inspected pinned humanize tree and pyproject:
root LICENCE and MIT declaration. Capsule collector only recognized
LICENSE, not LICENCE. Added narrowly scoped British spelling support
for regular files and regression including near-miss and directory
exclusion; independent review remains required.

Corrected revision:
    cargo test --offline --locked -j 1 -p composer-intelligence --lib capsule::tests -- --nocapture
4 passed, zero failed, 0.34 s.
    cargo build --offline --locked -j 1 -p composer-cli --bin composer-discovered-graph
Passed, 61 s. Binary SHA256:
5cc05877052e70df714f3227b9aabba99d6101c06ee70fa2667affedbab4e8ce
    python tests/check_public_callable_drafts.py --exe <exe> --sha256 <hash>
Passed, overall combined command 84.28 s, exit zero.

Manually selected, independently retrieved public GitHub metadata:
- sindresorhus/strip-bom c691ec5724be8bb61e9df269a2577fcba41353f7
  tree 8ada0b8a6269f98b82c5c584e435b956e5914ef6
  source index.js Git blob 5ef6812a9d528c6cdb80df811761c874f8144e1c
  3 verified parent files; parent manifest
  ced69f99ab06b1bd537a395764cda272c6ee5a5b4b5f5c3dfe36fda0bffd07de
  selected default; 4 derived files; derived manifest
  ba1d5ae5ecce610b7819893c4711afb6454e87433ee4d2ae19b8c3d28af4fa76
  generated bridge SHA256
  901aab2af42a23b1a32f88e90bc2590304d3dbc84d25d333393d66b443ad7dc1
  bridge digest identical across two preparations; parent manifests include
  time/identity metadata and differ. All copied and derived file hashes checked.
- python-humanize/humanize 8faaddc54607624e0acf3bce59f85b400969db24
  tree c14dd3a21ad106b07557907f2c13e609104a86e9
  source src/humanize/number.py Git blob e5a2612d9fc5908323cd7b8449c6187d5e01c834
  8 verified parent files; manifest
  ec0aa6cd33cffb944797e4508bf66a393285cc691d21f137b767cfc0c8d199a8
  Preparation only; no Python public adapter generated.
Both entrypoint bytes matched independent Git blob IDs.
Temporary review bundles cleaned by harness; all execution/review flags false.

Previous commit CI snapshot 29 successful, 2 failed, 1 running of 32.
Main CI 48240036960 passed. External selection 48240037084 failed in
workspace batch on serde_core =1.0.229 resolution, despite earlier
cross-repo successes. Registry bridge 48240036870 failed five-family
application on invalid Go module proposal and no reviewed Rust match.
No dependency pin changes; new CI unverified.

Scope: no upstream execution, independent human authorization or
automatic public discovery. Generated public JS bridge is static evidence
only. Local fixture behavioral results precede the narrow LICENCE fix;
final revision rebuilt and tested static preparation. No release installer
or production deployment. Generated bridge discovery-bound dispatch
and public Python bridge generation remain open.
