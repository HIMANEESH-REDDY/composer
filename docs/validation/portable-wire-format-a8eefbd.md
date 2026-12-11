# Portable capability binary frame v1 (CV01)

Base a8eefbd008f9e3f96f173b3f17aa1f49bcc991b1.
The core exposes four contract-bound encode/decode methods for input and
output values. They reuse the portable value validator. The following
binary format is independent of a programming language and has no new
dependency. Each frame contains ASCII CV01 followed by one tagged value.

| Tag (decimal) | Value | Body |
|---|---|---|
| 0 | null | none |
| 1 | false | none |
| 2 | true | none |
| 3 | integer | 8-byte signed two's-complement big endian |
| 4 | float64 | 8-byte IEEE 754 binary64 bits, big endian, finite only |
| 5 | text | u32 byte length, valid UTF-8 |
| 6 | bytes | u32 byte length, uninterpreted bytes |
| 7 | list | u32 item count, that many tagged values |
| 8 | record | u32 field count, then key and tagged value per field |

Every u32 uses big endian byte order. Each record key is a u32 byte
length followed by UTF-8 bytes. Keys must be strictly increasing
lexicographically by UTF-8 bytes; duplicates are rejected. Contract
validation requires the declared ASCII field names. There is no padding,
implicit conversion, or trailing data. Negative zero retains its bit
pattern, signed integer values never pass through floating point, and
binary bytes never pass through text.

Example: a record with field value equal to the minimum signed i64
has this exact frame (hexadecimal):
4356303108000000010000000576616c7565038000000000000000

The caller selects and retains the exact input/output contract; a CV01
frame does not contain a contract ID, revision, signature or authorization.
The codec is an in-memory encoding, not stream framing, IPC, runtime
binding, authentication or permission enforcement.

Limits: 2 MiB complete frame, 1 MiB counted scalar/key payload,
16384 decoded nodes, 32 fields per record, 48 key bytes, eight nested
value levels below the root. Contract validation additionally counts
nullable wrappers. Length and count checks occur before allocation of
their corresponding payloads. The limits do not bound caller-side frame
buffering, total allocator overhead, or runtime memory. Malformed UTF-8,
nonfinite floats, unknown tags/version, truncation, oversized claims,
duplicate/unsorted keys and trailing bytes fail without raw payloads
being printed. Both encoder and decoder validate the selected contract.

Seven new Rust codec tests cover a fixed integer golden vector, i64
extremes and integers beyond the safe JSON range, nested binary/Unicode
values, nulls and signed zero, malformed frames, canonical key ordering,
decoding limits, wrong input/output contracts, and maximal valid payload.
Python/Node implementations and actual cross-process interchange are
not yet qualified. No existing execution route automatically consumes CV01.

No dependency changes, third-party execution, or deployment.
Remote CI is skipped to avoid additional unapproved upstream trials.

## Windows locked offline qualification

- composer-core --lib: 44 passed, zero failed, seven new codec tests.
- composer-orchestration --lib inferred_polyglot_graph::: 6 passed, zero failed, one opt-in live test ignored.
- Combined exit code zero; enclosing command 80.16 seconds.

Concurrent validation-only changes preserved: docs/validation/live-advisory-python-tree-reuse-20261209.json. No compiled source differs from the qualified patch after rebase.
