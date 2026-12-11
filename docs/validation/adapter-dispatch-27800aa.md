# Reviewed adapter dispatch acceptance

Base revision 27800aac21d132c3982a75897b89c9ad43c40bc9.
New orchestration library API; existing discovery and native constructors
remain unchanged. No new CLI entry point.

Actual Windows offline locked execution:
    cargo test --offline --locked -j 1 -p composer-orchestration --lib adapter_dispatch::tests -- --include-ignored --nocapture --test-threads=1

Environment:
- COMPOSER_PYTHON_IMAGE_ID=sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
- COMPOSER_NODE_IMAGE_ID=sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694
- COMPOSER_GCC_IMAGE_ID=sha256:437a49ce4beb5d6dcffe6a1da25b087d1ef6168cef75feeccdc262f82a1e8762
- Docker Desktop Linux runc, pre-existing immutable images.

Observed: two passed, zero failed, zero ignored. Test time 33.86 seconds,
initial compilation 65 seconds, command runtime 107.11 seconds, exit zero.
1. Incorrect packet digest rejected before parsing; malformed packet rejected.
2. First-party Python -> C++ -> JavaScript fixture: when both reviewed
   alternatives are eligible, process bridge selected and published. With
   process interface review withheld, owned C++/Python FFI selected and
   published. With both interface reviews withheld, execution blocked and
   no output directory published. Original target README unchanged.
   Each successful application had two cases with final totals 14 and -2.

Fixture provenance strings and approval digests are synthetic and
locally constructed for the test. They are not real upstream approvals
or evidence of unfamiliar discovery. One controlled successful execution
per route, not repeatability. Capsule snapshots and exact packet hashes
are integrity checks, not authenticated human signatures. No automatic
public discovery dispatch, structured ABI dispatch, third-party trial,
production deployment or hostile-code isolation certification. Failure
does not trigger route fallback by design; a separate live post-execution
fallback negative control remains outstanding.

Previous commit CI snapshot: 12 successful, 15 running, one queued
(28 returned); main CI run 48236343658 passed. New commit CI unverified.
