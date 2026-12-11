# Live Docker-confined native ABI orchestration

Tested base: f7e1d55c7d9da2ba5f6fab518953015985521d75.
The only source modification is a new opt-in orchestration regression test.

Docker Desktop initially returned a missing Linux named pipe. Starting the
existing application restored the Linux runc daemon; no Docker settings
were modified. Docker Desktop remains running.

Immutable local images (no pulls):
- Python: sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
- Node: sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694
- Native: sha256:437a49ce4beb5d6dcffe6a1da25b087d1ef6168cef75feeccdc262f82a1e8762

Read-only, network-disabled capability probe of the native image confirmed
gcc, g++, Python 3.13.5, and g++ 14.2.0.

## Actual test executions

Set COMPOSER_PYTHON_IMAGE_ID, COMPOSER_NODE_IMAGE_ID and
COMPOSER_GCC_IMAGE_ID to the exact IDs above.

    cargo test --offline --locked -j 1 -p composer-orchestration --lib native_abi_polyglot::tests::live_owned_native_abi_orchestrated_pipeline -- --ignored --exact --nocapture

- First run: one passed, zero failed, 16.75 seconds.
- Strengthened test rerun: one passed, zero failed, 15.68 seconds.
- Each run: three components, six independently checked component contracts,
  two end-to-end contracts. Python prepares arguments; generated ctypes
  wrapper compiles reviewed local C++ into a shared library, invokes it;
  JavaScript consumes result. Actual outputs: total 14 and -2.
- Verified output published. Original target README unchanged.
- Incorrect return type rejected by compiler static assertion
  "ABI signature mismatch"; rejected output directory absent.
- Rerun explicitly asserts this diagnostic, not merely any error.

    cargo test --offline --locked -j 1 -p composer-integration --lib live_generated_native_abi -- --ignored --nocapture

- Existing native ABI regression: one passed, zero failed, 1.40 seconds.
- Output: "C and Python ABI clients passed"; wrong return signature rejected.
- An initial overly specific filter selected zero tests; corrected above
  and actually executed the test.

CI snapshot for f7e1d55: 18 successful, eight in progress among 26
returned push runs; main CI run 48228657388 succeeded. This does not
establish the full matrix or CI on the new test commit.

## Limits

All new execution used locally authored fixtures and already present
runtime images. No unfamiliar upstream code was executed, no production
deployment or new source authorization was performed. The new test
covers the owned scalar ABI orchestration path, not all vector or
structured ABI variants, automatic adapter selection during discovery,
Windows-native ABI, or hostile-code isolation certification. The Docker
runtime is Linux runc, not an independent security boundary certification.
