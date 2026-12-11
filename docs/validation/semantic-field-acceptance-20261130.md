# Semantic field acceptance — 2026-11-30

Verified on the Windows development machine using the rebuilt debug CLI
and local Ollama qwen3.5:0.8b.

Commands:
    cargo test -p composer-orchestration --lib semantic_inference::tests --locked --offline --jobs 1
    cargo build -p composer-cli --bin composer-infer-fields --locked --offline --jobs 1
    python -u tests/test_live_semantic_fields.py target/debug/composer-infer-fields.exe qwen3.5:0.8b

Results:
- Targeted regression tests: 2 passed, 0 failed.
- CLI build: passed.
- Warehouse: available -> on_hand, threshold -> reorder_point, sku -> product_code.
- Telemetry: elapsed -> latency_ms, attempts -> tries, success -> ok.
- Incompatible meters/centimeters: refused by deterministic unit gate
  before model inference ("no complete type-and-unit-compatible mapping").
- Acceptance: 3/3, process exit code 0.
- Available physical memory before benchmark: 3009304 KiB.
- Combined queued build and acceptance process runtime: 180.78 seconds.

Earlier acceptance results were 0/3 with unconstrained model-generated
pairs and 2/3 with complete candidate selection before unit filtering.
The final gate uses the same independent cases. The rejection criterion
requires explicit semantic decline or incompatible type/unit candidates;
invalid model output is not counted as a successful rejection.

Scope: two successful model-based mappings plus one deterministic rejection.
The cases are controlled fixtures, not proof of unrestricted unfamiliar API
mapping. Model proposals remain advisory and independently unverified until
behavioral acceptance. Unit recognition is limited to explicit recognized
declarations; arbitrary unit conversion is not supported. The full workspace
regression suite was not run as part of this acceptance.
