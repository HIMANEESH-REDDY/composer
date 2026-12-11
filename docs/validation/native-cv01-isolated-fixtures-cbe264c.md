# Native CV01 isolated first-party worker qualification

Base cbe264c5030de09dbcb1b0cbacb11681e4e346bc.

The existing repository-authored Python and Node reference peers gained a
fixed transform fixture: reverse binary bytes, increment an exact signed
integer and append a language-specific text suffix. The test host captures
binary stdout directly, validates the output contract and independent
expected bytes, then sends the exact captured bytes to the next worker.
Both Python -> Node and Node -> Python pipelines pass without JSON.
This does not modify the production scheduler, receipt ledger or dispatch.

The fixture runner accepts only two fixed cached image IDs and two
repository-owned script paths. Docker 29.10.1 on Windows runs the workers
with no image pulls, no network, no IPC, a read-only filesystem and script
mount, no added capabilities, no-new-privileges, nonroot UID/GID 65534,
512 MiB memory, one CPU, 64 PID and 256 file-descriptor limits. No TTY
or Docker log driver is used. Binary stdin/stdout are supervised using
the existing bounded test supervisor, with 20-second post-spawn deadline,
2 MiB stdout cap and 64 KiB stderr cap. On supervisory failure a bounded
removal of the uniquely named fixture container is attempted. This is
not proof of timeout cleanup under daemon failure or isolation against
host compromise. Resource settings are configured, not stress-qualified.

Pinned image IDs:
- Python sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
- Node sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694

Windows locked offline qualification:
- cargo test --offline --locked -j 1 -p composer-core --test cv01_interop -- native_cv01_isolated --ignored --nocapture --test-threads=1
  2 passed in 16.44 s. Four native transformation executions (2.69 s)
  and four echo executions plus six malformed input rejections (13.75 s).
  Exact i64 arithmetic above the JSON safe integer limit, binary byte
  reversal, Unicode and embedded NUL survived both runtime orders.
  Echo cases include the full nested fixture and maximum valid byte payload.
  Each runtime rejected an unsupported version, oversized declared blob
  and trailing byte, with exit code 2 and no stdout.
- cargo test --offline --locked -j 1 -p composer-core --lib
  57 passed, zero failed. Combined first command sequence exit zero, 35.04 s.
- cargo test --offline --locked -j 1 -p composer-core --test cv01_interop -- --ignored --nocapture --skip native_cv01_isolated
  6 passed, zero failed in 1.71 s; 12 accepted and 24 rejected local
  peer exchanges plus first-party supervisor failure controls.
- 65 tests passed across these commands. No fixture containers remained
  in the name-filtered Docker listing after tests.

The new tests are explicitly opt-in and execute first-party fixtures only.
No native CV01 production adapter, durable receipt binding to these
container outputs, scheduler integration, runtime attestation, complete
dependency closure, resource stress tests or production certification.
No dependency modifications, third-party source execution, or deployment.
Remote CI skipped to avoid additional unapproved upstream trials.
