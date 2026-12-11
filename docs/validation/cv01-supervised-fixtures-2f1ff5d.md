# CV01 direct-child fixture supervision

Base 2f1ff5d93c09046dacce14feaaca6e946d142609.

The first-party CV01 interoperability harness now uses a direct-child
supervisor rather than synchronous stdin followed by wait_with_output.
Concurrent bounded pipe workers service stdin, stdout, and stderr.
The post-spawn deadline covers blocked input, output and child exit.
Input is capped at 2 MiB plus one byte (to permit the existing malformed
frame control), stdout at 2 MiB, and stderr at 64 KiB. Excess output
causes rejection, not truncation and acceptance. On failure, direct-child
termination and bounded reaping are attempted; unsuccessful cleanup
returns a distinct error. Error variants do not contain captured payloads.

Actual Windows locked offline qualification:
- cargo test --offline --locked -j 1 -p composer-core --test cv01_interop
  -- --ignored --nocapture: 6 passed, zero failed, in 1.80 seconds.
- cargo test --offline --locked -j 1 -p composer-core --lib:
  50 passed, zero failed.
- Combined exit zero; enclosing command 19.70 seconds.

Three new opt-in tests cover five controls: blocked stdin and a stalled
direct child (400 ms deadline, observed 431.7685 ms); oversized stdout
(109.4434 ms); oversized stderr (62.2996 ms); full-duplex pipe pressure
(256 KiB written before 1 MiB input is read); and oversized input rejected
before spawning. The existing 12 accepted and 24 rejected peer exchanges
also passed using the new supervisor.

This is test-fixture supervision, not production runtime enforcement.
The timer starts after spawn. Pipe workers may outlive a failed call if
descendants inherit handles; the standard-library supervisor does not
contain or terminate process trees, guarantee cleanup under OS failure,
or impose filesystem, network, CPU or memory isolation. Only trusted
repository-authored direct-child fixtures without descendants were run.
Production execution paths were not changed. Authenticated binding,
scheduler integration and OS-level isolation remain open. No dependency
modifications, discovered third-party execution, or deployment.
Remote CI skipped to avoid additional unapproved upstream trials.
