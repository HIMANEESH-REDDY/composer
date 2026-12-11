# Composer Core archive integration audit

Baseline: native main 3ce8666; Python archive composer-core (1).zip (31 files).
Archive unit suite: 12 passed. Those fixture/mock tests do not establish live application completion.

| Archive modules | Native counterpart | Decision |
| --- | --- | --- |
| intent, models, planner | orchestration assisted, core architecture | Import advisory discovery JSON into the existing native intent validator and scheduler binding request API. No second planner for execution. |
| discovery | repository acquisition, CLI external discovery, semantic retrieval | Keep native provenance rules; suggestions from the Python catalog are not source pins (latest-release and branch fallback occur). |
| brain inspector, extractor graph/locator/slicer/capsule_builder | intelligence analysis and capsule | Retain native multi-language analyzer; Python symbol-level slicing and import-closure proof still require separate verification. |
| brain reasoner, integrator, synthesizer | orchestration assisted/context/glue, integration glue | Keep typed glue and caller-approved contracts; do not execute unrestricted generated Python. |
| verifier, extractor capsule_verifier | integration verifier, scheduler evidence | Do not treat AST/import checks as behavioral verification. Python isolated mode is not a security sandbox. |
| brain runtime_loop, agent, engine | native scheduler and repair | Do not port host subprocess execution, missing-check success, unsupported-runtime success, repair of generated tests, or failed-output publication. |
| rust_bridge, server, CLI, llm_client | native API/CLI/model adapter | Keep one execution authority. Python bridge is advisory and can accept unavailable validation. |

## Safe first integration

Generate the archive's discovery JSON using its offline/mock configuration, then pass the resulting JSON to the native command:

    composer import-core-plan --blueprint discovery.json --output imported.json

The output retains the source blueprint and hashes the original input, normalizes snake_case capability IDs to native kebab-case, checks dependencies using the native intent validator, compiles the original requirement into the existing architecture, and lists unresolved native binding requests. This is strictly advisory: the imported repository URLs, license claims, revision strings and runtime constraints are not approved or enforced execution bindings. Capability waves are not the native execution DAG. No code is downloaded or run. The original architecture and independently reviewed typed bindings remain required for actual execution. Cross-language behavioral verification, candidate acquisition and full application synthesis are not completed by this bridge.


## Source acquisition (native source engine)

`composer acquire-core-sources --blueprint discovery.json --workspace NEW_DIRECTORY --output sources.json --max-attempts 8`

This command explicitly authorizes read-only source acquisition, not execution of third-party code. It validates the imported capability graph, checks candidate URLs and claimed licenses, processes selected repositories followed by alternatives, and records source-engine evidence. Exact 40-hex commit IDs are fetched and checked against the resulting commit and tree. Floating `latest-release` recommendations are rejected by default; `--allow-default-head` resolves them to the observed default HEAD, not to a release tag. Reuse the recorded commit IDs for immutable replay.

Windows live validation against the actual imported discovery blueprint:
- Strict floating-revision policy: rejected both capabilities without cloning.
- SQLModel: commit `8debceb2d5bf1574b92c0d86199767d5efe7028c`, tree `8d233d4dbc632722a4182fd55b51f0039aa5928e`.
- FastAPI: commit `05e6df7e906c3decba377c37548019973f40bf15`, tree `e3616901c5894311cff2b518ccb6e79dc3a9d232`.
- Reacquisition with exact pins: both commit and tree hashes matched.
- Repository, orchestration, and CLI unit tests: 51 passed, 1 ignored.

The evidence is source-only. Claimed SPDX licenses are not independently reviewed, no native architecture decisions are automatically bound, and no application is verified. Source downloads do not yet have a hard byte or wall-clock quota; Git low-speed timeout and an attempt budget are not equivalent. Source candidate relevance and actual license content require independent checks before integration.

## Assisted composition and bounded repair

The existing compose-assisted command accepts --blueprint discovery.json. Its positional requirement must match the blueprint exactly. The imported, validated capability graph is used for candidate selection without another intent-generation call. Candidate bindings still come from a caller-reviewed catalog or context; imported recommendations alone are not executable bindings.

Assisted execution now dispatches through execute_architecture_with_repair. When the selected typed glue search fails with an exhausted search budget, an alternative from the reviewed catalog may increase that budget once, up to the largest approved value. The target, output, API catalog, pinned archives, and independent contract must be identical. Infrastructure and policy failures do not qualify. No extra repair engine is introduced.

Windows acceptance: 43 regular CLI/orchestration unit tests passed. The live Docker strsim test passed: the initial typed glue candidate failed its independent contract, the approved larger search budget recovered, a dependent repository analysis executed, and the changed-contract alternative was excluded. This is bounded repair and a real application slice, not proof of autonomous end-to-end application synthesis or arbitrary repair across all architecture decisions.
## Pinned source candidates and public discovery repair

The assisted command now supports --blueprint with --source-workspace to derive source-only inspection candidates from exact repository commit pins. No repository path is accepted from the blueprint, and deriving the catalog does not clone or execute source. Candidate availability is not semantic suitability, license review or behavioral evidence. Models may select these candidates but they cannot create bindings or alter their pins.

For public Git discovery, the scheduler accepts at most three reviewed alternative queries with identical owner exclusions, registry policy and result limit. Only an empty result triggers retries; authentication, infrastructure, policy and provenance errors do not. This extends the existing scheduler rather than adding a second execution loop.

Windows validation: 45 regular CLI/orchestration tests passed, 3 ignored by default. Explicit pinned blueprint acceptance generated 60 candidates from two real upstream repositories (FastAPI and SQLModel). The real GitHub discovery repair test passed after two engine executions. Its first run exposed a query-validator mismatch; the query was corrected to the supported syntax. Full application construction and general cross-engine repair remain unverified.