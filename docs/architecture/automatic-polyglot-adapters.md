# Automatic native build configuration and JSON adapters

Native components can opt in to entrypoint "composer-native-auto".
No on-disk manifest with that name is required or executed. The verifier
derives a sorted list of same-language translation units from the verified
capsule, using the existing native manifest path and count checks. It
compares original and staged capsule hashes before deriving runtime
arguments. The fixed GCC/G++ driver receives quoted absolute source paths;
filename globbing is disabled. The system math library is always linked.
No arbitrary external libraries, compiler flags, generated build scripts
or automatic repository acquisition are authorized by this mode.

Selection is bounded to the reviewed capsule closure (at most 16 units).
It does not infer the correct subset from a whole repository; incompatible
units and multiple main functions fail compilation. Existing explicit
manifest and single-file modes remain available.

The integration crate also exports compile_json_adapter and JsonAdapterField.
The generator accepts a reviewed scalar field mapping, checks unique source
and target names, and renders a standalone Python stdin/stdout JSON adapter.
It checks exact object shape, duplicate keys, scalar types and interoperable
integer limits. Generated source must be reviewed and incorporated into a
capsule before execution. It cannot infer semantic mappings, transform
arbitrary nested data, synthesize native ABI signatures or authorize
publication itself.

Tests:
    cargo test -p composer-integration --lib adapter_rejects_duplicate_or_unsafe_names --locked
    cargo test -p composer-integration --lib live_native_auto_with_generated_json_adapter --locked -- --ignored --nocapture

The live test uses exact local GCC and Python image IDs supplied through
COMPOSER_GCC_IMAGE_ID and COMPOSER_PYTHON_IMAGE_ID. It independently checks
four component contracts, an end-to-end pipeline and rejection of a
Boolean in an integer field without publication.

## Language-neutral binding preflight (first slice)

Process graph bindings project named JSON output fields into the downstream
input object through the same routine during preflight and runtime. The
preflight rejects missing fields, non-object predecessor outputs and exact
input contradictions between independent component and graph contracts before
runtime launch. Nested JSON values and null are preserved without coercion.
A new input does not imply an inferred semantic contract. This does not
expand runtime support, authorize sources, generate arbitrary adapters or
establish application acceptance.

Regression tests: `cargo test --offline --locked -p composer-integration
--lib polyglot_graph::tests` (live Docker cases remain opt-in).
