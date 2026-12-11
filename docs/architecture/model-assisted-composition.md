# Unified model-assisted composition (first slice)

This extends `composer-orchestration`, not a second runtime. The two uploaded prototypes motivated the validated JSON/retry loop, capability DAG, provider abstraction and iterative binding selection. Existing Composer retains all authority over actual source, integration and verifier execution. The advisory capability DAG is distinct from the deterministic execution DAG; it cannot replace scheduler dependencies or mark decisions verified.

## CLI

```powershell
cargo run -p composer-cli -- compose-assisted "build a local task app" --provider ollama --model qwen3.5:0.8b --output intent.json
```

Supported providers: `ollama` (loopback 11434), `openai` (OPENAI_API_KEY), `anthropic` (ANTHROPIC_API_KEY), `gemini` (GEMINI_API_KEY). Set model explicitly. Cloud providers receive the requirement, advisory intent, acceptance criteria, and candidate descriptions; do not include credentials, confidential data, or source in descriptions. There is no implicit cloud fallback. curl must be installed. No credential is put in the command line; the transport uses stdin, fixed URLs, no redirects, timeout, protocol restrictions and bounded output.

To select and execute, supply `--catalog reviewed-candidates.json --execute`. The JSON array contains trusted operator-supplied candidates, for example:

```json
[
  {
    "id": "reviewed-source",
    "decision_id": "product-contract-boundary",
    "description": "Analyze the reviewed source for the task contract",
    "binding": {
      "engine": "analyze_repository",
      "repository": "C:/work/reviewed-source"
    }
  }
]
```

Use `architect` and `execution-bindings` to find valid decision IDs and engine kinds. The model sees IDs, engine kinds and descriptions, not binding payloads or filesystem paths. The CLI defaults to planning only, refuses existing output files, and emits a nonzero result on incomplete requested execution while retaining the ledger. A catalog is trusted input, not an approval bypass: every typed operation must be suitable for the requested acceptance criteria, and normal Composer engine restrictions apply. There is no new arbitrary command or generated-file tool.

## Limits

The implementation ports the provider and intent concepts, and connects selection to existing typed adapter/integration/recovery engines. It does not yet discover and construct all candidate bindings automatically, execute arbitrary LLM-generated glue, or automatically replay a repaired architecture. A missing candidate remains unresolved. No syntax-only verification or mock-success fallback is used. Independent contract tests, pinned inputs, sandboxed verification and actual application acceptance remain necessary. Do not claim complete autonomous application synthesis from this first slice.

## Context-derived candidates

Instead of manually writing complete binding objects, use \`--context trusted-context.json\` (mutually exclusive with \`--catalog\`). A minimal discovery context:

\`\`\`json
{
  "schema_version": 1,
  "sources": [{
    "decision_id": "product-contract-boundary",
    "query": "sqlite persistence",
    "registry_cache": "C:/Users/example/.cargo/registry"
  }],
  "contracts": []
}
\`\`\`

A contract entry specifies the exact eligible architecture decision, query, reviewed inventory, existing target, new output path, target alias, relative independent contract test, Cargo registry and explicit license review. Optional semantic model/reranker, target member and Git cache are supported. Derived bindings enable strict closure and compiler admission; semantic source context is enabled only when a model is supplied. No new output may overlap an existing target or another candidate output. Discovery results do not grant execution permission.

Ollama requests use a JSON schema and disable thinking for bounded local planning. Schema validity is not semantic quality. A successful plan leaves unbound decisions unresolved. The model does not generate executable arbitrary Rust files or independent tests, and the scheduler does not yet replay generated repair plans automatically.

## Discovery-to-contract handoff

A contract context can set \`discovery_decision_id\` to an actual ancestor source decision that uses \`discover_external_rust\`. Both bindings must use the same query, API kind and registry cache. The scheduler obtains the source evidence from its current execution ledger, not a model response or an arbitrary external evidence file. Missing source bindings, mismatched inputs, non-ancestor links, disabled strict closure, and independently configured semantic search are rejected before execution. The source may specify an exact \`function_name\`.

The integration engine uses the discovered package identities to select only APIs from the independently reviewed inventory, retaining reviewed release commits and mandatory archive pins. It does not authorize unknown candidates or substitute unrelated fallback packages. The existing upstream recovery engine generates the typed adapter in an isolated target copy, tries bounded reviewed alternatives, and publishes only on successful independent tests. Successful linked verification records the source decision ID and its evidence hash. A failure records bounded diagnostics and may trigger architecture repair planning; arbitrary LLM-generated glue and autonomous architecture-wide repair replay remain outside this slice.

Docker must be running to prove the isolated adapter/recovery path. A candidate search or a successful Rust build of Composer itself is not evidence that the generated target passed.

## Execution admission

Model-assisted execution refuses catalogs containing in-place Rust wiring,
unverified staging, capsule-only integrity verification or the non-contract
Rust verifier. Contract-driven and upstream-recovery bindings must require
strict dependency provenance and license review; batch bindings must require
license review. Planning remains advisory, and the explicit manual commands
are unchanged. A rejected catalog is not sent to the model. This intentionally
leaves unsupported interface decisions unresolved rather than mutating the
original target or treating integrity as behavioral proof.

## Typed application glue (first slice)

The explicit compose-glue command consumes a trusted GlueOptions JSON context.
The model receives only the requirement and declared API signatures; it
proposes an expression of indexed inputs, approved calls and numeric addition.
The compiler rejects unknown APIs, invalid arity/types, cycles by construction,
oversized expressions and raw source. It appends one public function to the
copied Rust library. The context must refer to an existing standalone Rust
library with reviewed APIs, a pinned registry-only dependency closure, an
unchanged lockfile and an independent contract test. The existing Docker
verifier runs the target tests without networking. Publication is one final
rename; failed attempts leave no published target. Up to three proposals
are tried without transmitting build logs or allowing test/manifests edits.
This is a typed expression subset, not arbitrary application synthesis;
scheduler binding, multi-function glue, richer types, new dependency
integration and cross-language glue remain separate work.
