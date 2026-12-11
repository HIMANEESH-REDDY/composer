# Portable multi-producer input assembly

Base a66471b2958804ce9a87043875c67281cc6383d8.

CapabilityFanIn binds a consumer revision and two to 32 distinct producer
revisions. Each producer must be a declared dependency of the consumer.
Explicit mappings must supply every consumer input exactly once, using
distinct output fields within each producer. Supplied producer declarations
and results must match the mapping set exactly; no extra, missing, stale
or duplicate producers are accepted. Declaration order is immaterial.
Non-dataflow dependencies may exist; the full dependency graph still
requires separate closure and cycle validation.

The existing directional field compatibility checker is reused for numeric
range containment, types, nested shapes, units and nullability. The
assembler validates every complete producer output, including unmapped
fields, then constructs borrowed references to the projected values.
The full consumer payload and node budget is checked before cloning.
This prevents individually valid producer records from bypassing the
aggregate consumer limits. A rejected assembly returns no input record.
Caller-managed revision identity is not cryptographic authentication
or proof that the supplied result came from the named implementation.

Windows locked offline qualification:
- composer-core --lib: 50 passed, zero failed, six new fan-in tests.
- composer-core --test cv01_interop -- --ignored --nocapture:
  3 passed, zero failed; 12 successful first-party subprocess exchanges
  and 24 malformed exchanges rejected.
- Combined exit zero; enclosing command 16.37 seconds.
- Interoperability tests finished in 1.57 seconds.

New regression coverage includes exact i64 preservation and input
order independence, missing/extra/duplicate/stale producer rejection,
mapping conflicts, dependency and directional type checks, validation
of unused outputs, aggregate byte and node limits, and rejection of
unknown authority fields. No scheduler, external-input merging,
production execution adapter, authenticated contract/result binding,
subprocess deadline enforcement or resource isolation is implemented
by this change. No new dependency pins, third-party execution or
deployment. Remote CI skipped to avoid unapproved upstream trials.
