# Semantic adapter orchestration

composer-semantic-polyglot accepts a bounded JSON request containing
options (existing PolyglotOptions), edges (SemanticAdapterEdge records),
and python_image (exact local Docker image ID). Each edge specifies the
zero-based preceding component index, reviewed source and target semantic
fields, and independent adapter contract cases. The engine generates the
adapter from declared meaning identities and inserts a generated capsule.
The existing VerifyPolyglot executor runs all component and pipeline
contracts before atomic publication. The temporary generation workspace is
removed after dispatch. This command does not invoke the full architecture
scheduler and does not infer or approve upstream sources.

infer_semantic_fields uses the existing composition model to propose a
bijective mapping from described scalar fields. It validates indices,
types, names and completeness. It returns an advisory draft with no
execution authority or independent proof. The model never receives tests.
Same-type meaning mistakes remain possible and require independent checks.
It does not automatically feed inferred pairs to the execution command.

Native ABI: compile_native_abi emits a fixed-width int64 C-compatible
interface, C++ wrapper and Python ctypes client. The C++ compiler checks
the exact upstream signature; C++ exceptions become status codes.
Pointers other than the output slot, complex types, ownership inference,
overloads and arbitrary ABI discovery are unsupported.

Live ABI fixture passed with independently authored C and Python clients,
including rejection of a wrong return signature, 2.30s test runtime.
The live semantic orchestration fixture passed Python -> generated adapter
-> JavaScript, with rejection of incorrect end-to-end output and no
publication on failure, 13.76s test runtime. These are controlled local
fixtures, not unfamiliar upstream application construction.

Tests (set exact local image IDs via COMPOSER_GCC_IMAGE_ID,
COMPOSER_PYTHON_IMAGE_ID and COMPOSER_NODE_IMAGE_ID where required):
    cargo test -p composer-integration --lib live_generated_native_abi --locked -- --ignored --nocapture
    cargo test -p composer-orchestration --lib live_semantic_adapter_orchestration --locked -- --ignored --nocapture
    cargo test -p composer-orchestration --lib semantic_inference_rejects --locked
