# Contextual dependency extraction revision (2026-12-06)

The original parser comparison remains intact. This isolated revision uses exactly the previously pinned spaCy 3.8.11 and en_core_web_sm 3.8.0 wheel closure and Docker image. No production Rust code, construction authorization or admission rule changed.

## Red-green and actual model verification

The six-case regression runs the actual pretrained parser. The original extractor failed six of seven field assertions (exit 1). The revised extractor passed all seven. It recognizes positively evidenced verb conjuncts attached to a direct object, checks for a separate actor on a root-level conjunct, and recognizes an initial conditional branch attached to a subject rather than directly to the root. A noun conjunct containing conflicting verbal evidence now abstains instead of claiming object coordination. These are bounded extraction rules, not correction of the pretrained model itself.

| Group | Prior complete | Revised complete |
|---|---:|---:|
| Original replay | 11/12 | 11/12 |
| Original fresh | 7/12 | 10/12 |
| Previous new | 7/12 | 8/12 |
| Unchanged total | 25/36 | 29/36 |
| Newly authored holdout | Not run | 3/8 |
| Revised total | N/A | 32/44 |

On the same 36 cases coordination improved from 28/36 to 31/36, and condition extraction from 35/36 to 36/36. All 36 original parser token/dependency graphs were identical. Across all 44 cases: actor 39/44, predicate 37/44, condition 43/44, coordination 35/44; all 342 token spans and aggregate counts checked against raw outputs. Summed inference 0.284 seconds, load 0.696 seconds; not end-to-end latency. Benchmark exit 1. The eight new cases were not used to tune these rules; assistant-authored references are not independently adjudicated. Five new cases failed. A wrongly parsed nominal root and ambiguous single-word actions remain problematic, and one verb coordination still appears as object coordination. Do not integrate this experimental extractor.

## Dependency screening and isolation

All 42 previously pinned wheel hashes rechecked. OSV exact-version querybatch returned no vulnerability matches for the 41 PyPI package versions. The model wheel and vendored native components were not covered by that check. Archive inventory found license-like filenames in all 42 wheels; metadata and paths are retained, not license text or wheel payloads. No full licensing, source, transitive native, or vulnerability clearance is claimed. No package installed on Windows; network disabled for benchmark execution, non-root sandbox with read-only inputs, all capabilities dropped, 1200 MiB and one CPU limit. Regression preflight 5.39 GiB free; revised benchmark preflight 2.75 GiB free.

Reproduce using the original pinned manifest, wheel cache, lock and Docker isolation described in contextual-dependency-pilot-review-20261206.md. With both parser scripts and regression script available as modules in the sandbox, after hash-locked offline installation and removing the inspected setuptools startup hook, run:
    PYTHONPATH=/tmp/packages python -S /input/run_contextual_dependency_regression.py run_contextual_dependency_pilot
    PYTHONPATH=/tmp/packages python -S /input/run_contextual_dependency_regression.py run_contextual_dependency_revision
    PYTHONPATH=/tmp/packages python -S /input/run_contextual_dependency_revision.py /input/run_linguistic_structure_pilot.py /output/new-report.json

Python syntax compilation and source/evidence checks passed. Rust workspace verification was attempted at preflight and blocked by the 2 GiB free-memory guard (1.87 GiB observed); no workspace test was launched. Standards and spec review performed by implementing assistant, not an independent reviewer. No runnable application constructed. Next: address the parser's residual role ambiguities with evidence-linked abstention and independent human-labelled evaluation, rather than promote this extractor. Construction acceptance gates remain unchanged.
