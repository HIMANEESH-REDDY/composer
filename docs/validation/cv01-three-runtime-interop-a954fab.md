# CV01 three-runtime subprocess interoperability

Base a954fabc02ec540bc006efded4abc454a9fb5bba.
Repository-authored Python and Node reference peers implement independent
CV01 decode and encode using only the standard libraries. They are test
fixtures, not production execution adapters. Python preserves integers as
int; Node uses BigInt for the integer tag and Number for float64. Both
decode UTF-8 strictly, preserve a leading BOM, distinguish binary data
from text, reject nonfinite floats, and preserve canonical record order.
Peers read at most 2 MiB plus one byte from stdin. Their encoders are
used only on bounded decoded values and a fixed native fixture.

Actual Windows runtime versions: Python 3.11.9, Node v22.23.5.
Commands:
- cargo test --offline --locked -j 1 -p composer-core --test cv01_interop -- --ignored --nocapture
- cargo test --offline --locked -j 1 -p composer-core --lib

Three opt-in integration tests executed and passed (1.38 seconds):
- Eight successful native-encoding and round-trip peer exchanges,
  including Rust -> Python -> Node -> Rust and the reverse peer order.
- Four successful boundary exchanges: maximum valid binary payload
  (1 MiB minus its four-byte field name), and empty wire record.
- Twenty-four rejected peer exchanges: 12 malformed frames sent to
  each peer. Rejection requires exit code 2, no stdout and a generic
  error. The Rust contract decoder also rejects each malformed input.

Native fixtures independently encode the same nested data including
i64 minimum and maximum, 2^53+1, signed zero, a subnormal float,
booleans, null, embedded NUL, non-ASCII Unicode and a leading BOM.
All accepted frames match Rust byte-for-byte. Malformed controls cover
version, tag, truncation, trailing bytes, UTF-8, infinity, excessive
declared blob/list sizes, duplicate/unsorted keys, excessive depth and
oversized complete frame. The full core suite also passed 44 tests,
zero failed. Combined exit zero; enclosing command 16.24 seconds.

The harness runs local first-party subprocesses with piped binary
stdin/stdout; it has no per-child wall-clock timeout or process
isolation guarantee. Peers validate wire format, not capability
declarations; the Rust host validates selected contracts. This is
bounded transport interoperability evidence, not universal behavioral
acceptance. Production adapter integration, authenticated binding,
supervised process deadlines, multi-producer assembly and runtime
resource enforcement remain open. No existing execution route or
dependency pin changed. No third-party execution or deployment.
CI skipped to avoid launching additional unapproved upstream trials.
