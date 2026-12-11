# Contextual dependency parser comparison (2026-12-06)

An isolated spaCy 3.8.11 / en_core_web_sm 3.8.0 experiment compared dependency-based actor, first surface predicate, initial conditional clause, and coordination extraction against the unchanged 24-clause TextBlob benchmark plus 12 new authored clauses. This is not semantic acceptance or construction authorization.

## Actual results

| Group | Complete | Actor | Predicate | Condition | Coordination |
|---|---:|---:|---:|---:|---:|
| Original replay | 11/12 | 11/12 | 11/12 | 12/12 | 11/12 |
| Original fresh | 7/12 | 11/12 | 11/12 | 11/12 | 8/12 |
| New cases | 7/12 | 10/12 | 9/12 | 12/12 | 9/12 |
| Total | 25/36 | 32/36 | 31/36 | 35/36 | 28/36 |

Same 24 clauses: complete records improved from 10/24 to 18/24. All 277 source token spans, reference decisions, error lists and aggregate counts were checked against raw outputs. Parser load 0.667 seconds; summed inference 0.269 seconds (single run, not end-to-end latency). The benchmark exited 1. Two verb coordinations were mistaken for objects; six coordination cases were unresolved. The extraction rules and dependency model can both contribute to these failures. No independently adjudicated reference data or runnable constructed app was obtained.

## Isolation and dependency evidence

Acquired the official en_core_web_sm 3.8.0 model wheel (SHA-256 1932429db727d4bff3deed6b34cfc05df17794f4a52eeb26cf8928f7c1a0fb85). All 41 initial wheel identities were checked against published hashes (PyPI release records for dependencies); a second attempt added click 8.3.1 after an actual missing-module failure. The final 42-wheel manifest and hash-locked requirements are retained, not wheel contents. A setuptools startup hook was inspected and removed in the sandbox before inference; vendored metadata was distinguished from top-level wheel metadata. No host package install. Initial memory preflight aborted at 1.56 GiB free; the successful benchmark began at 3.21 GiB free. No other jobs were stopped.

Executed using the existing Python Docker image sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7, network disabled during install/inference, 1200 MiB limit, one CPU, 128 PID limit, non-root user, all capabilities dropped, no-new-privileges, read-only wheel and input mounts, separate scratch output mount. The command was:

    python -m pip install --quiet --disable-pip-version-check --no-cache-dir --no-index --find-links=/wheels --require-hashes --only-binary=:all: --target=/tmp/packages -r /input/requirements.lock
    rm -f /tmp/packages/distutils-precedence.pth
    PYTHONPATH=/tmp/packages python -S /input/run_contextual_dependency_pilot.py /input/baseline.py /output/report.json

Use the exact retained wheel identities and existing baseline script (SHA-256 00980dadfe1aff6374c0843c1c99d610c2c17fd76487ab104babed81fc5aedf6); do not execute without equivalent isolation and reviewed dependency inputs. Hash verification is not vulnerability clearance or full license review. The supplied lock is only for this isolated pilot, not a Composer runtime dependency.

No production Rust code changed. Python compilation and evidence verification passed; Rust workspace tests were not repeated. The parser remains excluded from runtime and construction admission. Next: inspect dependency arcs for the eight coordination failures, correct the extraction rules where evidence permits, and compare on independently labeled data before any integration. The broader construction acceptance gate remains unchanged.
