//! Independent Feature Capsule verification, dependency/license inventory,
//! target compatibility analysis, and safe isolated integration staging.

#![recursion_limit = "256"]
mod api_discovery;
mod api_signature;
mod apply;
mod batch;
mod compatibility;
mod contract_batch;
mod contract_driven;
mod dependencies;
mod native_resolution;
mod polyglot_dependencies;
pub use native_resolution::resolve_native_dependencies;
pub use polyglot_dependencies::PolyglotDependencyRequest;
mod external_discovery;
mod git_discovery;
mod glue;
mod multifile;
mod polyglot;
mod registry_provenance;
mod reviewed;
mod reviewed_upstream_adapter;
mod semantic_retrieval;
mod strict_git;
mod strict_workspace;
mod upstream_crate;
mod upstream_git;
mod upstream_recovery;
mod verified;
mod verify;
mod wire;

pub use api_discovery::{
    RustApiDiscoveryError, RustApiDiscoveryReport, RustApiSuggestion, RustTargetRequirement,
    discover_rust_api_contracts,
};
pub use apply::{IntegrationError, IntegrationOptions, IntegrationResult, apply_integration};
pub use batch::{
    BatchRustError, BatchRustOptions, BatchRustResult, BatchStep, compose_verified_rust_batch,
};
pub use compatibility::{
    AdapterContract, CompatibilityError, CompatibilityFinding, CompatibilityLevel,
    CompatibilityPlan, IntegrationStrategy, SymbolCollision, TargetProfile, TestEvidence,
    plan_integration,
};
pub use contract_batch::{
    ContractBatchOptions, compose_contract_batch, compose_contract_batch_linked,
};
pub use contract_driven::{
    ContractDrivenOptions, ContractDrivenResult, compose_contract_behavioral,
    compose_contract_driven, compose_contract_from_discovery, reviewed_scalar_discovery_hints,
};
pub use dependencies::{
    DependencyEcosystem, DependencyInventory, DependencyKind, DependencyRequirement,
    LicenseDeclaration, RequirementStatus,
};
pub use external_discovery::{
    ExternalDiscoveryOptions, ExternalDiscoveryResult, PublicMetadataBudget, discover_external_rust,
};
pub use git_discovery::{
    GitDiscoveryReport, PublicComponentMetadata, discover_public_git,
    pin_public_component_metadata, search_public_component_metadata,
};
pub use polyglot::{
    ApplicationConcurrentCall, ApplicationPostgresContract, ApplicationPostgresTwoPhaseContract,
    ApplicationServiceSession, ApplicationSqliteContract, ApplicationStateTrace,
    ApplicationStateTransition, PolyglotComponent, PolyglotComponentEvidence, PolyglotContractCase,
    PolyglotError, PolyglotOptions, PolyglotPipelineCase, PolyglotResult, ServiceRequestRef,
    compose_verified_polyglot, compose_verified_polyglot_with_dependencies,
    validate_application_state_traces, verify_staged_application_pipeline,
    verify_staged_application_workflows,
};
pub use upstream_crate::{UpstreamCrateOptions, UpstreamCrateResult, verify_upstream_crate};
pub use upstream_git::{
    UpstreamGitOptions, UpstreamGitResult, verify_upstream_git, verify_upstream_git_candidates,
};
pub use upstream_recovery::{
    UpstreamRecoveryAttempt, UpstreamRecoveryCandidate, UpstreamRecoveryOptions,
    UpstreamRecoveryResult, recover_upstream_crate,
};
pub use verified::{
    VerifiedRustError, VerifiedRustOptions, VerifiedRustResult, compose_verified_rust,
};
pub use verify::{CapsuleVerification, VerificationError, VerifiedCapsule, verify_capsule};
pub use wire::{RustWiringError, RustWiringOptions, RustWiringResult, wire_rust_module};

pub use glue::{GlueApi, GlueContract, GlueExpr, GlueOptions, GlueType, render_glue, verify_glue};

mod schema_migration;
pub use schema_migration::{
    Column, ColumnType, DatabaseSchema, SchemaMigration, SchemaMigrationRequest, SqlDialect, Table,
    compile_schema_migration,
};

pub use polyglot::{PostgresSchemaContract, verify_postgres_schema};

mod api_bindings;
pub use api_bindings::{ApiBindings, ApiEndpoint, ApiMethod, ApiScalar, compile_api_bindings};

pub use api_bindings::append_list_binding;

mod json_adapter;
pub use json_adapter::{JsonAdapterField, compile_json_adapter};

pub use polyglot::{
    RelationalPostgresParticipant, RelationalPostgresTransaction,
    verify_relational_postgres_transaction,
};

mod native_abi;
pub use native_abi::{NativeAbiDraft, NativeAbiSpec, compile_native_abi};
mod semantic_fields;
pub use semantic_fields::{SemanticField, derive_semantic_mapping};

mod manifest_runtime;
pub use manifest_runtime::provision_verified_manifest;
mod polyglot_graph;
pub use git_discovery::{
    DiscoveryRejections, EntrypointIntentGuard, NpmReleaseTagHint, ProcessGitCandidate,
    ProcessGitDiscovery, ProcessProtocolHint, PublicDiscoveryCacheStats, SemanticCompatibility,
    StagedAcquisitionReport, current_contract_findings, current_semantic_compatibility,
    discover_capability_source_git, discover_npm_process_git,
    discover_npm_process_git_with_rejections, discover_npm_process_git_with_reviewed_tags,
    discover_public_process_git, discover_public_process_git_with_rejections,
    discover_pypi_process_git, discover_pypi_process_git_with_rejections,
    discover_reviewed_npm_process_git_context, discover_staged_process_git,
    scoped_entrypoint_contract, scoped_entrypoint_intent, with_public_discovery_cache,
};
pub use polyglot::{
    VerifiedProcessOutput, compose_verified_graph_with_dependencies,
    compose_verified_polyglot_graph, compose_verified_process_graph,
    preflight_verified_process_component, preflight_verified_process_outputs,
};
pub use polyglot_graph::{GraphField, PolyglotGraphNode};

mod owned_native_abi;
pub use owned_native_abi::{NativeValue, OwnedNativeAbiSpec, compile_owned_native_abi};

mod structured_native_abi;
pub use structured_native_abi::{
    StructuredNativeAbiSpec, WireField, WireSchema, compile_structured_native_abi,
};

pub use git_discovery::{
    PublicUnaryApi, inspect_public_unary_apis, inspect_python_text_list_source,
    inspect_unary_source, valid_javascript_entry, valid_python_entry,
};
pub use git_discovery::{RegistryRepositoryHint, registry_repository_hints};

pub use git_discovery::{
    discover_compact_javascript_description_git, discover_javascript_readme_predicate_git,
    discover_recent_python_description_git,
};

mod adapter_selection;
pub use adapter_selection::{
    AdapterCandidate, AdapterEvidence, AdapterKind, AdapterPlan, AdapterPolicy,
    CandidateAssessment, Language as AdapterLanguage, select_adapter,
};

mod adapter_evidence;
pub use adapter_evidence::{
    FfiAdapterReview, ProcessAdapterObservation, ProcessAdapterReview, ffi_adapter_fingerprint,
    observe_ffi_adapter, observe_process_adapter,
};

pub use adapter_evidence::{PortableArtifactMeasurement, measure_portable_artifacts};
