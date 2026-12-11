//! Dependency-aware execution scheduler for Composer architecture plans.
//!
//! The scheduler routes architecture decisions into one of three engine families:
//! source, integration, and verifier. It never invents repository paths, contract
//! tests, inventories, credentials, or runtime images. Concrete execution requires
//! typed bindings supplied in a bounded manifest.

mod application_layout;
mod capability_gap;
pub use application_layout::{
    InferredApplicationLayout, infer_application_layout, infer_calibrated_application_layout,
    infer_staged_application_layout,
};
mod application_reference;
mod assisted;
mod atomic_requirements;
pub use atomic_requirements::{
    AtomicRequirements, RequirementAtom, RequirementKind, decompose_requirements,
    decompose_requirements_hybrid, decompose_requirements_staged,
};
mod autonomous_sources;
mod discovered_pipeline;
mod transport;
mod unary_library_process;
pub use discovered_pipeline::construct_discovered_pipeline_with_model;
pub use discovered_pipeline::{
    DiscoveredPipelineRequest, DiscoveredSourceReview, construct_discovered_pipeline,
};
pub use unary_library_process::{LibraryProcessInterface, LibraryScalar};
mod explicit_languages;
pub use application_reference::{
    ApplicationContractDraft, ExtractedApplicationModel, derive_application_contract,
    extract_application_model,
};
pub use autonomous_sources::discover_requirement_sources;
mod context;
mod contract_draft;
pub use contract_draft::{BehavioralContractDraft, DraftExample, draft_behavioral_contract};
mod core_import;
mod core_sources;
mod engineering_memory;
mod executor;
mod glue;
mod glue_search;
mod model;
mod portable_execution_binding;
mod reference_contract;
mod requirement_compile;
pub use requirement_compile::{
    ApplicationSourceDraft, CompiledRequirement, compile_application_requirement,
    draft_application_sources,
};
mod scheduler;
mod spec_extract;
pub use reference_contract::{
    ReferenceCase, ReferenceContract, ReferenceCorrection, derive_reference_contract,
};
pub use spec_extract::{
    ExtractedSpecification, extract_calibrated_spec, extract_catalog_spec, extract_composed_spec,
    extract_deep_spec, extract_reference_spec,
};

pub use model::{
    BindingManifest, BindingRule, BindingSelector, DecisionBinding, DecisionExecutionRecord,
    DecisionExecutionStatus, EXECUTION_SCHEMA_VERSION, EngineEvidence, EngineFamily, EngineKind,
    EvidenceAssurance, ExecutionOutcome, ExecutionSummary, MAX_BINDING_RULES,
    MAX_ENGINE_EXECUTIONS, RepairAttempt, SchedulerOptions,
};
pub use scheduler::{
    ApplicationPipelineContract, AtomicArchitectureResult, BindingRequest, OrchestrationError,
    RegeneratedExecution, binding_requests, derive_discovery_repairs, execute_architecture,
    execute_architecture_with_memory, execute_architecture_with_model,
    execute_architecture_with_regeneration, execute_architecture_with_repair,
    execute_atomic_architecture, execute_atomic_architecture_with_pipeline, route_family,
};

pub use assisted::{
    AssistedComposition, BindingCandidate, BindingChoice, CompositionModel, HttpCompositionModel,
    InferredComponentQuery, InferredFullstackDraft, IntentCapability, IntentProposal,
    ModelProvider, compose_assisted, compose_imported_assisted, compose_inferred_assisted,
    draft_inferred_fullstack, infer_architecture, infer_reviewed_component_query,
    propose_architecture_regeneration,
};

pub use context::{BindingContext, ContractContext, SourceContext, derive_candidates};

pub use glue::compose_glue;
pub use glue_search::{compose_glue_search, synthesize_glue};

pub use core_import::{CorePlanImport, import_core_plan};

pub use core_sources::{CoreSourceReport, acquire_core_sources, derive_core_source_candidates};

pub use requirement_compile::{FullstackDraft, draft_fullstack_application};

mod relational;
pub use relational::computed::{
    ComputedField, ComputedOperation, ComputedRelationalModel,
    draft_computed_relational_application,
};
pub use relational::evidence::{EvidenceRelationalDraft, draft_evidence_relational};
pub use relational::typed_declarations::{
    TypedComputedDraft, TypedDeclarationDraft, draft_typed_computed_relational,
    draft_typed_relational,
};
mod relational_workflow;
pub use relational::{
    AggregateKind, BusinessRule, Comparison, ForeignKey, RelationalModel,
    draft_relational_application,
};
pub use relational_workflow::{WorkflowDraft, WorkflowPlan, compile_workflow, infer_workflow};

pub use relational::{
    InferredRelationalDraft, draft_inferred_relational, draft_inferred_relational_with_feedback,
};

pub use relational::{RelationalEvolution, RelationalEvolutionPlan, compile_relational_evolution};

mod relational_publication;
pub use relational_publication::{RelationalBuildContract, tune_verified_relational};

mod relational_transaction;
pub use relational_transaction::{
    GeneratedRelationalParticipant, GeneratedRelationalTransaction,
    verify_generated_relational_transaction,
};

mod semantic_polyglot;
pub use semantic_polyglot::{
    InferredSemanticAdapterEdge, SemanticAdapterEdge, compose_inferred_semantic_polyglot,
    compose_semantic_polyglot,
};

pub use relational::{draft_postgres_aggregate_candidate, draft_postgres_relational_application};

mod semantic_inference;
pub use semantic_inference::{
    DescribedField, SemanticMappingDraft, infer_semantic_fields, infer_semantic_projection,
};

mod distributed_relational_publication;
pub use distributed_relational_publication::{
    DistributedRelationalBuild, DistributedRelationalParticipant,
};

mod inferred_batch;
pub use inferred_batch::{
    InferredBatchSlot, compose_discovered_requirements_batch, compose_inferred_batch,
    discover_requirement_components, infer_batch_plan,
};

mod inferred_interfaces;
pub use inferred_interfaces::{ComponentInterface, InterfaceDraft, infer_component_interfaces};

mod interface_batch;
pub use interface_batch::compose_interface_batch;

mod candidate_choice;
mod construction_timing;
mod inspection_cache;
mod native_construction;
pub use native_construction::{construct_verified_relational, construct_verified_tuned_relational};

mod fullstack_publication;
pub use native_construction::construct_verified_fullstack;

mod reviewed_construction;
pub use native_construction::construct_verified_upstream;
pub use reviewed_construction::ReviewedConstruction;

mod architecture_expansion;
mod architecture_restructure;
mod construction_repair;
mod http_pipeline;
mod unified_construction;
pub use unified_construction::{
    StageCandidate, UnifiedBuild, UnifiedStage, UpstreamStateInput, construct_verified_auto,
    construct_verified_expand, construct_verified_http, construct_verified_repair,
    construct_verified_restructure, construct_verified_unified, select_construction_stages,
};

mod local_deployment;
pub use local_deployment::{deploy_verified_bundle, run_local_deployment};

mod oci_deployment;
pub use oci_deployment::run_oci_deployment;

mod pg_replica_pool;
pub use pg_replica_pool::{run_postgres_pool, run_postgres_pool_bounded};

mod registry_polyglot;
pub use registry_polyglot::{
    DiscoveredPolyglotRequest, ReviewedPolyglotPackage, compose_discovered_polyglot,
    discover_polyglot_requirements,
};

mod inferred_polyglot_graph;
pub use inferred_polyglot_graph::{ReviewedProcessInterface, construct_inferred_polyglot_graph};
mod discovered_polyglot_graph;
mod library_process;
pub use discovered_polyglot_graph::{
    CapsulePreparationRequest, DiscoveredGraphRequest, DiscoverySlot, ReviewedSourceApproval,
    ReviewedSourceBundle, construct_discovered_polyglot_graph, discover_graph_component_candidates,
    prepare_discovered_capsule,
};
pub use library_process::{CallableDraftRequest, draft_prepared_callable};

mod record_pipeline;
pub use unified_construction::construct_verified_record_application;

mod native_abi_polyglot;
pub use native_abi_polyglot::{
    NativeAbiStage, StructuredNativeAbiStage, compose_native_abi_polyglot,
    compose_structured_native_abi_polyglot,
};

mod inferred_structured_graph;
pub use inferred_structured_graph::{
    StructuredGraphCandidate, StructuredGraphCase, StructuredGraphField,
    StructuredGraphImplementation, StructuredGraphRequest, StructuredGraphSlot,
    construct_inferred_structured_graph,
};

pub use autonomous_sources::discover_requirement_sources_with_apis;

mod adapter_dispatch;
pub use adapter_dispatch::{dispatch_discovered_adapter, dispatch_reviewed_adapter};

pub use portable_execution_binding::{
    PortableBindingError, PortableExecutionBinding, PortableExecutionLedger,
    PortableExecutionReceipt, PortableImplementationIdentity,
};

pub use portable_execution_binding::DurablePortableExecutionLedger;

mod portable_scheduler;
pub use portable_scheduler::{
    PortableScheduleError, PortableScheduler, PortableStage, PortableStageInput,
    PortableStageStatus,
};

pub use portable_scheduler::{
    PortableAdapterFailure, PortableDriveError, PortableWorkerAdapter, portable_case_sha256,
};

mod isolated_worker_adapter;
pub use isolated_worker_adapter::IsolatedWorkerAdapter;
