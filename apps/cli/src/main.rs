mod auto_external;
mod external_discovery;

use std::{error::Error, fs, net::SocketAddr, path::PathBuf};

use clap::{Parser, Subcommand};
use composer_core::{
    ArchitectureFailureReport, ArchitecturePlan, ArchitectureRepair, ProjectSpec,
    compile_architecture, repair_architecture,
};
use composer_integration::{
    BatchRustOptions, ContractBatchOptions, ContractDrivenOptions, ExternalDiscoveryOptions,
    IntegrationOptions, RustWiringOptions, UpstreamCrateOptions, UpstreamGitOptions,
    UpstreamRecoveryCandidate, UpstreamRecoveryOptions, VerifiedRustOptions, apply_integration,
    compose_contract_batch, compose_contract_behavioral, compose_contract_driven,
    compose_verified_rust, compose_verified_rust_batch, discover_external_rust,
    discover_rust_api_contracts, plan_integration, recover_upstream_crate, verify_capsule,
    verify_upstream_crate, verify_upstream_git, verify_upstream_git_candidates, wire_rust_module,
};
use composer_intelligence::{
    CapsuleOptions, analyze_repository, create_feature_capsule, recommend_feature_seeds,
};
use composer_orchestration::{
    BindingManifest, ExecutionOutcome, SchedulerOptions, binding_requests,
    execute_architecture_with_repair,
};

#[derive(Debug, Parser)]
#[command(
    name = "composer",
    version,
    about = "Autonomous software composition toolkit"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Validate a JSON project specification before starting a composition run.
    ValidateSpec {
        /// Path to a project specification JSON file.
        path: PathBuf,
    },
    /// Import a Python Composer Core discovery blueprint as advisory native planning data.
    ImportCorePlan {
        #[arg(long)]
        blueprint: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Acquire recommended public repositories without executing their code.
    AcquireCoreSources {
        #[arg(long)]
        blueprint: PathBuf,
        #[arg(long)]
        workspace: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t = 8)]
        max_attempts: usize,
        /// Resolve latest-release placeholders to observed default HEAD, not a release tag.
        #[arg(long)]
        allow_default_head: bool,
    },
    /// Model-assisted intent and typed binding selection using the existing scheduler.
    ComposeAssisted {
        requirement: String,
        /// Reuse an imported Core discovery blueprint; its requirement must match.
        #[arg(long)]
        blueprint: Option<PathBuf>,
        /// Derive source-only candidates from exact repository pins in the blueprint.
        #[arg(long, requires = "blueprint")]
        source_workspace: Option<PathBuf>,
        /// Explicit model provider; no automatic fallback.
        #[arg(long, value_parser = ["openai", "anthropic", "gemini", "ollama"])]
        provider: String,
        #[arg(long)]
        model: String,
        /// Trusted JSON array of candidate bindings (optional for advisory planning).
        #[arg(long)]
        catalog: Option<PathBuf>,
        /// Derive typed candidates from trusted source and contract inputs.
        #[arg(long, conflicts_with = "catalog")]
        context: Option<PathBuf>,
        /// New JSON result file. Existing paths are refused.
        #[arg(long)]
        output: PathBuf,
        /// Dispatch selected trusted bindings through the existing scheduler.
        #[arg(long)]
        execute: bool,
    },
    /// Translate natural-language scalar-state application requirements into a typed draft.
    DraftInferredFullstack {
        requirement: String,
        #[arg(long, value_parser = ["openai", "anthropic", "gemini", "ollama"])]
        provider: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        initial: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Infer a new capability graph and select trusted bindings in one model-assisted workflow.
    ComposeInferred {
        requirement: String,
        #[arg(long, value_parser = ["openai", "anthropic", "gemini", "ollama"])]
        provider: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        catalog: Option<PathBuf>,
        #[arg(long, conflicts_with = "catalog")]
        context: Option<PathBuf>,
        /// Opt in to sending model-generated search terms to public repository search.
        #[arg(long)]
        discover_public: bool,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        execute: bool,
        /// Local advisory history; all verification still executes afresh.
        #[arg(long, requires = "execute")]
        engineering_memory: Option<PathBuf>,
    },
    /// Draft typed behavioral examples from a requirement. No execution or independent verification.
    DraftBehavioralContract {
        requirement: String,
        #[arg(long)]
        signature: String,
        #[arg(long)]
        target_crate: String,
        #[arg(long, value_parser = ["openai", "anthropic", "gemini", "ollama"])]
        provider: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Extract a bounded specification and evaluate it against withheld caller evidence.
    ExtractReferenceSpec {
        /// Select from bounded nested expressions and guarded state updates.
        #[arg(long, conflicts_with = "typed_catalog")]
        composed_catalog: bool,
        /// Extend the bounded catalog to three-operation chains; calibration required.
        #[arg(long, requires_all = ["composed_catalog", "selection_evidence"])]
        deep_catalog: bool,
        /// Separate selection examples; disjoint from final acceptance observations.
        #[arg(long, requires = "composed_catalog")]
        selection_evidence: Option<PathBuf>,
        /// Select from exact-type primitive expressions rather than generating a tree.
        #[arg(long)]
        typed_catalog: bool,
        #[arg(long)]
        evidence: PathBuf,
        #[arg(long, value_parser = ["openai", "anthropic", "gemini", "ollama"])]
        provider: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Infer an advisory logical layout and optionally check named caller evidence.
    InferApplicationLayout {
        /// Infer schema from separate calibration observations, not acceptance.
        #[arg(long, requires = "evidence", conflicts_with = "staged")]
        calibrated_schema: bool,
        #[arg(long)]
        staged: bool,
        requirement: String,
        #[arg(long)]
        evidence: Option<PathBuf>,
        #[arg(long, value_parser = ["openai", "anthropic", "gemini", "ollama"])]
        provider: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Select typed application effects from natural language against withheld acceptance.
    ExtractApplicationModel {
        #[arg(long)]
        evidence: PathBuf,
        #[arg(long, value_parser = ["openai", "anthropic", "gemini", "ollama"])]
        provider: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Draft executable Python components from controlled requirements; no execution.
    DraftApplicationSources {
        #[arg(long)]
        requirement: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Compile controlled written requirements with no calibration or model calls.
    CompileApplicationRequirement {
        #[arg(long)]
        requirement: PathBuf,
        #[arg(long)]
        evidence: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Compile an advisory application trace contract from a caller-owned typed model.
    DeriveApplicationContract {
        #[arg(long)]
        reference: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Derive and check contract examples against a caller-supplied reference expression.
    DeriveReferenceContract {
        #[arg(long)]
        reference: PathBuf,
        #[arg(long)]
        draft: Option<PathBuf>,
        #[arg(long)]
        output: PathBuf,
    },
    /// Search typed glue expressions and verify without any model provider.
    ComposeGlueSearch {
        /// Trusted GlueOptions JSON with reviewed APIs, immutable contract and archive pins.
        #[arg(long)]
        context: PathBuf,
        /// Maximum isolated verification attempts (1-16).
        #[arg(long, default_value_t = 16)]
        max_attempts: usize,
    },
    /// Generate and verify typed glue over reviewed, pinned Rust APIs.
    ComposeGlue {
        requirement: String,
        #[arg(long, value_parser = ["openai", "anthropic", "gemini", "ollama"])]
        provider: String,
        #[arg(long)]
        model: String,
        /// Trusted GlueOptions JSON: target, new output, archive pins, contract and API catalog.
        #[arg(long)]
        context: PathBuf,
    },
    /// Expand a high-level application requirement into a dependency-ordered architecture DAG.
    Architect {
        /// High-level application requirement, for example: "build a browser with an autonomous agent".
        requirement: String,
        /// Optional model-inferred domain capabilities; no calibration examples.
        #[arg(long, requires = "model", value_parser = ["openai", "anthropic", "gemini", "ollama"])]
        provider: Option<String>,
        #[arg(long, requires = "provider")]
        model: Option<String>,
        /// New JSON architecture plan. Existing files are never overwritten.
        #[arg(long)]
        output: PathBuf,
    },
    /// Replan an architecture after recorded implementation, verification or runtime failures.
    RepairArchitecture {
        /// Architecture JSON previously produced by `composer architect`.
        #[arg(long)]
        plan: PathBuf,
        /// JSON failure report containing failed decision IDs, classes and evidence.
        #[arg(long)]
        failures: PathBuf,
        /// Optional model provider for bounded advisory architecture regeneration.
        #[arg(long, requires = "model")]
        provider: Option<String>,
        /// Explicit model for regeneration (no automatic fallback).
        #[arg(long, requires = "provider")]
        model: Option<String>,
        /// New JSON repair result. Existing files are never overwritten.
        #[arg(long)]
        output: PathBuf,
    },
    /// List architecture decisions that still need typed source/integration/verifier bindings.
    ExecutionBindings {
        /// Architecture JSON, repair JSON, or prior execution ledger.
        #[arg(long)]
        plan: PathBuf,
        /// Optional existing binding manifest; omitted means no bindings yet.
        #[arg(long)]
        bindings: Option<PathBuf>,
        /// New JSON request list. Existing files are never overwritten.
        #[arg(long)]
        output: PathBuf,
    },
    /// Execute ready architecture decisions through typed Composer engine bindings.
    ExecuteArchitecture {
        /// Architecture JSON, repair JSON, or prior execution ledger.
        #[arg(long)]
        plan: PathBuf,
        /// Typed binding manifest. Arbitrary shell commands are not accepted.
        #[arg(long)]
        bindings: PathBuf,
        /// New execution ledger. Existing files are never overwritten.
        #[arg(long)]
        output: PathBuf,
        /// Optional reviewed repair alternatives JSON, keyed by decision ID.
        #[arg(long)]
        repair_bindings: Option<PathBuf>,
        /// Opt in to one model-assisted regeneration after up to four reviewed verifier failures.
        #[arg(long, requires = "regenerate_model", conflicts_with = "no_auto_repair")]
        regenerate_provider: Option<String>,
        #[arg(long, requires = "regenerate_provider")]
        regenerate_model: Option<String>,
        /// Disable automatic architecture repair generation when an engine fails.
        #[arg(long)]
        no_auto_repair: bool,
        /// Local advisory repair history; never reuses verification evidence.
        #[arg(long, conflicts_with = "regenerate_provider")]
        engineering_memory: Option<PathBuf>,
        /// Derive bounded public-source fallback queries; never auto-approve sources.
        #[arg(long, conflicts_with_all = ["no_auto_repair", "regenerate_provider"])]
        discover_replacements: bool,
        /// Bound the number of real engine invocations in this scheduler run.
        #[arg(long, default_value_t = 512)]
        max_engine_executions: usize,
    },
    /// Atomically publish reviewed Rust and cross-language pipeline outputs.
    ExecuteAtomicArchitecture {
        #[arg(long)]
        plan: PathBuf,
        #[arg(long)]
        bindings: PathBuf,
        /// Independent JSON process pipeline contract covering every polyglot group.
        #[arg(long)]
        application_contract: Option<PathBuf>,
        /// New absolute bundle directory; its parent must already exist.
        #[arg(long)]
        application_root: PathBuf,
        /// Separate execution result file (must not exist).
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t = 512)]
        max_engine_executions: usize,
    },
    /// Clone and inspect a public GitHub repository without running its code.
    Inspect {
        /// HTTPS URL of a public GitHub repository.
        repository_url: String,
        /// Parent directory for isolated repository checkouts.
        #[arg(long, default_value = ".composer/sources")]
        workspace: PathBuf,
    },
    /// Parse repository source and emit the symbol/import dependency graph.
    Analyze {
        /// Path to a previously acquired or local Git repository.
        repository: PathBuf,
        /// Optional destination for the full machine-readable graph.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Rank likely implementation symbols for a requested capability.
    Recommend {
        /// Path to an analyzed source repository.
        repository: PathBuf,
        /// Stable capability identifier, e.g. authentication.
        #[arg(long)]
        capability_id: String,
        /// Human-readable capability requirement.
        #[arg(long)]
        description: String,
        /// Maximum number of ranked seed candidates.
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Build a Feature Capsule from selected symbol seeds and static dependencies.
    Capsule {
        /// Path to an analyzed source repository.
        repository: PathBuf,
        /// Stable capability identifier, e.g. authentication.
        #[arg(long)]
        capability_id: String,
        /// Human-readable capability requirement.
        #[arg(long)]
        description: String,
        /// One or more symbol IDs selected from an analysis/recommendation result.
        #[arg(long = "seed-symbol", required = true)]
        seed_symbols: Vec<String>,
        /// New output directory; existing directories are never overwritten.
        #[arg(long)]
        output: PathBuf,
    },
    /// Independently verify every file in a Feature Capsule against its manifest.
    VerifyCapsule {
        /// Path to a Feature Capsule directory.
        capsule: PathBuf,
    },
    /// Compare a verified Feature Capsule with a target repository.
    Compatibility {
        /// Path to a Feature Capsule directory.
        capsule: PathBuf,
        /// Target application repository.
        target: PathBuf,
        /// Optional path for the compatibility plan JSON.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Suggest Rust API mappings for explicit, unfinished public target functions.
    /// Read-only: suggestions require separate review and compiler verification.
    SuggestRustApi {
        /// Verified Feature Capsule directory.
        capsule: PathBuf,
        /// Target standalone library root with src/lib.rs containing todo!() stubs.
        target: PathBuf,
        /// Optional path to save machine-readable JSON recommendations.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Discover externally maintained crates through Cargo's existing registry search.
    /// Read-only suggestions; never treated as reviewed or verified integrations.
    DiscoverExternalCrates {
        /// Keywords describing the desired capability (quote multiword queries).
        capability: String,
        /// Maximum number of external crate candidates to return (1-20).
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Automatically choose a uniquely reviewed external package and verify its integration.
    /// Unknown or ambiguous capabilities are refused rather than reimplemented.
    ComposeExternalRust {
        /// Approved capability name, e.g. "jaro string similarity".
        capability: String,
        /// JSON catalog of independently reviewed third-party source records.
        #[arg(long)]
        catalog: PathBuf,
        /// Original standalone Cargo target, never modified.
        target: PathBuf,
        /// New output directory created only after isolated tests pass.
        #[arg(long)]
        output: PathBuf,
        /// Target-visible name for the existing upstream public function.
        #[arg(long)]
        target_alias: String,
        /// Reviewed target API, e.g. transliterate(String)->String.
        #[arg(long)]
        target_signature: Option<String>,
        /// Existing independent target-owned behavior tests.
        #[arg(long)]
        contract_test: PathBuf,
        /// Pre-provisioned read-only Cargo registry for offline execution.
        #[arg(long)]
        registry_cache: PathBuf,
        /// Exclude upstream repositories owned by this user/organization.
        #[arg(long = "exclude-owner")]
        excluded_owners: Vec<String>,
        /// Assert independent source and license review; not legal clearance.
        #[arg(long)]
        license_reviewed: bool,
    },
    /// Discover live Rust APIs and select a reviewed implementation using independent target tests.
    ComposeDiscoveredRust {
        /// Offline exact-type reviewed pool; select only by independent contracts.
        #[arg(long, conflicts_with = "semantic_model", requires = "target_signature")]
        behavioral_only: bool,
        /// Local safetensors encoder directory or pinned NightJar INT8 ONNX file; no downloads.
        #[arg(long)]
        semantic_model: Option<PathBuf>,
        /// Optional local single-logit cross-encoder directory.
        #[arg(long, requires = "semantic_model")]
        semantic_reranker: Option<PathBuf>,
        /// Include bounded implementation and same-file helper context.
        #[arg(long, requires = "semantic_model")]
        semantic_source_context: bool,
        /// Compile reviewed candidates in isolation before semantic ranking (strict closure required).
        #[arg(long, requires = "semantic_model")]
        semantic_compiler_filter: bool,
        /// Treat query as a component requirement and infer a search query using a local Ollama model.
        #[arg(long, requires_all = ["semantic_compiler_filter", "license_reviewed"])]
        infer_query_model: Option<String>,
        query: String,
        target: PathBuf,
        #[arg(long)]
        inventory: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        target_alias: String,
        #[arg(long)]
        target_signature: Option<String>,
        #[arg(long)]
        contract_test: PathBuf,
        #[arg(long)]
        registry_cache: PathBuf,
        #[arg(long = "exclude-owner")]
        excluded_owners: Vec<String>,
        #[arg(long, default_value = "scalar", value_parser = ["scalar", "generic", "macro", "trait"])]
        api_kind: String,
        #[arg(long)]
        no_default_features: bool,
        #[arg(long)]
        license_reviewed: bool,
    },
    /// Atomically compose reviewed upstream capabilities with complete registry lock checks.
    ComposeDiscoveredBatch {
        target: PathBuf,
        #[arg(long)]
        semantic_model: Option<PathBuf>,
        #[arg(long, requires = "semantic_model")]
        semantic_reranker: Option<PathBuf>,
        #[arg(long, requires = "semantic_model")]
        semantic_source_context: bool,
        #[arg(long)]
        target_member: Option<String>,
        #[arg(long)]
        git_cache: Option<PathBuf>,
        #[arg(long)]
        plan: PathBuf,
        #[arg(long)]
        inventory: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        registry_cache: PathBuf,
        #[arg(long = "exclude-owner")]
        excluded_owners: Vec<String>,
        #[arg(long)]
        license_reviewed: bool,
    },
    /// Stage a verified Feature Capsule into a new target-local namespace.
    Integrate {
        /// Path to a Feature Capsule directory.
        capsule: PathBuf,
        /// Target application repository.
        target: PathBuf,
        /// New path inside the target repository; defaults to .composer/integrations/<capability-id>.
        #[arg(long)]
        destination: Option<PathBuf>,
    },
    /// Opt-in source wiring for a single reviewed, standalone Rust module.
    WireRust {
        /// Verified Feature Capsule path.
        capsule: PathBuf,
        /// Target Rust crate root (must contain src/lib.rs or src/main.rs).
        target: PathBuf,
        /// Assert independent license and source review; does not certify safety.
        #[arg(long)]
        license_reviewed: bool,
    },
    /// Resolve direct Rust dependencies and verify wired code with offline Docker Cargo tests.
    VerifyRust {
        /// Verified Feature Capsule directory.
        capsule: PathBuf,
        /// Original target Rust application; never modified.
        target: PathBuf,
        /// New output directory for successfully verified source and lockfile.
        #[arg(long)]
        output: PathBuf,
        /// Assert independent license and source review; not legal clearance.
        #[arg(long)]
        license_reviewed: bool,
        /// Read-only Cargo registry cache to use for offline dependency solving.
        #[arg(long)]
        registry_cache: Option<PathBuf>,
        /// Repeat source::public_item=target_api_name for compiler-verified aliases.
        #[arg(long = "api-alias")]
        api_aliases: Vec<String>,
        /// Repeat source::fn=target_fn(u16)->u64; only infallible Into wrappers.
        #[arg(long = "api-signature")]
        api_signatures: Vec<String>,
        /// Exact suggestion manually reviewed from suggest-rust-api output.
        #[arg(long = "reviewed-api-rule")]
        reviewed_api_rule: Option<String>,
        /// Pre-existing independent test that calls the target stub.
        #[arg(long = "contract-test")]
        contract_test: Option<PathBuf>,
    },
    /// Reuse a published crate from an independently reviewed public Rust repository.
    /// Cargo resolves exact registry artifacts; Composer never regenerates upstream source.
    VerifyExternalRustCrate {
        /// Original standalone Cargo library; never modified.
        target: PathBuf,
        /// New output directory, published only after isolated offline tests pass.
        #[arg(long)]
        output: PathBuf,
        /// Published crates.io package name.
        #[arg(long)]
        package: String,
        /// Exact published version (not a semver range).
        #[arg(long)]
        version: String,
        /// Existing upstream public function or reviewed exported macro to re-export.
        #[arg(long)]
        public_symbol: String,
        /// Target-visible API name referenced by the contract test.
        #[arg(long)]
        target_alias: String,
        /// Disable default features of the new upstream dependency, not the target.
        #[arg(long)]
        no_default_features: bool,
        /// Require an independent assertion directly invoking the imported macro.
        #[arg(long)]
        macro_contract: bool,
        /// Reviewed target-owned API, e.g. ported(String)->String; only bounded String borrowing.
        #[arg(long)]
        target_signature: Option<String>,
        /// Existing independent target-owned tests/<name>.rs contract.
        #[arg(long)]
        contract_test: PathBuf,
        /// Pre-provisioned Cargo registry; mounted read-only inside Docker.
        #[arg(long)]
        registry_cache: PathBuf,
        /// Human-reviewed public upstream GitHub repository URL (provenance claim).
        #[arg(long)]
        upstream_repository: String,
        /// Human-reviewed 40-character commit SHA (not proven to match crate artifact).
        #[arg(long)]
        upstream_commit: String,
        /// Confirm independent license/source review; not legal clearance.
        #[arg(long)]
        license_reviewed: bool,
    },
    /// Reuse an exact pinned Git commit from an existing public Rust repository.
    /// Executes only in Composer's offline Docker verifier; no source regeneration.
    VerifyExternalGitRust {
        /// Original standalone target Cargo library (never modified).
        target: PathBuf,
        /// New output directory, published only after tests pass.
        #[arg(long)]
        output: PathBuf,
        /// Independently reviewed clean Git source checkout.
        #[arg(long)]
        upstream_checkout: PathBuf,
        /// Canonical public GitHub HTTPS repository URL.
        #[arg(long)]
        upstream_repository: String,
        /// Exact reviewed 40-digit Git commit (not branch/tag).
        #[arg(long)]
        upstream_commit: String,
        /// Upstream Cargo package name.
        #[arg(long)]
        package: String,
        /// First reviewed source function. If --alternative-public-symbol is
        /// present, test all reviewed alternatives and publish only one winner.
        #[arg(long)]
        public_symbol: String,
        /// Additional reviewed source functions (1-4) with the same target-owned
        /// contract. Each runs through the existing compiler/Docker verifier.
        #[arg(long = "alternative-public-symbol")]
        alternative_public_symbols: Vec<String>,
        /// Target API name called by independent tests.
        #[arg(long)]
        target_alias: String,
        /// Optional reviewed target API, e.g. transliterate(String)->String.
        #[arg(long)]
        target_signature: Option<String>,
        /// Infer bounded concrete argument/return types from a pinned public Rust function.
        /// Existing flag is retained; --infer-typed-signature is a clearer alias.
        /// Requires independent source/license review and behavioral tests.
        #[arg(
            long,
            visible_alias = "infer-typed-signature",
            conflicts_with = "target_signature"
        )]
        infer_owned_string_signature: bool,
        /// Existing tests/<name>.rs independently authored contract.
        #[arg(long)]
        contract_test: PathBuf,
        /// Pre-provisioned local Cargo registry directory.
        #[arg(long)]
        registry_cache: PathBuf,
        /// Pre-provisioned local Cargo git/ directory only.
        #[arg(long)]
        git_cache: PathBuf,
        /// Assert independent license/source review; not legal clearance.
        #[arg(long)]
        license_reviewed: bool,
        /// Optional exact trusted OpenPGP signer fingerprint. Reject unsigned
        /// or untrusted commits, using the existing git verify-commit command.
        #[arg(long)]
        require_upstream_signer_fingerprint: Option<String>,
        /// Explicitly run library + integration tests, excluding external
        /// benchmarks and binary targets. Full all-targets remains default.
        #[arg(long)]
        contract_focused: bool,
        /// Explicitly add a Cargo library facade to a genuine binary-only target.
        #[arg(long)]
        allow_binary_library_adapter: bool,
        /// Explicit member subdirectory under a virtual Cargo workspace.
        #[arg(long, conflicts_with = "allow_binary_library_adapter")]
        target_member_dir: Option<String>,
    },
    /// Discover independent existing Rust capabilities via Cargo search/info
    /// and Composer's existing Rust analyzer. Read-only, no upstream code execution.
    DiscoverPublicGit {
        /// Only return candidates whose package names are absent from the public index.
        #[arg(long)]
        registry_absent_only: bool,
        query: String,
        #[arg(long, default_value_t = 3)]
        limit: usize,
        #[arg(long = "exclude-owner")]
        exclude_owners: Vec<String>,
    },
    /// Discover public registry Rust APIs using Cargo metadata.
    DiscoverExternalRust {
        /// Public capability query, e.g. jaro or levenshtein.
        query: String,
        /// Optional exact upstream function name. Omit for query-ranked scalar API suggestions.
        #[arg(long)]
        function: Option<String>,
        /// Static discovery mode; generic and macro APIs require reviewed compiler tests.
        #[arg(long, default_value = "scalar", value_parser = ["scalar", "generic", "macro"])]
        api_kind: String,
        /// Pre-existing Cargo registry directory, e.g. ~/.cargo/registry.
        #[arg(long)]
        registry_cache: PathBuf,
        /// Exclude this GitHub owner (repeatable; include your own account).
        #[arg(long = "exclude-owner")]
        exclude_owners: Vec<String>,
        /// Maximum external candidates to inspect and suggest (1-5).
        #[arg(long, default_value_t = 5)]
        limit: usize,
        /// New candidate JSON path compatible with recover-external-rust-crate.
        #[arg(long)]
        output: PathBuf,
    },
    /// Try 1-5 reviewed external package candidates in preference order.
    /// Resolves cached semver versions, falls back after incorrect behavior,
    /// and isolates existing dependency conflicts under Cargo aliases.
    RecoverExternalRustCrate {
        /// Original target Cargo project. Never modified.
        target: PathBuf,
        /// New verified output directory.
        #[arg(long)]
        output: PathBuf,
        /// JSON array of reviewed external package candidates.
        #[arg(long)]
        candidates_json: PathBuf,
        /// Target-visible function that the behavioral contract exercises.
        #[arg(long)]
        target_alias: String,
        /// Existing independent target-owned test in tests/<name>.rs.
        #[arg(long)]
        contract_test: PathBuf,
        /// Pre-populated crates.io registry cache, never fetched by Composer.
        #[arg(long)]
        registry_cache: PathBuf,
        /// Confirm independent license/source review for all candidates.
        #[arg(long)]
        license_reviewed: bool,
    },
    /// Verify 2-5 distinct Rust Feature Capsules in sequence, with rollback on any failure.
    VerifyRustBatch {
        /// Two to five reviewed Feature Capsules; repeat this flag for each.
        #[arg(long = "capsule", required = true, num_args = 2..=5)]
        capsules: Vec<PathBuf>,
        /// Original target Rust application; never modified.
        #[arg(long)]
        target: PathBuf,
        /// New output directory published only after every integration passes.
        #[arg(long)]
        output: PathBuf,
        /// Assert independent source and license review for every capsule.
        #[arg(long)]
        license_reviewed: bool,
        /// Read-only Cargo registry cache for offline dependency solving.
        #[arg(long)]
        registry_cache: Option<PathBuf>,
    },
    /// Start the local composition API.
    Serve {
        /// Address on which the API listens.
        #[arg(long, default_value = "127.0.0.1:3000")]
        bind: SocketAddr,
    },
}

// Keep the large command-dispatch future off the small Windows main stack.
fn main() -> Result<(), Box<dyn Error>> {
    let outcome = std::thread::Builder::new()
        .name("composer-cli-dispatch".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(|| run_cli().map_err(|error| error.to_string()))?
        .join()
        .map_err(|_| "Composer CLI dispatch worker panicked")?;
    outcome.map_err(Into::into)
}

fn read_bounded_regular(path: &PathBuf, max_bytes: u64) -> Result<Vec<u8>, Box<dyn Error>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > max_bytes {
        return Err(format!(
            "{} must be a regular non-symlink file no larger than {} bytes",
            path.display(),
            max_bytes
        )
        .into());
    }
    let mut bytes = fs::read(path)?;
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        bytes.drain(..3);
    }
    Ok(bytes)
}

fn write_new_file(path: &PathBuf, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn parse_architecture_plan(bytes: &[u8]) -> Result<ArchitecturePlan, Box<dyn Error>> {
    if let Ok(plan) = serde_json::from_slice::<ArchitecturePlan>(bytes) {
        plan.validate()?;
        return Ok(plan);
    }
    if let Ok(repair) = serde_json::from_slice::<ArchitectureRepair>(bytes) {
        repair.revised_plan.validate()?;
        return Ok(repair.revised_plan);
    }
    let outcome: ExecutionOutcome = serde_json::from_slice(bytes)?;
    let plan = outcome
        .repair
        .map(|repair| repair.revised_plan)
        .unwrap_or(outcome.executed_plan);
    plan.validate()?;
    Ok(plan)
}

#[tokio::main]
async fn run_cli() -> Result<(), Box<dyn Error>> {
    match Cli::parse().command {
        Command::ValidateSpec { path } => {
            let contents = fs::read_to_string(&path)?;
            let spec: ProjectSpec = serde_json::from_str(&contents)?;
            spec.validate()?;

            println!("Project specification is valid: {}", spec.name);
            println!("{}", serde_json::to_string_pretty(&spec)?);
        }
        Command::ComposeGlueSearch {
            context,
            max_attempts,
        } => {
            let options: composer_integration::GlueOptions =
                serde_json::from_slice(&read_bounded_regular(&context, 1024 * 1024)?)?;
            let proof = composer_orchestration::compose_glue_search(&options, max_attempts)?;
            println!("{}", serde_json::to_string_pretty(&proof)?);
        }
        Command::ExtractReferenceSpec {
            composed_catalog,
            deep_catalog,
            selection_evidence,
            typed_catalog,
            evidence,
            provider,
            model,
            output,
        } => {
            use composer_orchestration::{
                HttpCompositionModel, ModelProvider, extract_calibrated_spec, extract_catalog_spec,
                extract_composed_spec, extract_deep_spec, extract_reference_spec,
            };
            if output.exists() {
                return Err("specification output already exists".into());
            }
            let provider = match provider.as_str() {
                "openai" => ModelProvider::OpenAi,
                "anthropic" => ModelProvider::Anthropic,
                "gemini" => ModelProvider::Gemini,
                "ollama" => ModelProvider::Ollama,
                _ => return Err("invalid provider".into()),
            };
            let bytes = read_bounded_regular(&evidence, 65536)?;
            let model = HttpCompositionModel { provider, model };
            let report = if let Some(selection) = selection_evidence {
                let selection = read_bounded_regular(&selection, 65536)?;
                if deep_catalog {
                    extract_deep_spec(&model, &selection, &bytes)?
                } else {
                    extract_calibrated_spec(&model, &selection, &bytes)?
                }
            } else if composed_catalog {
                extract_composed_spec(&model, &bytes)?
            } else if typed_catalog {
                extract_catalog_spec(&model, &bytes)?
            } else {
                extract_reference_spec(&model, &bytes)?
            };
            write_new_file(&output, &serde_json::to_vec_pretty(&report)?)?;
            println!(
                "Specification: {} independent cases and {} transitions checked. Execution not authorized.",
                report.cases_checked, report.transition_steps_checked
            );
            if !report.evidence_matches {
                return Err("specification remains unresolved".into());
            }
        }
        Command::InferApplicationLayout {
            calibrated_schema,
            staged,
            requirement,
            evidence,
            provider,
            model,
            output,
        } => {
            use composer_orchestration::{
                HttpCompositionModel, ModelProvider, infer_application_layout,
                infer_calibrated_application_layout, infer_staged_application_layout,
            };
            if output.exists() {
                return Err("layout output already exists".into());
            }
            let provider = match provider.as_str() {
                "openai" => ModelProvider::OpenAi,
                "anthropic" => ModelProvider::Anthropic,
                "gemini" => ModelProvider::Gemini,
                "ollama" => ModelProvider::Ollama,
                _ => return Err("invalid provider".into()),
            };
            let evidence = evidence
                .as_ref()
                .map(|p| read_bounded_regular(p, 262144))
                .transpose()?;
            let model = HttpCompositionModel { provider, model };
            let report = if calibrated_schema {
                infer_calibrated_application_layout(
                    &model,
                    &requirement,
                    evidence.as_deref().ok_or("calibration evidence required")?,
                )?
            } else if staged {
                infer_staged_application_layout(&model, &requirement, evidence.as_deref())?
            } else {
                infer_application_layout(&model, &requirement, evidence.as_deref())?
            };
            write_new_file(&output, &serde_json::to_vec_pretty(&report)?)?;
            if report.unresolved {
                return Err("layout remains unresolved".into());
            }
            println!("Advisory inferred layout saved; no execution authorized.");
        }
        Command::ExtractApplicationModel {
            evidence,
            provider,
            model,
            output,
        } => {
            use composer_orchestration::{
                HttpCompositionModel, ModelProvider, extract_application_model,
            };
            if output.exists() {
                return Err("application model output already exists".into());
            }
            let provider = match provider.as_str() {
                "openai" => ModelProvider::OpenAi,
                "anthropic" => ModelProvider::Anthropic,
                "gemini" => ModelProvider::Gemini,
                "ollama" => ModelProvider::Ollama,
                _ => return Err("invalid provider".into()),
            };
            let bytes = read_bounded_regular(&evidence, 262144)?;
            let report =
                extract_application_model(&HttpCompositionModel { provider, model }, &bytes)?;
            write_new_file(&output, &serde_json::to_vec_pretty(&report)?)?;
            println!(
                "Application model matches caller acceptance; {} effect selections. No execution authorized.",
                report.model_selections
            );
        }
        Command::DraftApplicationSources {
            requirement,
            output,
        } => {
            if output.exists() {
                return Err("source draft output already exists".into());
            }
            let bytes = read_bounded_regular(&requirement, 8192)?;
            let report =
                composer_orchestration::draft_application_sources(std::str::from_utf8(&bytes)?)?;
            write_new_file(&output, &serde_json::to_vec_pretty(&report)?)?;
            println!(
                "Drafted {} components. No execution authorized.",
                report.components.len()
            );
        }
        Command::CompileApplicationRequirement {
            requirement,
            evidence,
            output,
        } => {
            if output.exists() {
                return Err("compiled requirement output already exists".into());
            }
            let requirement = read_bounded_regular(&requirement, 8192)?;
            let evidence = read_bounded_regular(&evidence, 131072)?;
            let report = composer_orchestration::compile_application_requirement(
                std::str::from_utf8(&requirement)?,
                &evidence,
            )?;
            write_new_file(&output, &serde_json::to_vec_pretty(&report)?)?;
            println!(
                "Compiled requirement matches {} withheld transitions. No execution authorized.",
                report.contract.transitions_derived
            );
        }
        Command::DeriveApplicationContract { reference, output } => {
            if output.exists() {
                return Err("application contract draft already exists".into());
            }
            let bytes = read_bounded_regular(&reference, 131072)?;
            let report = composer_orchestration::derive_application_contract(&bytes)?;
            write_new_file(&output, &serde_json::to_vec_pretty(&report)?)?;
            println!(
                "Application contract draft: {} transitions, {} concurrent calls, {} persistent requests, {} database checks. No execution authorized.",
                report.transitions_derived,
                report.concurrent_calls_derived,
                report.persistent_requests_derived,
                report.database_contracts_derived
            );
        }
        Command::DeriveReferenceContract {
            reference,
            draft,
            output,
        } => {
            if output.exists() {
                return Err("reference contract output already exists".into());
            }
            let reference = read_bounded_regular(&reference, 32768)?;
            let draft = draft
                .as_ref()
                .map(|p| read_bounded_regular(p, 65536))
                .transpose()?;
            let report =
                composer_orchestration::derive_reference_contract(&reference, draft.as_deref())?;
            write_new_file(&output, &serde_json::to_vec_pretty(&report)?)?;
            println!(
                "Reference-derived draft: {} cases, {} corrections. Specification review required; execution not authorized.",
                report.cases.len(),
                report.corrections.len()
            );
        }
        Command::DraftBehavioralContract {
            requirement,
            signature,
            target_crate,
            provider,
            model,
            output,
        } => {
            use composer_orchestration::{
                HttpCompositionModel, ModelProvider, draft_behavioral_contract,
            };
            if output.exists() {
                return Err("draft output already exists".into());
            }
            let provider = match provider.as_str() {
                "openai" => ModelProvider::OpenAi,
                "anthropic" => ModelProvider::Anthropic,
                "gemini" => ModelProvider::Gemini,
                "ollama" => ModelProvider::Ollama,
                _ => return Err("invalid provider".into()),
            };
            let report = draft_behavioral_contract(
                &HttpCompositionModel { provider, model },
                &requirement,
                &signature,
                &target_crate,
            )?;
            write_new_file(&output, &serde_json::to_vec_pretty(&report)?)?;
            println!("Draft saved; independent review required. No execution authorized.");
        }
        Command::ComposeGlue {
            requirement,
            provider,
            model,
            context,
        } => {
            use composer_integration::GlueOptions;
            use composer_orchestration::{HttpCompositionModel, ModelProvider, compose_glue};
            let provider = match provider.as_str() {
                "openai" => ModelProvider::OpenAi,
                "anthropic" => ModelProvider::Anthropic,
                "gemini" => ModelProvider::Gemini,
                "ollama" => ModelProvider::Ollama,
                _ => return Err("invalid provider".into()),
            };
            let options: GlueOptions =
                serde_json::from_slice(&read_bounded_regular(&context, 1024 * 1024)?)?;
            let proof = compose_glue(
                &HttpCompositionModel { provider, model },
                &requirement,
                &options,
            )?;
            println!("{}", serde_json::to_string_pretty(&proof)?);
        }
        Command::AcquireCoreSources {
            blueprint,
            workspace,
            output,
            max_attempts,
            allow_default_head,
        } => {
            if output.exists() {
                return Err("source evidence output already exists".into());
            }
            let bytes = read_bounded_regular(&blueprint, 8 * 1024 * 1024)?;
            let report = composer_orchestration::acquire_core_sources(
                &bytes,
                &workspace,
                max_attempts,
                allow_default_head,
            )?;
            write_new_file(&output, &serde_json::to_vec_pretty(&report)?)?;
            println!(
                "Source acquisition: {} acquired, {} unresolved; no application verification",
                report.acquired_capabilities.len(),
                report.unresolved_capabilities.len()
            );
            if !report.unresolved_capabilities.is_empty() {
                return Err("source acquisition incomplete".into());
            }
        }
        Command::ImportCorePlan { blueprint, output } => {
            let bytes = read_bounded_regular(&blueprint, 8 * 1024 * 1024)?;
            let result = composer_orchestration::import_core_plan(&bytes)?;
            let bytes = serde_json::to_vec_pretty(&result)?;
            if bytes.len() > 16 * 1024 * 1024 {
                return Err("imported result exceeds 16 MiB".into());
            }
            write_new_file(&output, &bytes)?;
            println!("Advisory plan imported; execution and verification not performed");
        }
        Command::DraftInferredFullstack {
            requirement,
            provider,
            model,
            initial,
            output,
        } => {
            use composer_orchestration::{
                HttpCompositionModel, ModelProvider, draft_inferred_fullstack,
            };
            if output.exists() {
                return Err("inferred draft output already exists".into());
            }
            let provider = match provider.as_str() {
                "openai" => ModelProvider::OpenAi,
                "anthropic" => ModelProvider::Anthropic,
                "gemini" => ModelProvider::Gemini,
                "ollama" => ModelProvider::Ollama,
                _ => return Err("invalid provider".into()),
            };
            let initial = serde_json::from_slice(&read_bounded_regular(&initial, 65536)?)?;
            let result = draft_inferred_fullstack(
                &HttpCompositionModel { provider, model },
                &requirement,
                &initial,
            )?;
            let bytes = serde_json::to_vec_pretty(&result)?;
            if bytes.len() > 16 * 1024 * 1024 {
                return Err("draft exceeds 16 MiB".into());
            }
            write_new_file(&output, &bytes)?;
            println!("Typed fullstack draft written; runtime verification required.");
        }
        Command::ComposeInferred {
            requirement,
            provider,
            model,
            catalog,
            context,
            discover_public,
            output,
            execute,
            engineering_memory,
        } => {
            use composer_orchestration::{
                BindingCandidate, BindingContext, HttpCompositionModel, ModelProvider,
                compose_inferred_assisted,
            };
            if output.exists() {
                return Err("inferred output already exists".into());
            }
            let provider = match provider.as_str() {
                "openai" => ModelProvider::OpenAi,
                "anthropic" => ModelProvider::Anthropic,
                "gemini" => ModelProvider::Gemini,
                "ollama" => ModelProvider::Ollama,
                _ => return Err("invalid provider".into()),
            };
            let candidates: Vec<BindingCandidate> = match catalog {
                Some(path) => {
                    serde_json::from_slice(&read_bounded_regular(&path, 8 * 1024 * 1024)?)?
                }
                None => Vec::new(),
            };
            let context: Option<BindingContext> = match context {
                Some(path) => Some(serde_json::from_slice(&read_bounded_regular(
                    &path,
                    8 * 1024 * 1024,
                )?)?),
                None => None,
            };
            let result = compose_inferred_assisted(
                &HttpCompositionModel { provider, model },
                &requirement,
                &candidates,
                context.as_ref(),
                discover_public,
                execute,
                (&SchedulerOptions::default(), engineering_memory.as_deref()),
            )?;
            let bytes = serde_json::to_vec_pretty(&result)?;
            if bytes.len() > 16 * 1024 * 1024 {
                return Err("inferred result exceeds 16 MiB".into());
            }
            write_new_file(&output, &bytes)?;
            println!(
                "Inferred result: unresolved decisions={}; execution requested={}",
                result.unresolved_decisions.len(),
                execute
            );
            if execute
                && !result
                    .execution
                    .as_ref()
                    .is_some_and(|e| e.summary.dispatch_complete && e.summary.verification_complete)
            {
                return Err("inferred composition incomplete; inspect execution ledger".into());
            }
        }
        Command::ComposeAssisted {
            requirement,
            blueprint,
            source_workspace,
            provider,
            model,
            catalog,
            context,
            output,
            execute,
        } => {
            use composer_orchestration::{
                BindingCandidate, BindingContext, HttpCompositionModel, ModelProvider,
                compose_assisted, compose_imported_assisted, derive_candidates,
                derive_core_source_candidates, import_core_plan,
            };
            if output.exists() {
                return Err("assisted output already exists".into());
            }
            let provider = match provider.as_str() {
                "openai" => ModelProvider::OpenAi,
                "anthropic" => ModelProvider::Anthropic,
                "gemini" => ModelProvider::Gemini,
                "ollama" => ModelProvider::Ollama,
                _ => return Err("invalid provider".into()),
            };
            let candidates: Vec<BindingCandidate> = match catalog {
                Some(path) => {
                    serde_json::from_slice(&read_bounded_regular(&path, 8 * 1024 * 1024)?)?
                }
                None => Vec::new(),
            };
            let candidates = if let Some(path) = context {
                let context: BindingContext =
                    serde_json::from_slice(&read_bounded_regular(&path, 8 * 1024 * 1024)?)?;
                derive_candidates(&compile_architecture(&requirement)?, &context)?
            } else {
                candidates
            };
            let model = HttpCompositionModel { provider, model };
            let result = if let Some(path) = blueprint {
                let bytes = read_bounded_regular(&path, 8 * 1024 * 1024)?;
                let imported = import_core_plan(&bytes)?;
                if imported.source_blueprint["spec"]["original_prompt"].as_str()
                    != Some(requirement.as_str())
                {
                    return Err("blueprint requirement differs from requested requirement".into());
                }
                let mut candidates = candidates;
                if let Some(workspace) = source_workspace {
                    candidates.extend(derive_core_source_candidates(&bytes, &workspace)?);
                }
                compose_imported_assisted(
                    &model,
                    &bytes,
                    &candidates,
                    execute,
                    &SchedulerOptions::default(),
                )?
            } else {
                compose_assisted(
                    &model,
                    &requirement,
                    &candidates,
                    execute,
                    &SchedulerOptions::default(),
                )?
            };
            let bytes = serde_json::to_vec_pretty(&result)?;
            if bytes.len() > 16 * 1024 * 1024 {
                return Err("assisted result exceeds 16 MiB".into());
            }
            write_new_file(&output, &bytes)?;
            println!(
                "Assisted result written to {}; unresolved decisions={}; execution requested={}",
                output.display(),
                result.unresolved_decisions.len(),
                execute
            );
            if execute
                && !result
                    .execution
                    .as_ref()
                    .is_some_and(|e| e.summary.dispatch_complete && e.summary.verification_complete)
            {
                return Err("assisted composition incomplete; inspect execution ledger".into());
            }
        }
        Command::Architect {
            requirement,
            provider,
            model,
            output,
        } => {
            let plan = match (provider, model) {
                (Some(provider), Some(model)) => {
                    use composer_orchestration::{
                        HttpCompositionModel, ModelProvider, infer_architecture,
                    };
                    let provider = match provider.as_str() {
                        "openai" => ModelProvider::OpenAi,
                        "anthropic" => ModelProvider::Anthropic,
                        "gemini" => ModelProvider::Gemini,
                        "ollama" => ModelProvider::Ollama,
                        _ => return Err("invalid provider".into()),
                    };
                    infer_architecture(&HttpCompositionModel { provider, model }, &requirement)?
                }
                (None, None) => compile_architecture(&requirement)?,
                _ => return Err("provider and model must be supplied together".into()),
            };
            let bytes = serde_json::to_vec_pretty(&plan)?;
            if bytes.len() > 8 * 1024 * 1024 {
                return Err("generated architecture plan exceeds 8 MiB".into());
            }
            write_new_file(&output, &bytes)?;
            println!(
                "Architecture written to {}\n{}",
                output.display(),
                serde_json::to_string_pretty(&plan.summary)?
            );
        }
        Command::RepairArchitecture {
            plan,
            failures,
            provider,
            model,
            output,
        } => {
            let plan_bytes = read_bounded_regular(&plan, 8 * 1024 * 1024)?;
            let failure_bytes = read_bounded_regular(&failures, 512 * 1024)?;
            let plan = parse_architecture_plan(&plan_bytes)?;
            let report: ArchitectureFailureReport = serde_json::from_slice(&failure_bytes)?;
            let repair = match (provider, model) {
                (Some(provider), Some(model)) => {
                    use composer_orchestration::{
                        HttpCompositionModel, ModelProvider, propose_architecture_regeneration,
                    };
                    let provider = match provider.as_str() {
                        "openai" => ModelProvider::OpenAi,
                        "anthropic" => ModelProvider::Anthropic,
                        "gemini" => ModelProvider::Gemini,
                        "ollama" => ModelProvider::Ollama,
                        _ => return Err("unsupported model provider".into()),
                    };
                    propose_architecture_regeneration(
                        &HttpCompositionModel { provider, model },
                        &plan,
                        &report,
                    )?
                }
                (None, None) => repair_architecture(&plan, &report)?,
                _ => return Err("provider and model must be supplied together".into()),
            };
            let bytes = serde_json::to_vec_pretty(&repair)?;
            if bytes.len() > 12 * 1024 * 1024 {
                return Err("generated repair result exceeds 12 MiB".into());
            }
            write_new_file(&output, &bytes)?;
            println!(
                "Architecture repair written to {}\nrevision={} actions={} decisions={}",
                output.display(),
                repair.revision,
                repair.actions.len(),
                repair.revised_plan.summary.decision_count
            );
        }
        Command::ExecutionBindings {
            plan,
            bindings,
            output,
        } => {
            let plan_bytes = read_bounded_regular(&plan, 12 * 1024 * 1024)?;
            let plan = parse_architecture_plan(&plan_bytes)?;
            let manifest = if let Some(bindings) = bindings {
                let bytes = read_bounded_regular(&bindings, 8 * 1024 * 1024)?;
                serde_json::from_slice::<BindingManifest>(&bytes)?
            } else {
                BindingManifest {
                    schema_version: 1,
                    rules: Vec::new(),
                }
            };
            let requests = binding_requests(&plan, &manifest)?;
            let bytes = serde_json::to_vec_pretty(&requests)?;
            if bytes.len() > 8 * 1024 * 1024 {
                return Err("binding request report exceeds 8 MiB".into());
            }
            write_new_file(&output, &bytes)?;
            println!(
                "Execution binding requests written to {}\nmissing_bindings={}",
                output.display(),
                requests.len()
            );
        }
        Command::ExecuteArchitecture {
            plan,
            bindings,
            output,
            repair_bindings,
            regenerate_provider,
            regenerate_model,
            no_auto_repair,
            engineering_memory,
            discover_replacements,
            max_engine_executions,
        } => {
            let plan_bytes = read_bounded_regular(&plan, 12 * 1024 * 1024)?;
            let binding_bytes = read_bounded_regular(&bindings, 8 * 1024 * 1024)?;
            let plan = parse_architecture_plan(&plan_bytes)?;
            let manifest: BindingManifest = serde_json::from_slice(&binding_bytes)?;
            let alternatives: std::collections::BTreeMap<
                String,
                Vec<composer_orchestration::DecisionBinding>,
            > = match repair_bindings {
                Some(path) => {
                    serde_json::from_slice(&read_bounded_regular(&path, 8 * 1024 * 1024)?)?
                }
                None => std::collections::BTreeMap::new(),
            };
            let alternatives = if discover_replacements {
                composer_orchestration::derive_discovery_repairs(&plan, &manifest, &alternatives)?
            } else {
                alternatives
            };
            if let (Some(provider), Some(model)) = (regenerate_provider, regenerate_model) {
                use composer_orchestration::{
                    HttpCompositionModel, ModelProvider, execute_architecture_with_regeneration,
                };
                let provider = match provider.as_str() {
                    "openai" => ModelProvider::OpenAi,
                    "anthropic" => ModelProvider::Anthropic,
                    "gemini" => ModelProvider::Gemini,
                    "ollama" => ModelProvider::Ollama,
                    _ => return Err("unsupported model provider".into()),
                };
                let result = execute_architecture_with_regeneration(
                    &HttpCompositionModel { provider, model },
                    &plan,
                    &manifest,
                    &alternatives,
                    &SchedulerOptions {
                        auto_repair: true,
                        max_engine_executions,
                    },
                )?;
                let bytes = serde_json::to_vec_pretty(&result)?;
                if bytes.len() > 32 * 1024 * 1024 {
                    return Err("regeneration ledger exceeds 32 MiB".into());
                }
                write_new_file(&output, &bytes)?;
                let final_run = result.replay.as_ref().unwrap_or(&result.initial);
                println!(
                    "Regeneration ledger written to {}: failed={} pending={} budget_exhausted={} verification_complete={}",
                    output.display(),
                    final_run.summary.failed,
                    final_run.summary.pending,
                    final_run.summary.budget_exhausted,
                    final_run.summary.verification_complete
                );
                if final_run.summary.failed > 0
                    || final_run.summary.budget_exhausted
                    || (result.initial.summary.failed > 0
                        && !final_run.summary.verification_complete)
                {
                    return Err("regeneration incomplete; inspect both execution ledgers".into());
                }
                return Ok(());
            }
            let options = SchedulerOptions {
                auto_repair: !no_auto_repair,
                max_engine_executions,
            };
            let outcome = if let Some(path) = engineering_memory {
                composer_orchestration::execute_architecture_with_memory(
                    &plan,
                    &manifest,
                    &alternatives,
                    &options,
                    &path,
                )?
            } else {
                execute_architecture_with_repair(&plan, &manifest, &alternatives, &options)?
            };
            let bytes = serde_json::to_vec_pretty(&outcome)?;
            if bytes.len() > 32 * 1024 * 1024 {
                return Err("execution ledger exceeds 32 MiB".into());
            }
            write_new_file(&output, &bytes)?;
            println!(
                "Architecture execution ledger written to {}\nexecuted={} verified={} failed={} awaiting_binding={} blocked={} pending={} budget_exhausted={} engine_executions={} evidence_reuses={} dispatch_complete={} verification_complete={} auto_repair={}",
                output.display(),
                outcome.summary.executed,
                outcome.summary.verified,
                outcome.summary.failed,
                outcome.summary.awaiting_binding,
                outcome.summary.blocked,
                outcome.summary.pending,
                outcome.summary.budget_exhausted,
                outcome.summary.engine_executions,
                outcome.summary.cached_evidence_reuses,
                outcome.summary.dispatch_complete,
                outcome.summary.verification_complete,
                outcome.repair.is_some()
            );
            if outcome.summary.failed > 0 || outcome.summary.budget_exhausted {
                return Err("architecture execution failed or exhausted its budget; inspect execution ledger".into());
            }
        }
        Command::ExecuteAtomicArchitecture {
            plan,
            bindings,
            application_contract,
            application_root,
            output,
            max_engine_executions,
        } => {
            use composer_orchestration::{
                ApplicationPipelineContract, execute_atomic_architecture_with_pipeline,
            };
            if fs::symlink_metadata(&output).is_ok() {
                return Err("execution result already exists".into());
            }
            let plan = parse_architecture_plan(&read_bounded_regular(&plan, 12 * 1024 * 1024)?)?;
            let manifest: BindingManifest =
                serde_json::from_slice(&read_bounded_regular(&bindings, 8 * 1024 * 1024)?)?;
            // The separate CLI report must have an existing parent. The
            // canonical publication ledger is committed inside the bundle.
            let report_parent = output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."))
                .canonicalize()?;
            if !report_parent.is_dir() || output.file_name().is_none() {
                return Err("invalid execution result destination".into());
            }
            let application_parent = application_root
                .parent()
                .ok_or("missing application root parent")?
                .canonicalize()?;
            let publication = application_parent.join(
                application_root
                    .file_name()
                    .ok_or("missing application root name")?,
            );
            let report_path = report_parent.join(output.file_name().ok_or("missing report name")?);
            // Windows paths are case insensitive by default; avoid treating
            // alternate case spellings as independent destinations.
            if report_path
                .to_string_lossy()
                .eq_ignore_ascii_case(&publication.to_string_lossy())
            {
                return Err("execution result must be outside the application root".into());
            }
            let application: Option<ApplicationPipelineContract> = application_contract
                .as_ref()
                .map(|path| -> Result<_, Box<dyn Error>> {
                    Ok(serde_json::from_slice(&read_bounded_regular(
                        path,
                        8 * 1024 * 1024,
                    )?)?)
                })
                .transpose()?;
            let result = execute_atomic_architecture_with_pipeline(
                &plan,
                &manifest,
                &application_root,
                &SchedulerOptions {
                    auto_repair: false,
                    max_engine_executions,
                },
                application.as_ref(),
            )?;
            let bytes = serde_json::to_vec_pretty(&result)?;
            if bytes.len() > 32 * 1024 * 1024 {
                return Err("atomic result exceeds 32 MiB".into());
            }
            write_new_file(&output, &bytes)?;
            if !result.published {
                return Err("transaction not published; inspect execution result".into());
            }
            println!(
                "Verified component bundle published to {}",
                result.output_root.display()
            );
        }
        Command::Inspect {
            repository_url,
            workspace,
        } => {
            let inspection = composer_repository::acquire_and_inspect(&repository_url, &workspace)?;
            println!("{}", serde_json::to_string_pretty(&inspection)?);
        }
        Command::Analyze { repository, output } => {
            let graph = analyze_repository(&repository)?;
            if let Some(output) = output {
                fs::write(&output, serde_json::to_vec_pretty(&graph)?)?;
                println!(
                    "Analysis written to {}\n{}",
                    output.display(),
                    serde_json::to_string_pretty(&graph.summary)?
                );
            } else {
                println!("{}", serde_json::to_string_pretty(&graph)?);
            }
        }
        Command::Recommend {
            repository,
            capability_id,
            description,
            limit,
        } => {
            let graph = analyze_repository(&repository)?;
            let candidates = recommend_feature_seeds(&graph, &capability_id, &description, limit);
            println!("{}", serde_json::to_string_pretty(&candidates)?);
        }
        Command::Capsule {
            repository,
            capability_id,
            description,
            seed_symbols,
            output,
        } => {
            let graph = analyze_repository(&repository)?;
            let result = create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id,
                    description,
                    seed_symbol_ids: seed_symbols,
                    output_dir: output,
                },
            )?;
            println!(
                "Feature Capsule created at {}\n{}",
                result.output_dir.display(),
                serde_json::to_string_pretty(&result.manifest)?
            );
        }
        Command::VerifyCapsule { capsule } => {
            let result = verify_capsule(&capsule)?;
            println!("{}", serde_json::to_string_pretty(&result.verification)?);
        }
        Command::Compatibility {
            capsule,
            target,
            output,
        } => {
            let plan = plan_integration(&capsule, &target)?;
            if let Some(output) = output {
                fs::write(&output, serde_json::to_vec_pretty(&plan)?)?;
                println!(
                    "Compatibility plan written to {}\nlevel={:?} strategy={:?}",
                    output.display(),
                    plan.level,
                    plan.strategy
                );
            } else {
                println!("{}", serde_json::to_string_pretty(&plan)?);
            }
        }
        Command::DiscoverExternalCrates { capability, limit } => {
            let report = external_discovery::discover_external_crates(&capability, limit)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::ComposeExternalRust {
            capability,
            catalog,
            target,
            output,
            target_alias,
            target_signature,
            contract_test,
            registry_cache,
            excluded_owners,
            license_reviewed,
        } => {
            let result =
                auto_external::compose_approved_external(&auto_external::AutoExternalOptions {
                    capability,
                    catalog,
                    target,
                    output,
                    target_alias,
                    target_signature,
                    contract_test,
                    registry_cache,
                    excluded_owners,
                    license_reviewed,
                })?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::ComposeDiscoveredRust {
            behavioral_only,
            semantic_model,
            semantic_reranker,
            semantic_source_context,
            semantic_compiler_filter,
            infer_query_model,
            query,
            target,
            inventory,
            output,
            target_alias,
            target_signature,
            contract_test,
            registry_cache,
            excluded_owners,
            api_kind,
            no_default_features,
            license_reviewed,
        } => {
            // Only the requirement is sent to the selected local model.
            // Existing compiler and independent contract gates remain mandatory.
            let inference = if let Some(model) = infer_query_model {
                if !semantic_compiler_filter || !license_reviewed {
                    return Err(
                        "inferred component requires compiler admission and reviewed sources"
                            .into(),
                    );
                }
                Some(composer_orchestration::infer_reviewed_component_query(
                    &composer_orchestration::HttpCompositionModel {
                        provider: composer_orchestration::ModelProvider::Ollama,
                        model,
                    },
                    &query,
                )?)
            } else {
                None
            };
            let query = inference.as_ref().map(|i| i.query.clone()).unwrap_or(query);
            let options = ContractDrivenOptions {
                query,
                target,
                inventory,
                output,
                target_alias,
                target_signature,
                contract_test,
                registry_cache,
                excluded_owners,
                api_kind,
                disable_default_features: no_default_features,
                license_reviewed,
                strict_closure: behavioral_only || semantic_compiler_filter,
                compiler_pool: false,
                semantic_model,
                semantic_reranker,
                semantic_source_context,
                semantic_compiler_filter,
                target_member: None,
                strict_git_cache: None,
            };
            let report = if behavioral_only {
                compose_contract_behavioral(&options)?
            } else {
                compose_contract_driven(&options)?
            };
            if let Some(inferred) = inference {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "inferred": inferred, "component": &report,
                        "application_verified": false
                    }))?
                );
            } else {
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            if !report.completed {
                return Err(
                    "no discovered reviewed candidate passed the independent contract".into(),
                );
            }
        }
        Command::ComposeDiscoveredBatch {
            target,
            semantic_model,
            semantic_reranker,
            semantic_source_context,
            target_member,
            git_cache,
            plan,
            inventory,
            output,
            registry_cache,
            excluded_owners,
            license_reviewed,
        } => {
            let report = compose_contract_batch(&ContractBatchOptions {
                reviewed_stage_candidates: Default::default(),
                target,
                semantic_model,
                semantic_reranker,
                semantic_source_context,
                target_member,
                git_cache,
                plan,
                inventory,
                output,
                registry_cache,
                excluded_owners,
                license_reviewed,
            })?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Integrate {
            capsule,
            target,
            destination,
        } => {
            let result = apply_integration(&IntegrationOptions {
                capsule_root: capsule,
                target_root: target,
                destination,
            })?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::WireRust {
            capsule,
            target,
            license_reviewed,
        } => {
            let result = wire_rust_module(&RustWiringOptions {
                capsule_root: capsule,
                target_root: target,
                license_reviewed,
            })?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::SuggestRustApi {
            capsule,
            target,
            output,
        } => {
            let report = discover_rust_api_contracts(&capsule, &target)?;
            let serialized = serde_json::to_string_pretty(&report)?;
            if let Some(path) = output {
                // Never overwrite an existing report.
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)?;
                use std::io::Write;
                file.write_all(serialized.as_bytes())?;
            }
            println!("{serialized}");
        }
        Command::VerifyRust {
            capsule,
            target,
            output,
            license_reviewed,
            registry_cache,
            api_aliases,
            api_signatures,
            reviewed_api_rule,
            contract_test,
        } => {
            let result = compose_verified_rust(&VerifiedRustOptions {
                capsule_root: capsule,
                target_root: target,
                output_root: output,
                license_reviewed,
                registry_cache,
                api_aliases,
                api_signatures,
                reviewed_api_rule,
                contract_test,
            })?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::VerifyExternalRustCrate {
            target,
            output,
            package,
            version,
            public_symbol,
            target_alias,
            no_default_features,
            macro_contract,
            target_signature,
            contract_test,
            registry_cache,
            upstream_repository,
            upstream_commit,
            license_reviewed,
        } => {
            let result = verify_upstream_crate(&UpstreamCrateOptions {
                target_root: target,
                output_root: output,
                package,
                version,
                public_symbol,
                target_alias,
                dependency_alias: None,
                expected_archive_sha256: None,
                strict_closure_pins: None,
                target_member: None,
                strict_git_cache: None,
                strict_git_pins: Default::default(),
                disable_default_features: no_default_features,
                macro_contract,
                target_signature,
                contract_test,
                registry_cache,
                upstream_repository,
                upstream_commit,
                license_reviewed,
            })?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::VerifyExternalGitRust {
            target,
            output,
            upstream_checkout,
            upstream_repository,
            upstream_commit,
            package,
            public_symbol,
            alternative_public_symbols,
            target_alias,
            target_signature,
            infer_owned_string_signature,
            contract_test,
            registry_cache,
            git_cache,
            license_reviewed,
            require_upstream_signer_fingerprint,
            contract_focused,
            allow_binary_library_adapter,
            target_member_dir,
        } => {
            let options = UpstreamGitOptions {
                target_root: target,
                output_root: output,
                upstream_checkout,
                upstream_repository,
                upstream_commit,
                package,
                public_symbol,
                target_alias,
                target_signature,
                infer_owned_string_signature,
                contract_test,
                registry_cache,
                git_cache,
                license_reviewed,
                required_signer_fingerprint: require_upstream_signer_fingerprint,
                contract_focused,
                allow_binary_library_adapter,
                target_member_dir,
            };
            let result = if alternative_public_symbols.is_empty() {
                verify_upstream_git(&options)?
            } else {
                verify_upstream_git_candidates(&options, &alternative_public_symbols)?
            };
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::DiscoverPublicGit {
            registry_absent_only,
            query,
            limit,
            exclude_owners,
        } => {
            let report = composer_integration::discover_public_git(
                &query,
                limit,
                &exclude_owners,
                registry_absent_only,
            )?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if report.candidates.is_empty() {
                return Err("no supported public Git API candidates".into());
            }
        }
        Command::DiscoverExternalRust {
            query,
            function,
            api_kind,
            registry_cache,
            exclude_owners,
            limit,
            output,
        } => {
            let report = discover_external_rust(&ExternalDiscoveryOptions {
                query,
                function_name: function,
                api_kind,
                exclude_owners,
                registry_cache,
                max_candidates: limit,
            })?;
            if report.candidates.is_empty() {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Err(
                    "no statically supported external function candidates; nothing published"
                        .into(),
                );
            }
            // Recovery reads the raw candidate array; never overwrite a prior review.
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&output)?;
            use std::io::Write;
            file.write_all(&serde_json::to_vec_pretty(&report.candidates)?)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::RecoverExternalRustCrate {
            target,
            output,
            candidates_json,
            target_alias,
            contract_test,
            registry_cache,
            license_reviewed,
        } => {
            let metadata = fs::symlink_metadata(&candidates_json)?;
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() > 64 * 1024
            {
                return Err(
                    "candidate list must be a regular JSON file no larger than 64 KiB".into(),
                );
            }
            let candidates: Vec<UpstreamRecoveryCandidate> =
                serde_json::from_slice(&fs::read(candidates_json)?)?;
            let report = recover_upstream_crate(&UpstreamRecoveryOptions {
                target_root: target,
                output_root: output,
                target_alias,
                contract_test,
                registry_cache,
                candidates,
                reviewed_archive_pins: None,
                strict_closure: false,
                target_member: None,
                strict_git_cache: None,
                strict_git_pins: Default::default(),
                disable_default_features: false,
                macro_contract: false,
                target_signature: None,
                license_reviewed,
            })?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if !report.completed {
                return Err("no external candidate passed independent verification; see recovery JSON report".into());
            }
        }
        Command::VerifyRustBatch {
            capsules,
            target,
            output,
            license_reviewed,
            registry_cache,
        } => {
            let result = compose_verified_rust_batch(&BatchRustOptions {
                capsule_roots: capsules,
                target_root: target,
                output_root: output,
                license_reviewed,
                registry_cache,
            })?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::Serve { bind } => {
            println!("Starting Software Composer API on {bind}");
            composer_api::serve(bind).await?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod architecture_cli_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "composer-cli-{name}-{}-{nonce}.json",
            std::process::id()
        ))
    }

    #[test]
    fn assisted_command_is_advisory_by_default_and_rejects_unknown_provider() {
        let cli = Cli::try_parse_from([
            "composer",
            "compose-assisted",
            "build a local task app",
            "--provider",
            "ollama",
            "--model",
            "qwen3.5:0.8b",
            "--output",
            "result.json",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Command::ComposeAssisted {
                execute: false,
                catalog: None,
                ..
            }
        ));
        assert!(
            Cli::try_parse_from([
                "composer",
                "compose-assisted",
                "build a local task app",
                "--provider",
                "mock",
                "--model",
                "x",
                "--output",
                "result.json",
            ])
            .is_err()
        );
        let cli = Cli::try_parse_from([
            "composer",
            "compose-assisted",
            "build a local task app",
            "--provider",
            "ollama",
            "--model",
            "qwen3.5:0.8b",
            "--output",
            "result.json",
            "--catalog",
            "catalog.json",
            "--execute",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Command::ComposeAssisted {
                execute: true,
                catalog: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn architecture_commands_parse_from_the_main_cli() {
        let cli = Cli::try_parse_from([
            "composer",
            "architect",
            "build a browser with an autonomous agent",
            "--output",
            "architecture.json",
        ])
        .unwrap();
        match cli.command {
            Command::Architect {
                requirement,
                output,
                ..
            } => {
                assert_eq!(requirement, "build a browser with an autonomous agent");
                assert_eq!(output, PathBuf::from("architecture.json"));
            }
            _ => panic!("wrong command"),
        }

        let cli = Cli::try_parse_from([
            "composer",
            "repair-architecture",
            "--plan",
            "architecture.json",
            "--failures",
            "failures.json",
            "--output",
            "repair.json",
        ])
        .unwrap();
        assert!(matches!(cli.command, Command::RepairArchitecture { .. }));

        let cli = Cli::try_parse_from([
            "composer",
            "execution-bindings",
            "--plan",
            "architecture.json",
            "--output",
            "bindings-needed.json",
        ])
        .unwrap();
        assert!(matches!(cli.command, Command::ExecutionBindings { .. }));

        let cli = Cli::try_parse_from([
            "composer",
            "execute-architecture",
            "--plan",
            "architecture.json",
            "--bindings",
            "bindings.json",
            "--output",
            "execution.json",
            "--max-engine-executions",
            "32",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Command::ExecuteArchitecture {
                max_engine_executions: 32,
                ..
            }
        ));
    }

    #[test]
    fn bounded_reader_accepts_windows_utf8_bom_and_writer_never_overwrites() {
        let input = temp_path("bom-input");
        let output = temp_path("create-new-output");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(br#"{"ok":true}"#);
        fs::write(&input, bytes).unwrap();

        let read = read_bounded_regular(&input, 1024).unwrap();
        assert_eq!(read, br#"{"ok":true}"#);

        write_new_file(&output, b"first").unwrap();
        assert!(write_new_file(&output, b"second").is_err());
        assert_eq!(fs::read(&output).unwrap(), b"first");

        let _ = fs::remove_file(input);
        let _ = fs::remove_file(output);
    }
}
