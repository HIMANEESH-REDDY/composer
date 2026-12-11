# Retained application acceptance revalidation (2026-12-06)

## Scope and construction status

The catalog trial 3 failed during discovery of the approved word-count component, with 18/24 native-reported component contracts, 0/6 graph cases and no publication. The discovery recovery and replacement executor were already verified in main by the concurrent construction workflow (aa27cbd, 56f5bf4). Commit 7ec92fa records a separate explicit owner authorization for one additional catalog trial. This task does not consume that authorization or duplicate its construction run. No new source acquisition, dependency installation, model inference, construction or publication was performed here.

Instead, validate the existing actual published applications and exercise their retained capsules against fresh behavioral contracts. This work does not change production Rust code, the frozen acceptance runner or any construction/admission gate.

## Read-only artifact audit

The audit reads the actual retained reports and publication directories under the supplied artifact root. Each of the six raw report SHA-256 values matches its retained historical evidence; each fixture and component contract digest matches the current frozen independent fixtures. Each graph request and output is compared with the fixture, including the intermediate input to the second component. Publication, owner-development receipt, exact reviewed source identities, recorded model and native graph evidence are cross-checked; every manifest-listed capsule file is checked for exact size and SHA-256. This is not a full filesystem or cryptographic signature audit.

| Application | Retained successful trials checked | Graph cases | Node outputs | Component contracts | Capsule files |
|---|---:|---:|---:|---:|---:|
| Number-to-words | 2 | 10 | 20 | 12 | 40 |
| Roman parity | 1 | 5 | 10 | 9 | 8 |
| HTML entity decode/escape | 3 | 15 | 30 | 18 | 54 |
| Total | 6 | 30 | 60 | 39 | 102 |

All six audits passed. Four deliberate mutations of an isolated copy of the H12 publication were rejected: modified graph output, modified graph input, modified capsule wrapper bytes, and modified raw report. Original publications were left untouched. Audit exit 0, process runtime 3.42 seconds. Exact local Docker inspection confirmed all seven runtime image identities are present (including untagged images).

## Fresh live behavioral replay

Rebuilt scratch runtime directories from the exact SHA-256-checked manifest-listed source and dependency-manifest files of the existing NW3, RP2 and H12 publications. No source or dependency substitution. Used the exact recorded locally available runtime image IDs and existing wrapper entrypoints. Ran each component in a new Docker container with network disabled, read-only root and input mount, no pull, non-root user, dropped capabilities, no-new-privileges, 64 PID limit, 512 MiB memory, one CPU and bounded temporary storage. Input is supplied via stdin. The first actual node output becomes the second node's actual input, not the expected value. New authored references stay outside executable wrappers. This is a two-node behavioral replay of retained application capsules, not a new native constructor run or independently reviewed release.

| Application | Fresh graph cases passed | Actual node executions passed |
|---|---:|---:|
| Number-to-words | 3/3 | 6/6 |
| Roman parity | 3/3 | 6/6 |
| HTML entity decode/escape | 3/3 | 6/6 |
| Total | 9/9 | 18/18 |

All nine inputs are absent from their corresponding original five-case graph fixtures. Live replay exit 0; whole invocation 25.12 seconds; summed node wall time 23.178 seconds. Raw observations rechecked against separate expected results and actual chained inputs. Python syntax compilation, workspace formatting and diff checks passed. Full Rust workspace tests were not repeated in this evidence-only task, to avoid competing with the separately authorized construction workflow. No production code changes. No independent human source/security certification claimed. The audit and behavioral replay establish fresh evidence for existing artifacts, not another independent construction trial. Number-to-words has two previously successful trials (only one with its updated executor), Roman parity one, and HTML entity decode/escape three; catalog publication remains unverified in this task.

## Reproduction

With the six retained trial directories and exact local runtime images available:
    python tests/run_retained_publication_audit.py <artifact-root> <new-audit-report.json>
    python tests/run_retained_publication_live_replay.py <artifact-root> <new-replay-report.json>

Only execute the replay on the exact previously owner-reviewed retained publications and runtime identities, in the recorded isolation. Do not change historical evidence or use the replay as new construction authorization. The original reports and fixtures are unchanged. Standards/spec review by implementing assistant, not independent certification. Next: record the outcome of the separately authorized catalog trial using unchanged component and graph contracts; retain and verify a published bundle only if it passes.
