# Standalone discovery dispatch CLI qualification

Source revision 16cad8224f6bfe33d278bc55a6f016a14a421f1d.
Production source unchanged. Added reproducible black-box test
tests/check_discovery_dispatch_cli.py. Actual Windows executable built:
    cargo build --offline --locked -j 1 -p composer-cli --bin composer-discovered-graph

Build finished in 54.85 s, exit zero.
Executable SHA256:
    06d5b600c627b8dfcd1017954dabc4ce4fb3a1591f0473c7cad96ebcb1ccec88

Use the exact independently recorded binary digest. Existing Docker Desktop
Linux runc and local immutable images (no pulls):
- COMPOSER_PYTHON_IMAGE_ID=sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
- COMPOSER_NODE_IMAGE_ID=sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694

Commands:
    python tests/check_packaged_graph_cli.py <exe> <sha256>
    python tests/check_discovery_dispatch_cli.py --exe <exe> --sha256 <sha256>

Existing smoke suite: 5/5 passed, including original mode usage,
malformed JSON and oversized request rejection. New suite executed
the standalone binary with two independently prepared local process
capsules (Python and JavaScript). Each application passed six component
contracts and two pipeline contracts, and published its evidence file.
The discovery binding matched and did not grant new authority.

Six negative controls: wrong packet digest; wrong report digest;
mismatched commit despite matching report digest; duplicate candidate;
missing interface review; incorrect final output expectation (15 rather
than the actual 14). All returned exit 1, no stdout, and no rejected
output directory. Original target README unchanged.

Initial new suite run: both applications and first five negatives
passed, but the test harness expected the word "mismatch" for the
final-output rejection. Actual CLI diagnostic was "expected final
output" with actual and expected values. Corrected the assertion;
no executable or production source changes. Reran against the same
binary hash, two applications and six negative controls passed,
exit zero, combined command runtime 31.21 seconds.

Latest observed CI for source revision 16cad82: main CI run 48238181250
passed; 5 successful, 17 running, 10 queued among 32 returned runs.
Not a completed matrix.

Local synthetic discovery identities and explicit fixture review only.
Not upstream provenance, authenticated human approval, public-repository
construction, release installation or clean-machine acceptance. Temporary
fixture outputs cleaned by the harness. No new third-party code trial
or production deployment.
