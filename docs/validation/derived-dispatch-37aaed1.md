# Discovery-bound generated callable adapter dispatch

Base revision 37aaed13f62c3f8896b975489a9d505686b48f01.
The reviewed packet optionally binds a parent capsule, exact parent
manifest digest, discovered source entrypoint, interface and symbol.
The dispatcher snapshots the parent and deterministically reproduces
the derived capsule, requiring an exact manifest, entrypoint, repository
and commit match before any runtime invocation. Existing verified
snapshot, contract, runtime and independent review gates remain.

Windows offline locked test:
    cargo test --offline --locked -j 1 -p composer-orchestration --lib adapter_dispatch::tests -- --include-ignored --nocapture --test-threads=1
Docker Desktop Linux runc; immutable cached images:
- COMPOSER_PYTHON_IMAGE_ID=sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
- COMPOSER_NODE_IMAGE_ID=sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694
- COMPOSER_GCC_IMAGE_ID=sha256:437a49ce4beb5d6dcffe6a1da25b087d1ef6168cef75feeccdc262f82a1e8762

Initial run: Python derived dispatch and four negative controls passed.
JavaScript fixture failed before drafting at the nonempty seed assertion:
the analyzer did not expose the requested symbol name for the CommonJS
function expression. One test passed, one failed; 48.80 s test duration.
Corrected only fixture seed selection to use the single source file's
symbols for the new unary fixtures, retaining named selection elsewhere.

Corrected full rerun: 2 passed, zero failed, zero ignored; test time
60.90 s; build 51.42 s; overall 120.83 s; exit zero.
Existing process, owned FFI and direct discovery dispatch passed.
Generated Python and JavaScript adapters reproduced and dispatched,
each through two complete pipeline cases. Per language, four negative
controls rejected before publication: changed parent digest, mismatched
derived manifest digest, invalid callable, removed derivation binding.
Parent manifest digests and original target README unchanged.
Existing missing-review, wrong report, source, digest, duplicate and
bypass controls passed again. Git diff check passed.

Previous commit CI snapshot: 21 successful, one failed, four running
among 26 returned workflows. Main CI 48244345960 passed. External
selection run 48244345762 failed batch step one on serde_core =1.0.229
resolution (job 148098983417). No pin changes. New commit CI unverified.

Scope: first-party fixtures and synthetic discovery metadata only.
Standalone CLI not rebuilt or exercised with derived binding in this
qualification. One reviewed unary route per discovered source; not
autonomous repository discovery, named type alias resolution,
authenticated approval, or independently verified public provenance.
No third-party construction trial, production deployment or installer
acceptance. Approval gates unchanged.
