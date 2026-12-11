# Portable capability contract v1

Base: 127a772a8f1a95ca7d734058f23daa382587576b.
The core now exports a versioned CapabilityContract independent of
language, source repository, package manager, ABI, and transport.
The declaration identifies a capability revision, named input/output
fields, recursive data types, optional semantic units, exact capability
dependency revisions, and declarative network/storage/memory/duration
requirements. Runtime declarations are not allocation or permission grants.

Example declaration:

    {
      "schema_version": 1,
      "capability_id": "count-characters",
      "revision": 1,
      "description": "Count characters in text",
      "inputs": [
        {"name":"text","description":"Input text","data_type":{"kind":"text"},"unit":null}
      ],
      "outputs": [
        {"name":"count","description":"Character count",
         "data_type":{"kind":"integer","minimum":0,"maximum":9007199254740991},
         "unit":"characters"}
      ],
      "dependencies": [],
      "runtime": {
        "network":"none",
        "storage":"none",
        "minimum_memory_bytes":null,
        "maximum_duration_ms":null
      }
    }

The integer declaration uses explicit signed 64-bit bounds. JSON transports
must independently qualify exact numeric representation. The schema also
supports boolean, text, bytes, float64, list, record, and nullable values.
Bytes and structured types are declarations only; no wire encoding is
implied. Nested field names and structural budgets are checked. The v1
contract set allows one revision per capability identity and acyclic
dependencies only. Missing dependency revisions, self-dependencies, cycles,
duplicate names, invalid ranges, and unsupported schema versions fail.

ReviewedProcessInterface::from_capability_contract_shape offers an opt-in
projection through the existing scalar shape validator. It rejects bytes,
floats, lists, records, nullability, units, and integer ranges other than
the exact existing safe JSON integer domain. The example above is a valid
portable declaration but intentionally cannot project into that adapter
without a separately qualified range/unit-preserving route. The original
contract must be retained; projection is not dependency resolution,
runtime binding, or behavioral verification.

Actual Windows locked offline qualification:
- cargo test --offline --locked -j 1 -p composer-core --lib:
  25 passed, 0 failed, including 6 new portable-contract tests.
- cargo test --offline --locked -j 1 -p composer-orchestration --lib
  inferred_polyglot_graph:: -- --nocapture: 6 passed, 0 failed,
  1 live Docker-dependent test ignored, including 2 new projection tests.
- Combined exit code 0; enclosing command 106.68 seconds.

New tests exercise serde round-trip, reject undeclared authorization fields
and schema drift, reject invalid ranges and duplicate nested fields,
enforce depth/resource validation, check exact dependency revisions,
reject unresolved/self/duplicate/cyclic dependencies, verify the existing
scalar guard, and reject lossy projections. No existing execution route was
changed to consume the new declaration automatically. No first-party
runtime behavior or third-party construction was performed.

Next gates: value validation with a canonical transport, explicit edge
compatibility and units, requirement extraction into the new schema,
implementation bindings, resource enforcement, and adapter-specific
behavioral qualification. No production readiness claim.

No dependency pin changes or deployment. CI skipped to avoid triggering
additional unapproved upstream trials.

## Post-rebase verification

Concurrent discovery route-budget commit 2c97e3957170f70ac3a9b7c0238bbabc57044459 was preserved. Combined tested tree f7d82b164f8a5c6108ca52da621aa0ad7368e8ac passed locked offline core (25), inferred graph (6) and discovered graph (20) unit tests, 51 total passed, zero failed, 14 ignored, enclosing command 76.43 seconds. This receipt-only amendment does not change compiled source. No runtime construction or deployment.
