# FFI evidence observation and live graph regression

Base bbaaad6ac80ef79ef3ae88e2d66d9e34326e3bbe.

Windows offline locked Cargo results:
- Previously skipped live Python/Node diamond graph regression: 1 passed,
  zero failed, zero ignored, test elapsed 18.58 seconds. The locally authored
  four-component positive graph published successfully; the incorrect
  intermediate oracle was rejected without publication. Original target unchanged.
- Immutable local Python image sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7.
- Immutable local Node image sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694.
- Docker Desktop Linux runtime runc; not hostile-code isolation certification.
- After FFI observer changes: adapter_ filtered integration tests 20 passed,
  zero failed, zero ignored, including three new FFI observation tests.
- composer-select-adapter rebuilt successfully. Fingerprint, policy-only,
  and retained H14 process observation invocations completed with exit zero.
- H14: 14 files and three historical contract cases checked, pinned image
  present; recommendation blocked without fresh independent review.
- tests/check_adapter_ffi_cli.py passed against the newly built executable:
  locally authored capsule, exact fingerprint, three verified files, absent
  runtime/review rejection, and stale signature rejection. No C++ or Python
  fixture code was executed by the observer.

At inspection of base CI: main CI and external gVisor acceptance passed;
five workflows successful, ten running, seventeen queued, zero observed
failures. This snapshot is not the complete CI matrix or the new commit's CI.

The new FFI observer validates a generated ABI draft, not a compiled ABI.
No reviewed C++/Python compiler runtime was qualified in this turn. Unit tests
inject a runtime probe; CLI negative control uses a deliberately absent image.
No upstream authenticity attestation, legal approval, new unfamiliar-source
trial, production deployment, or automatic execution authorization is claimed.
Native Rust import artifact collector, general WASM and API/gRPC execution,
and automatic discovery dispatch are still outstanding.
