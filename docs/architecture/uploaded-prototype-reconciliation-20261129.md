# Uploaded prototype reconciliation — 2026-11-29

Baseline: e4eb3e6. Inventory reviewed from the three original archives, verified against the local copies by SHA-256. This is a capability-level crosswalk, not a proof of behavioral parity or a line-by-line security audit.

| Archive | SHA-256 | Files |
|---|---|---:|
| composer-orchestrator.zip | c7e76ed07a3b4d40571e947633166eef62328b6290a4829be679d857421ace51 | 16 |
| composer-core.zip | 977b094f7618b13f9cc43cc319b53f77ae8b4fc2f8a1842867ab9ca14300f807 | 15 |
| composer-core (2).zip | 4759609363d7935ac8752443120d21368758ae0c990a73f82c12a3c631658b9d | 23 |

The newer core contains all 15 earlier paths; 12 files are byte-identical, three are updated (package init, CLI, server), eight are new (Brain package and tests). Do not vendor two copies.

## Rust orchestrator archive

| Module | Native owner | Disposition |
|---|---|---|
| plan.rs | core/architecture.rs, orchestration/assisted.rs | Capability planning exists; automatic execution coverage remains incomplete. |
| discover.rs | integration/external_discovery.rs, git_discovery.rs, semantic_retrieval.rs | Reviewed pinned discovery exists; general cross-language search is incomplete. |
| select.rs | orchestration/context.rs, assisted.rs | Typed candidate admission; retain shortlist restrictions. |
| integrate.rs | integration/glue.rs, contract_driven.rs, contract_batch.rs, upstream_recovery.rs | Restricted typed glue and transactional adapters; general file generation is not imported. |
| workspace.rs | integration/verified.rs, reviewed.rs, glue.rs | Bounded staging and independent contract protection; retain native controls. |
| sandbox.rs | integration/verified.rs, polyglot.rs | Existing isolated verification is authoritative; do not introduce another sandbox. |
| manifest.rs | integration/registry_provenance.rs, strict_git.rs, strict_workspace.rs | Strict source closure supersedes basic manifest allowlist. |
| cli_tool.rs | orchestration/executor.rs | Typed dispatch rather than arbitrary subprocess tools. |
| llm.rs | orchestration/assisted.rs | Existing provider and JSON validation. |
| util.rs | integration/verified.rs, external_discovery.rs | Existing bounded process and metadata handling; utility parity not audited. |
| report.rs | orchestration/model.rs, scheduler.rs | Evidence ledger exists; unified user-facing reuse report partial. |
| main.rs, lib.rs, Cargo.toml, README.md | apps/cli, workspace manifest, docs | No second engine or CLI executable needed. |
| tests/live.rs | tests/test_external_discovery_public.py and verifier tests | Existing related coverage; exact parity and live rerun pending. |

## Python core archives

| Module | Native owner | Disposition |
|---|---|---|
| intent.py, models.py | core/specification.rs, architecture.rs; orchestration/assisted.rs, model.rs | Typed intent and architecture, not complete open-ended synthesis. |
| discovery.py | integration/external_discovery.rs, git_discovery.rs, semantic_retrieval.rs | Native source discovery; curated fallback is not evidence of verified reuse. |
| planner.py | core/architecture.rs, orchestration/scheduler.rs | Dependency DAG and execution ledger; retain deterministic ordering. |
| engine.py | orchestration/assisted.rs, scheduler.rs | One execution authority; no Python standalone fallback. |
| llm_client.py | orchestration/assisted.rs | Existing provider abstraction and bounded JSON. |
| synthesizer.py | integration/glue.rs, orchestration/glue.rs, polyglot.rs | Partial: typed expressions and reviewed capsules, not unrestricted file generation. |
| verifier.py | integration/verified.rs, reviewed.rs, polyglot.rs | Syntax and provenance alone are not behavioral proof; native contract verification is required. |
| rust_bridge.py | native apps/cli, apps/api | No bridge required when using Rust directly; do not bypass failed native validation. |
| brain/agent.py | orchestration/assisted.rs, scheduler.rs | Partial orchestration; no duplicate Brain agent. |
| brain/inspector.py | intelligence/analyzer.rs, parser.rs, integration/api_discovery.rs | Static repository and API analysis; signature parity across all languages unverified. |
| brain/reasoner.py | core/architecture.rs, orchestration/context.rs | Partial grounded bindings; general cross-language dataflow synthesis remains missing. |
| brain/integrator.py | intelligence/capsule.rs, integration/polyglot.rs, glue.rs | Partial reviewed capsule reuse and typed glue. |
| brain/runtime_loop.py | core/architecture.rs, integration/upstream_recovery.rs, orchestration/glue.rs | Partial bounded recovery. Do not import host subprocess execution as a security sandbox; non-Python bypass and model-editable tests are not acceptable. |
| cli.py, server.py, __init__.py, __main__.py, brain/__init__.py, pyproject.toml, README.md | apps/cli, apps/api, workspace, docs | Keep one Rust runtime; API feature parity unverified. |
| tests/test_composer_core.py, tests/test_brain.py | native unit and independent contract tests | Test intent mapped; uploaded suites not executed or ported in full. |

## Recovered implementation in this change

Recover local typed expression search in composer-orchestration, exposed by compose-glue-search --context PATH --max-attempts 16. It uses the existing GlueContract, render_glue and verify_glue, not a second runtime, and refuses infrastructure failures instead of treating them as candidate failures. Search is bounded; it is not complete program synthesis. This explicit CLI strategy does not automatically execute arbitrary architecture decisions or replace the model-assisted path.

## Remaining release gates

- Independent application synthesis from an unfamiliar specification, grounded cross-language dataflow, automatic candidate selection and repair replay.
- Live Docker-backed success and rollback tests. Docker daemon was unavailable during this audit.
- Reconcile other dirty worktrees, including the eight Rust merge conflicts; no destructive cleanup of unpublished code.
- Archive code is not copied into a second orchestrator or run on the host. This audit records capability overlap, not full parity or completed security review.
