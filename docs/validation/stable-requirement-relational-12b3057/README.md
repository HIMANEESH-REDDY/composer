# Opt-in stable source-linked relational planner

Base: 12b30572ee18498ba86b465bb72ef61f04a77f69. Windows, local Ollama Qwen2.5:3b-instruct (model digest 357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b, as inspected before baseline trials).

The experimental CLI uses deterministic sentence spans, source-hash-bound byte-offset IDs, strict keyed JSON decisions, type-restricted capability enums, a model-based coverage audit, and rule synthesis keyed to requirement IDs. It retains the existing default planner, trusted compiler and independent HTTP/SQLite publication verifier. Sentence spans may contain multiple atomic actions; semantic classifications and coverage checks are advisory. IDs are stable for unchanged source, not across arbitrary edits.

Pinned binaries used in this run:
- inference SHA256 e6e8f5a08736c6a7f5abdcf40bd5a66259dc876e70da733ef22b9c116d376c73
- unchanged compiler SHA256 408de72f070a90b55ce239e518896d51be315c3cd640d68d2a560315eb9b7a37

Focused tests: 6 passed, 0 failed, 0 ignored. CLI build 19.33 s; formatting and diff checks passed.

Three frozen workloads, unchanged requirement and oracle bytes. Single inference invocation per workload (with internal bounded repair); 180-second trial timeout. The oracle was supplied only to publish_relational.py, never to the model. No manual architecture, no upstream code execution.

| Workload | Previous staged | Current | Wall seconds |
|---|---|---|---:|
| garden-care | failed at capability matching | failed at architecture/coverage: invalid foreign key; no publication | 41.27 |
| museum-catalog | failed at decomposition | published; 16/16 HTTP checks and final database rows | 34.44 |
| pantry-distribution | failed at capability matching | published; 25/25 HTTP checks and final database rows | 34.56 |

Total: 2/3 published, 41 of 47 planned behavioral cases passed; 6 not executed. All retained publication source hashes and inferred model hashes were checked against the local bundles. Results are regression evidence on previously attempted workloads, not fresh holdout acceptance or independent human certification. No UI browser acceptance, broader cross-language construction, repeated trial reliability or production deployment established. Garden-care still fails closed. Full workspace/remote CI not established by this experiment.

Reproduce on Windows with the checked-in briefs and oracle. Build the experimental inference and existing compiler binaries using cargo build -p composer-cli --bin composer-infer-relational-evidence --bin composer-relational --locked --offline. Run the inference binary with qwen2.5:3b-instruct and an absolute requirement.txt path; save its JSON output, serialize the model field to a separate model.json, then invoke python scripts/publish_relational.py COMPILER MODEL ORACLE ABSOLUTE_NEW_OUTPUT_DIRECTORY. The oracle must never enter the inference invocation. Fresh run results may differ; compare the verifier output, not executable hashes from different builds.

Local runnable bundles retained under stable-acceptance/<workload>/published in the experiment worktree. The repository contains the exact briefs, acceptance oracles, result records, inferred models, source-linked reasoning evidence and publication proofs (not executable binaries).
