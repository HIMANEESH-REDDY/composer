# Inferred typed dependency graphs

The reviewed scalar POST graph runner resolves each argument from an original input or an earlier operation response. Up to eight unique operations execute in supplied topological order. Guards compare a boolean input or unconditional prior response with true or false. Conditional outputs may only be consumed under the identical guard; forward references, cycles, incompatible fields, unknown operations and invalid records fail closed. No arbitrary expressions, external routes, automatic retries, rollback or production authorization. Calls may have partial effects after a runtime failure.

The inference module enumerates complete root-to-consumer or root-to-two-complementary-branch graphs from reviewed operation descriptions and exported response fields, bounded to 32 candidates and 4096 mapping visits. It asks a local Ollama model to select one or abstain. Selection has no execution or publication authority. A separate independent oracle must check semantic mapping, branch direction, responses and persistent state. The graph runner supports larger ordered graphs than the inference module; arbitrary graph inference, nested conditions, loops and general branch joins are not supported.

## Validation (2026-11-30)

- `python -B tests/test_dependency_graph.py`: 10 regression tests passed.
- `python -B -u tests/test_live_inferred_dependency_graph.py target/debug/composer-fullstack.exe lfm3:1.7b`: 2/2 fixtures passed twice (17.14s and 15.80s). Measurement: computed result forwarded into downstream storage, four HTTP assertions. Quality: complementary boolean branches, positive, zero and negative inputs, six HTTP assertions and three skipped calls. Independent SQLite final state checked in both fixtures on both runs. No oracle provided to model.
- Existing fullstack compiler SHA-256 `687b80c53d7ef88780971b641165166a99f947dcac6057732b8a21a265706ee0`; no fresh Rust build. Controlled compiler input, reviewed operation catalog and described exports were supplied by the test. Not unrestricted autonomous application construction.
