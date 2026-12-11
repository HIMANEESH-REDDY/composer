# Live Docker vector and structured FFI acceptance

Base revision 75c1cc747d3f064286304faca33bec11c5da6c18.
Two new opt-in tests in native_abi_polyglot.rs; production code unchanged.
Windows Docker Desktop Linux runc, immutable pre-existing images:
- Python: sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
- Node: sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694
- Native: sha256:437a49ce4beb5d6dcffe6a1da25b087d1ef6168cef75feeccdc262f82a1e8762

Set COMPOSER_PYTHON_IMAGE_ID, COMPOSER_NODE_IMAGE_ID, COMPOSER_GCC_IMAGE_ID
to these exact IDs. Command:
    cargo test --offline --locked -j 1 -p composer-orchestration --lib ffi_orchestration -- --ignored --nocapture --test-threads=1

Observed: two passed, zero failed, zero ignored, 47.70 seconds test elapsed,
84 seconds initial compilation, 138.71 seconds overall command runtime,
exit zero. Each test uses fresh local fixtures and executes Python input
preparation, generated ctypes C++ shared-library compilation/invocation,
and JavaScript result processing.

Vector: [1.5,-2.5] scaled by 3 -> [4.5,-7.5]; empty vector preserved.
Integer vector elements are rejected by the owned F64-vector interface.
Structured: nested record with Unicode label, nested numeric matrices,
and boolean is transformed; empty matrix preserved. Missing field
is rejected as invalid record. Expected final text uses sorted object
keys in JavaScript to avoid order-dependent string comparison.

Each test checks three components, six component contracts, two
end-to-end contracts, verified output publication, malformed input
rejection, absence of the rejected output directory, and preservation
of the original target README. Total: 12 component and four pipeline
contracts passed; both negative controls passed.

The prior scalar fixture's three same-version trials remain documented
separately. This qualifies three controlled FFI scenarios but not three
repeats of each aggregate scenario, unfamiliar upstream selection,
arbitrary native ABI interoperability, production readiness, or
hostile-code isolation certification. Human review unchanged. No
third-party construction trial, Docker configuration change, or
production deployment. No additional upstream code executed.
