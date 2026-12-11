# Standalone generated-adapter dispatch acceptance

Base ea45ed973050999ef677dc65c4856edc6ce8d1cc.
Main CI run 48246165478 failed at Clippy (job 148105071248):
collapsible_if in adapter_dispatch.rs. Replaced nested conditional with
equivalent let-chain; no change to approval or execution semantics.

Windows locked offline qualification:
    cargo clippy --offline --locked -j 1 -p composer-orchestration --all-targets -- -D warnings
Passed, 73 seconds.
    cargo build --offline --locked -j 1 -p composer-cli --bin composer-discovered-graph
Passed, 76 seconds.
Executable SHA256:
8bc767177694d35b498346d297a8bcb3b340f41ac2b0ef1116216f7291363994
    python -u tests/check_discovery_dispatch_cli.py --exe <exe> --sha256 <hash>
Combined command exit zero, runtime 213.70 seconds.

Existing cached immutable images:
- COMPOSER_PYTHON_IMAGE_ID=sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
- COMPOSER_NODE_IMAGE_ID=sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694
Docker Desktop Linux runc.

Four first-party standalone applications passed: two direct process
routes and generated Python and JavaScript bridges. Each application
passed six component contracts and two pipeline contracts (24/24 and
8/8 total). The harness invokes the actual draft command, checks the
derived manifest and generated bridge hashes, then invokes dispatch,
requiring derived reproduction and published evidence. Original target
and parent manifests remain unchanged.

Six previous rejection controls passed: wrong packet hash, wrong report
hash, wrong discovered commit, duplicate candidate, missing interface
review, wrong expected final output. Ten new controls passed (five per
generated language): altered parent manifest hash, altered derived
manifest hash, invalid symbol, absent derivation binding and mismatched
interface description. Rejected outputs were not published. All fixtures
and synthetic review identities are local; no upstream code executed.

Base CI latest observed snapshot: 19 success, 1 failure (Clippy), 8 in
progress among 28 returned workflows. New CI not yet verified. Previous
external batch acceptance failure on serde_core =1.0.229 remains open;
no dependency pin changes.

Before public execution, retain exact source revision and source/derived
capsules; independently review provenance, license and dependency closure,
interface and contracts; pin runtime images, packet digest and executable;
obtain explicit execution authorization for that exact trial. The current
test does not establish authenticated human approval or autonomous
repository discovery. No release installation or production deployment.
