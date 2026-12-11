# Verified record flow

`execute_flow(plan, openapi, records, adapt, invoke)` connects a bounded batch of scalar records to caller-reviewed POST operations on a generated application. The caller supplies trusted adapter and invocation capabilities; the plan cannot supply executable paths, URLs, code, or permissions.

The plan declares source and adapted scalar field types and ordered operation-to-argument mappings. The compiler checks each mapped argument against a closed scalar OpenAPI request schema and validates the corresponding response shape. All source records and adapter results are validated before any operation is invoked. Unknown operations, duplicate operations, missing arguments, type mismatches, unused adapted fields and unsupported schema constraints are rejected. Limits are eight records, eight operations, sixteen fields per shape, safe integers, and 256 UTF-8 bytes per string.

The returned trace is not independent behavioral evidence. A separate oracle must check operation responses and persistent state before publication. This sequential handoff is not an ACID transaction, durable workflow journal, or automatic retry mechanism; a failed invocation may leave earlier effects committed. Adapter callbacks must be pure, and the trusted caller must enforce the target and execution environment.

Validation commands:

    python -B tests/test_verified_record_flow.py
    python -B tests/test_live_verified_record_flow.py target/debug/composer-fullstack.exe

The live tests use two controlled requirements, fixture mappings, generated loopback HTTP servers, and disposable SQLite databases. Eight HTTP responses and two independent final-state checks pass; invalid late adapter results cause no HTTP calls. This does not establish autonomous workflow inference or unrestricted application construction.
