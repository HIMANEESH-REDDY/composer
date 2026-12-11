# Discovery-bound reviewed dispatch acceptance

Base b4d332799c55661f026bd3bcb4eab8e02d64e6f5. Added explicit
discovery report binding to the independently reviewed dispatch packet,
a library handoff, and a discovery CLI dispatch mode. Normal discover
and construct behavior is unchanged.

Actual Windows offline locked test command:
    cargo test --offline --locked -j 1 -p composer-orchestration --lib adapter_dispatch::tests -- --include-ignored --nocapture --test-threads=1

Existing pinned runtime images:
- COMPOSER_PYTHON_IMAGE_ID=sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
- COMPOSER_NODE_IMAGE_ID=sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694
- COMPOSER_GCC_IMAGE_ID=sha256:437a49ce4beb5d6dcffe6a1da25b087d1ef6168cef75feeccdc262f82a1e8762

Observed two tests passed, zero failed, zero ignored, 37.34 s test time.
Initial Rust compile took 77 s. The prior C++ process and owned FFI
positive paths and missing-review rejection passed again. The new
discovery-bound Python process was inserted between existing Python
and JavaScript components. Two independent component and pipeline
cases were checked by the shared verifier (totals 14 and -2).
The verified application was published; original README unchanged.

Negative controls before publication: changed report bytes, wrong packet
digest, mismatched source commit with matching report hash, duplicate
candidate identity, and direct-dispatch bypass of a discovery-bound
packet. All were rejected. Fixture report and source metadata are
synthetic, locally authored, and not upstream provenance certification.

Scope: an explicit two-phase reviewed handoff for one Python/JavaScript
process candidate, not automatic public discovery construction or FFI
discovery. Approval is an integrity binding, not authenticated identity.
No third-party code trial, new execution approval, configuration change
or deployment. The previous commit's main CI passed; its full matrix
was incomplete. New CI remains unverified.

CLI type/compile check: cargo check --offline --locked -j 1 -p composer-cli --bin composer-discovered-graph; passed (117 s). The library test invokes the exact handoff API. The standalone CLI executable was not built or executed in this qualification. Overall combined command exit zero (240.01 s).
