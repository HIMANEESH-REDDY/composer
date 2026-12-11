# Architecture execution scheduler

Composer's architecture planner produces dependency-ordered decisions. The orchestration layer turns those decisions into bounded executions through existing Composer engines without inventing repository paths, test files, credentials, inventories, or runtime images.

## CLI workflow

Generate the application architecture:

```powershell
composer architect "build a browser with an autonomous agent" --output architecture.json
```

Ask Composer what concrete bindings are still required:

```powershell
composer execution-bindings `
  --plan architecture.json `
  --output binding-requests.json
```

Execute the decisions that are both dependency-ready and concretely bound:

```powershell
composer execute-architecture `
  --plan architecture.json `
  --bindings bindings.json `
  --output execution.json
```

An architecture repair JSON or a previous execution ledger can also be supplied as `--plan`. When an execution ledger contains an automatically generated repair, the revised repair plan becomes the next scheduling input.

## Typed bindings

Bindings are JSON records selecting an architecture decision by decision ID, subsystem and/or category, then assigning a typed Composer engine. Arbitrary shell commands are not an execution binding.

Current engine families are:

- **source**: repository inspection, repository analysis, feature recommendation/capsule construction, reviewed discovery;
- **integration**: compatibility planning, safe integration staging, bounded Rust wiring;
- **verifier**: capsule verification, isolated Rust verification, verified polyglot contracts, contract-driven/batch Rust verification, reviewed upstream recovery.

The manifest is bounded to 512 rules. A decision may not have two equally specific matching rules. Verifier bindings must name one exact `decision_id`; broad subsystem/category verifier rules are rejected, and verifier cache keys include that decision ID so evidence for one acceptance claim cannot silently verify another.

## Capability-scoped verification

Being in the verifier family is not sufficient to prove every kind of architecture decision. Each engine declares which decision categories it can establish.

For example, a capsule hash check can verify capsule integrity, but it cannot prove an application's prompt-injection resistance, memory budget, or observability quality. The scheduler rejects such mismatched bindings.

At the current revision:

- boundary/state decisions can use source engines;
- interface decisions can use integration engines;
- failure/recovery, verification and repair decisions have supported verifier engines;
- **security, observability and performance decisions have no admissible verifier engine yet**.

Those decisions remain explicitly unbound rather than being reported as successful.

## Dependency execution

A decision runs only after all of its prerequisites have either executed successfully or been independently verified. A failed prerequisite blocks its downstream graph. A missing binding leaves a ready node in `awaiting_binding`.

A successful source or integration engine produces `executed` evidence. A supported independent verifier produces `verified` evidence.

The run reports two separate completion states:

- `dispatch_complete`: every decision was dispatched successfully or superseded;
- `verification_complete`: dispatch is complete and every verifier-routed decision has independent verified evidence.

Build/staging success therefore cannot be reported as full application verification.

## Evidence and reuse

Each engine result is serialized and SHA-256 hashed. The run-level evidence table stores each unique payload once; decision records reference its digest.

Identical typed bindings are executed once per scheduler run and later decisions reuse the evidence. This reduces repeated repository analysis and expensive verification while preserving the exact evidence identity.

## Failure-driven repair

Real engine failures are converted into bounded architecture failure observations. With automatic repair enabled, Composer immediately feeds them into the architecture repair engine.

The repaired graph:

1. records a diagnosis node;
2. creates a failure-class-specific correction node;
3. creates an independent re-verification node;
4. blocks transitively impacted decisions;
5. rewires direct dependents through the new verification node.

The generated execution ledger can be passed directly into the next scheduler invocation.

## Acceptance evidence

A real local Rust fixture was dispatched through the scheduler:

1. `product-contract-boundary` → repository analysis;
2. `product-contract-contract` → compatibility planning;
3. `product-contract-state` → reused repository-analysis evidence;
4. `product-contract-failure` → Docker-backed isolated Rust verification.

Result:

- 3 decisions executed;
- 1 decision independently verified;
- 3 actual engine executions;
- 1 cached evidence reuse;
- 0 engine failures.

Re-running the same verification against an already-existing verified output triggered a real verifier failure instead of overwriting the artifact. The scheduler classified it, blocked 55 downstream decisions, and generated a `strengthen_verification` repair branch.

## Remaining boundary

The scheduler removes the previous control-plane gap: ready architecture decisions can now be dispatched into real Composer source, integration and verification engines.

It does **not** mean Composer can yet build an arbitrary production application from one sentence without additional evidence. A complete run still requires:

- concrete typed bindings for the target application's repositories, capsules, contract tests, caches and reviewed sources;
- dedicated security verifier engines;
- dedicated observability verifier engines;
- dedicated performance verifier engines;
- application-specific release/packaging/live acceptance evidence where required.

Composer intentionally remains blocked on those missing proof mechanisms rather than converting construction success into a production-readiness claim.
