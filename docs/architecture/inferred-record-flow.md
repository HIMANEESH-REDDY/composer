# Advisory workflow inference

`python scripts/infer_record_flow.py lfm3:1.7b request.json` accepts the requirement, a scalar source schema, reviewed OpenAPI and reviewed field/operation descriptions. It enumerates type-compatible edges and complete ordered workflows, then asks the local model to select a single candidate or abstain. The model does not receive execution records, tests or independent expectations. The output is advisory and must pass the existing `compile_flow` check; it grants no execution or publication authority.

Limits: eight approved operations, four arguments per operation, 24 edges, 32 complete workflows, 4096 search visits, all source fields covered, no duplicate operations. Only sequential scalar source-to-POST mappings are supported. The candidate search fails closed rather than silently truncating. It cannot infer arbitrary DAGs, joins, response-to-request dependencies, branches or rollback. Type compatibility alone is not semantic correctness. The caller must independently check mappings, operation order, responses and persisted state before publication.

## Validation (2026-11-30)

- `python -B tests/test_infer_record_flow.py`: 11 passed.
- `python -B -u tests/test_live_inferred_record_flow.py target/debug/composer-fullstack.exe lfm3:1.7b`: 2/2 passed twice, elapsed 15.15s and 14.72s. Inventory and freight requirements, including an excluded reset operation and same-type mass/fee fields, passed exact independent mapping and order checks, eight HTTP assertions and two independent SQLite row checks in each run. No oracle supplied to the model.
- Compiler executable SHA-256: `687b80c53d7ef88780971b641165166a99f947dcac6057732b8a21a265706ee0`. Used existing verified fullstack compiler; not a new Rust build.
- Earlier Qwen 3.5 0.8B edge-list and verbose complete-workflow approaches: 0/2 each. Rejected invalid or semantically incorrect plans before execution. The final compact representation was tested with LFM3, not rerun on Qwen.

These are two bounded fixtures repeated twice, not general-purpose construction or model-independent reliability.
