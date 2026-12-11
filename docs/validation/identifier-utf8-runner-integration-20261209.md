# Identifier-to-UTF-8 isolated acceptance runner

Registered separately from the historical nine-case runner so the existing
authorization-bound runner, fixture files, and exact-packet guard remain
byte-for-byte unchanged.

The new runner reads the previously reviewed case and source identities from
identifier-utf8-dependency-and-fixture-preflight-20261209.json. It builds
3 Python and 7 JavaScript component contracts and 5 graph cases, with expected
outputs at both graph nodes. The existing runner requires at least one nonempty
manifest dependency set; that condition is inappropriate for this exact case.
The new runner instead requires two exact empty runtime closures, exact manifest
hashes, selected source pins, and immutable runtime images. It reuses the
existing independent retained-output audit and cache/authorization helpers.
Unknown capsule files are refused; generated process wrappers are distinguished
from reviewed upstream files. Publication is retained only after the audit.

## Checks performed

On Windows, 20 tests passed (0.367 seconds) after updating the isolated worktree
to 3cab0780d81846623f712370ae91d10be8d60337:
5 new fixture/refusal/proof-shape tests and 15 existing runner, retention,
owner-authorization and static-manifest tests. No upstream code executed.
The mock proof-shape tests are not application acceptance.

## Operator workflow

From the repository root, after building the intended executable and preparing
the external review inputs described in docs/architecture/owner-authorized-development.md:

    python -B tests/run_identifier_utf8_acceptance.py --exe <built-executable> --reviews <review-json> --output <fresh-report-dir> --check-only

The check-only command prints a packet hash binding runner/evidence files,
fixture, exact review bytes, executable, cache digests, source identities,
model identity and fresh output destination. It does not grant authorization.
The owner must review that exact packet and supply the existing attestation
format, with the packet digest in its evidence field. For an authorized trial,
replace --check-only with --owner-authorization <owner-attestation>.
The local model must match the recorded digest before the launch, and the
authorization file is reserved using an exclusive consumed marker.
No retries are implicit.

## Remaining gates

A fresh current constructor executable has not been qualified in this iteration.
No exact owner authorization exists for this packet; the live construction and
success-path retained audit remain untested. The tests establish fixture wiring,
negative controls, and static proof validation, not runtime output correctness.
Full source/security certification, repeatability and production release remain
out of scope. No dependency pins changed, no deployment, and CI skipped.
