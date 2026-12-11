# Portable capability value validation

Base ab56d7c317b64c0ae92525ac71ca330adb7947a9.
The core exports ContractValue and CapabilityValueError. CapabilityContract
validates decoded input and output records. Exact scalar types, signed
64-bit integer bounds, finite float64, binary bytes, nested lists/records
and nullable values are supported. Nullability does not make fields optional.
Unexpected and missing fields, coercion and nonfinite numbers fail.
Errors identify declared paths without including unexpected keys or
payload content. Each validation is bounded to 16384 visited type/value
nodes (including nullable wrappers) and 1 MiB counted scalar payload
and field-name bytes. These limits do not bound prior decoding or total
allocation. No wire codec or resource permission is implied.

Windows locked offline qualification:
- composer-core --lib: 30 passed, 0 failed, including five new tests.
- composer-orchestration --lib inferred_polyglot_graph:::
  6 passed, 0 failed, one opt-in live test ignored.
- Combined exit zero, enclosing command 85.49 seconds.
Tests cover precise integer extremes, out-of-range and wrong types,
binary and float boundaries, nested nullability, redacted errors,
aggregate payload/node limits and declaration-first validation.
No new dependencies or runtime execution routes modified.

Next: checked edge compatibility, lossless transport decoding and
execution integration, with separate runtime resource enforcement and
behavioral tests. CI skipped to avoid unapproved upstream trials.
No third-party execution or deployment.

## Post-rebase verification

Concurrent Python tree reuse commit ef4c4f63c6aa86d28f49228a021fd7c287e1cccb preserved. Combined tested tree b2ffa7452e71283b906dff501b8fb1fc0d2fe348 passed locked offline core (30), inferred graph (6) and discovered graph (20) unit tests: 56 passed, zero failed, 14 ignored; enclosing command 94.58 seconds. Receipt-only amendment, compiled source unchanged. No runtime construction or deployment.
