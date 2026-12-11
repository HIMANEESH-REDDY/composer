# Native C/C++ composition

C and C++ sources are analyzed with pinned upstream Tree-sitter grammars.
The existing capsule mechanism follows quoted local includes when they resolve
to analyzed source files. The polyglot verifier compiles reviewed entrypoints
using GCC C17 or G++ C++17 inside its bounded, offline Docker runtime.
C and C++ share a native runtime family.

Single-file entrypoints remain supported. To compile multiple translation
units, include a reviewed composer-native.txt dependency manifest in the
capsule and use it as the entrypoint. Example (UTF-8, LF line endings):

    main.c
    helper.c
    lib:m

Each unit path is relative to the reconstructed source root. Every listed
unit must be a hash-verified capsule source; seed the relevant functions when
constructing the capsule. Maximum 16 units, 4096 manifest bytes. Duplicate
units, path traversal, arbitrary flags, response files, and unsupported
libraries are refused. lib:m permits only the fixed system math library.
The runner does not execute a build script or fetch dependencies.

Verification commands (set COMPOSER_GCC_IMAGE_ID and COMPOSER_PYTHON_IMAGE_ID
to exact locally available immutable image IDs):

    cargo test -p composer-integration --lib native_manifest_rejects --locked
    cargo test -p composer-integration --lib live_native_multifile_pipeline --locked -- --ignored --nocapture

2026-11-30 evidence: both tests passed. The multi-unit C component linked
sqrt from libm, the multi-unit C++ component called a separately compiled
helper, and the Python component completed the pipeline. All three individual
contracts and the final pipeline contract passed, original target unchanged.
Live test runtime 11.94 seconds, excluding build. The previous single-unit
fixture also passed in 7.12 seconds. These are locally authored fixtures.

Limits: no arbitrary external dependency resolution, mixed C/C++ translation
units inside a single component, generic build-system inference, automatic
ABI or JSON adapter synthesis. .h uses C grammar; C++-specific header analysis
requires a C++ header extension. Existing target regression tests were not
executed by these fixtures. Docker is not a VM security boundary.
