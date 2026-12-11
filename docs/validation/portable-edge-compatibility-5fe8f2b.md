# Portable capability edge compatibility

Base 5fe8f2be97b71e0eafd3a9fa76936a66dd999741.
CapabilityEdge identifies exact producer and consumer declaration revisions
and requires the consumer to declare the producer dependency. Explicit
one-to-one field mappings cover every consumer input; unused producer
outputs may be projected out. Both contracts are individually validated.
The complete dependency set must still be separately checked for closure
and cycles. This API is deliberately single-producer; no automatic fan-in.

Directional type checking accepts only integer-range containment, identical
scalar types, nonnullable-to-nullable widening, recursively compatible list
items and exact nested record field sets. Declared units must match exactly,
including absence. Matching or absent unit declarations do not establish
semantic equivalence. No implicit coercion, unit conversion, inference, or
transport encoding. Errors use declared paths. Unknown serialized edge
fields, including execution_authorized, are rejected.

Transfer revalidates the declarations, validates the complete producer
output (including unused fields), clones only distinct mapped fields,
and validates the resulting consumer input with the existing bounded value
validator. A structurally compatible mapping can still fail the consumer's
payload/node budget. Revision identifiers are caller-managed; this API
does not authenticate revisions or prove declaration immutability.
It grants no source approval, runtime permissions or behavioral assurance.

Windows locked offline qualification:
- composer-core --lib: 37 passed, 0 failed, seven new edge tests.
- composer-orchestration --lib inferred_polyglot_graph:::
  6 passed, 0 failed, one opt-in live test ignored.
- Combined exit zero; enclosing command 84.18 seconds.
Tests cover explicit renaming, exact i64 preservation, narrowing rejection,
cross-type coercion rejection, nullable widening, nested units/ranges,
mapping completeness and uniqueness, dependency/revision rejection,
both-side value validation and consumer payload limits.

No existing execution route automatically uses this API. Next: bounded
lossless transport codec and independently tested adapter integration;
graph-level multi-producer assembly and resource enforcement remain open.
No new dependency pins, third-party execution, or deployment. Remote CI
skipped to avoid additional unapproved upstream trials.
