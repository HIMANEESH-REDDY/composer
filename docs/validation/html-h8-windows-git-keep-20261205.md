# Windows pack keep-file path regression (H8)

H8 failed at approved JavaScript acquisition with a pack keep-file write
error. Reproduced in a separate temp directory on Git 2.56.1.windows.1:
short checkout 137 characters (206-character keep path) passed; deep checkout
194 characters (263-character keep path) failed exit 128 with "Filename too
long"; same deep checkout with process-local core.longpaths=true passed clone,
fetch, detached checkout and exact commit/tree verification. Both successful
isolated probes returned commit 0f03a5e07c889b5543442b22e214e0fb50174ae6 and
tree e637d641318a444ceb772c0544953e4c57ab2a3c. No upstream code executed.

Regression at actual repository acquisition seam:
`cargo test -p composer-repository --locked --offline -j 1 tests::live_deep_windows_checkout_verifies_pinned_revision -- --ignored --exact`.
First invocation accidentally matched no tests (unqualified exact filter);
reran the resulting test executable with fully qualified name. RED exit 101,
1 failed, exact clone keep-file "Filename too long" symptom, 1.42s.
The production change adds Windows-only `-c core.longpaths=true` to
hardened_git_command; global config remains disabled, existing canonical
path identity check, HTTPS transport restriction and exact revision checks
remain unchanged. No system or global Git settings altered.

Formatting and diff checks exit 0. The equivalent command-line probe is
GREEN, but the edited native regression and workspace suite have NOT yet been
rebuilt/rerun; the executable remains the prior H8 build. Another inference
workload became active and available RAM dropped below 0.3 GiB. No unrelated
process terminated. H9 not launched. Required next gate: fresh targeted
live regression GREEN, workspace tests/build, Docker pinned runtime checks,
at least 3 GiB available RAM and idle inference host, then unchanged H9.
No application acceptance or independent production certification claimed.

## Fresh native verification and application evidence

The corrected actual acquisition regression passed 1/1, exit 0, 3.06 s.
The targeted Python authorization/retention/edge/manifest/selection suites
passed 18/18. A fresh run of the retained authored inventory application
passed six new cases, including signed and safe-integer boundaries, with
12 independently checked actual node outputs and two runtime families,
20.219 s, exit 0. Evidence: inventory-edge-replay-20261205.json. This is
not fresh unfamiliar-source construction. The workspace verification was
started with 4.389 GiB available and remains subject to final exit check.
The host later had competing inference and less than 1 GiB free; no H9
launch or unfamiliar-source acceptance is claimed.

Final workspace result: 460 passed, 0 failed, 84 ignored across 46 summaries, exit 0. Native CLI rebuild exit 0 (8.32 s), SHA-256 87714C87C467A01077AB7C9E8E3F27FE605F6C50B5FCABC64944662398D49086. H9 preflight confirmed unchanged owner approval, pinned runtime images, unchanged acceptance fixtures and executable hash, but refused launch at 0.473 GiB available RAM with the existing 3 GiB resource gate intact. No H9 verdict or unfamiliar-source acceptance.
