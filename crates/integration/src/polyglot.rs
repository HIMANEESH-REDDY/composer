//! Verified cross-language composition through an explicit JSON process boundary.
//!
//! This module deliberately does not transplant foreign source into the target or
//! infer an ABI. Reviewed Feature Capsules remain byte-for-byte hash verified,
//! each component is executed only in a caller-selected immutable local Docker
//! image with networking disabled by default. Explicitly reviewed service
//! cohorts may use a disposable isolated internal bridge; no host ports.
//! The assembled output is published only
//! after every declared contract case passes.

use std::{
    collections::{BTreeSet, HashSet},
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use composer_intelligence::{SourceLanguage, analyze_repository};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::{VerificationError, verify_capsule};

const MAX_COMPONENTS: usize = 5;
const MAX_CASES_PER_COMPONENT: usize = 32;
const MAX_PIPELINE_CASES: usize = 32;
const MAX_CONTRACT_BYTES: usize = 1024 * 1024;
const CONTRACT_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolyglotContractCase {
    pub input: serde_json::Value,
    pub expected_output: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolyglotPipelineCase {
    pub input: serde_json::Value,
    pub expected_output: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolyglotComponent {
    pub capsule_root: PathBuf,
    pub language: SourceLanguage,
    /// Relative to the capsule's source/ directory. Rust components use
    /// Cargo.toml; interpreted/Go components use their executable source file.
    pub entrypoint: PathBuf,
    /// Exact local Docker image ID, e.g. sha256:<64 lowercase hex chars>.
    /// Tags are intentionally rejected because they are mutable.
    pub runtime_image_id: String,
    pub contract_cases: Vec<PolyglotContractCase>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolyglotOptions {
    pub components: Vec<PolyglotComponent>,
    pub pipeline_cases: Vec<PolyglotPipelineCase>,
    pub target_root: PathBuf,
    pub output_root: PathBuf,
    pub license_reviewed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolyglotComponentEvidence {
    pub capability_id: String,
    pub capsule_id: String,
    pub language: SourceLanguage,
    pub entrypoint: PathBuf,
    pub runtime_image_id: String,
    pub contract_cases_passed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolyglotResult {
    pub output_root: PathBuf,
    pub languages: Vec<SourceLanguage>,
    pub components: Vec<PolyglotComponentEvidence>,
    pub pipeline_cases_passed: usize,
    pub evidence_path: PathBuf,
    pub target_regression_tests_executed: bool,
    pub status: String,
}

#[derive(Debug, Error)]
pub enum PolyglotError {
    #[error("source/license review must be explicitly asserted")]
    ReviewRequired,
    #[error("2 to {MAX_COMPONENTS} components are required")]
    ComponentCount,
    #[error("at least two distinct runtime language families are required")]
    DistinctLanguagesRequired,
    #[error("at least one end-to-end pipeline contract is required")]
    MissingPipelineContract,
    #[error("pipeline contract exceeds the {MAX_PIPELINE_CASES}-case limit")]
    TooManyPipelineCases,
    #[error("component {0} has no contract cases")]
    MissingContract(String),
    #[error("component {component} exceeds the {MAX_CASES_PER_COMPONENT}-case limit")]
    TooManyCases { component: String },
    #[error("duplicate capability ID: {0}")]
    DuplicateCapability(String),
    #[error("unsafe capability ID in capsule manifest: {0}")]
    UnsafeCapabilityId(String),
    #[error("source language is analyzable but not supported by the polyglot runtime: {0:?}")]
    UnsupportedRuntimeLanguage(SourceLanguage),
    #[error("unsupported polyglot entrypoint for {language:?}: {path}")]
    InvalidEntrypoint {
        language: SourceLanguage,
        path: PathBuf,
    },
    #[error("entrypoint is not included as a hash-verified capsule source file: {0}")]
    EntrypointNotVerified(PathBuf),
    #[error("runtime image must be an exact local sha256 image ID")]
    MutableRuntimeImage,
    #[error("target directory does not exist: {0}")]
    MissingTarget(PathBuf),
    #[error("output already exists: {0}")]
    OutputExists(PathBuf),
    #[error("target already contains .composer/polyglot state: {0}")]
    ExistingPolyglotState(PathBuf),
    #[error("invalid output path: {0}")]
    InvalidOutput(String),
    #[error("target contains an unsupported symlink: {0}")]
    TargetSymlink(PathBuf),
    #[error("target copy exceeded safety limits")]
    TargetCopyLimit,
    #[error("capsule verification failed: {0}")]
    Capsule(#[from] VerificationError),
    #[error("repository analysis failed: {0}")]
    Analysis(#[from] composer_intelligence::AnalysisError),
    #[error("Docker verification failed: {0}")]
    Docker(String),
    #[error("contract case {case_index} failed for {capability_id}: {reason}")]
    ContractFailed {
        capability_id: String,
        case_index: usize,
        reason: String,
    },
    #[error("contract case {case_index} failed for {capability_id}: {reason}")]
    OutputMismatch {
        capability_id: String,
        case_index: usize,
        reason: String,
    },
    #[error("filesystem operation failed: {0}")]
    Filesystem(#[from] std::io::Error),
    #[error("JSON evidence failed: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum RuntimeFamily {
    Native,
    Rust,
    Python,
    Node,
    Go,
}

/// Compose multiple reviewed Feature Capsules into a new application tree.
///
/// The original target and capsules are never modified. The target is copied to
/// a temporary sibling directory, capsule bytes are reverified after staging,
/// and every component's explicit JSON contract is tested in a restricted,
/// network-disabled Docker container. Only then is the temporary tree renamed
/// to the requested output.
pub fn compose_verified_polyglot(
    options: &PolyglotOptions,
) -> Result<PolyglotResult, PolyglotError> {
    compose_verified_polyglot_with_dependencies(options, &[])
}

/// Opt-in operator-reviewed dependency closures; the original no-dependency
/// API remains unchanged. No dependency package is installed on the host.
pub fn compose_verified_polyglot_with_dependencies(
    options: &PolyglotOptions,
    requests: &[crate::PolyglotDependencyRequest],
) -> Result<PolyglotResult, PolyglotError> {
    compose_graph_inner(options, requests, None, false)
}
/// Graph execution with the upstream reviewed dependency closure path.
pub fn compose_verified_graph_with_dependencies(
    options: &PolyglotOptions,
    requests: &[crate::PolyglotDependencyRequest],
    graph: &[crate::PolyglotGraphNode],
) -> Result<PolyglotResult, PolyglotError> {
    compose_graph_inner(options, requests, Some(graph), false)
}
/// Execute an explicit reviewed acyclic graph through the same isolated runner.
/// Every graph case independently checks every node output before publication.
pub fn compose_verified_polyglot_graph(
    options: &PolyglotOptions,
    graph: &[crate::PolyglotGraphNode],
) -> Result<PolyglotResult, PolyglotError> {
    compose_graph_inner(options, &[], Some(graph), false)
}
/// Independently verified process graph; one language family is permitted.
/// This is not a polyglot acceptance claim. All other gates are identical.
pub fn compose_verified_process_graph(
    options: &PolyglotOptions,
    graph: &[crate::PolyglotGraphNode],
) -> Result<PolyglotResult, PolyglotError> {
    compose_graph_inner(options, &[], Some(graph), true)
}
impl From<String> for PolyglotError {
    fn from(reason: String) -> Self {
        Self::ContractFailed {
            capability_id: "cross-language-graph".into(),
            case_index: 0,
            reason,
        }
    }
}
/// Preflight a caller-approved component without publishing an application.
pub fn preflight_verified_process_component(
    component: &PolyglotComponent,
    work: &Path,
) -> Result<(), PolyglotError> {
    preflight_process_inner(component, work, |_| {})
}

/// One actual JSON output, read once and checked against a reviewed case.
/// This is not a native CV01 frame or a grant of execution authority.
#[derive(Debug)]
pub struct VerifiedProcessOutput {
    pub case_index: usize,
    pub raw_json: Vec<u8>,
    pub value: serde_json::Value,
}

/// Same existing caller-approved isolated preflight. Retains bounded output
/// bytes only if every case passes. No application publication.
pub fn preflight_verified_process_outputs(
    component: &PolyglotComponent,
    work: &Path,
) -> Result<Vec<VerifiedProcessOutput>, PolyglotError> {
    let mut outputs = Vec::new();
    preflight_process_inner(component, work, |output| outputs.push(output))?;
    Ok(outputs)
}

fn preflight_process_inner(
    component: &PolyglotComponent,
    work: &Path,
    mut capture: impl FnMut(VerifiedProcessOutput),
) -> Result<(), PolyglotError> {
    if component.contract_cases.is_empty() {
        return Err(PolyglotError::MissingContract(
            component.capsule_root.display().to_string(),
        ));
    }
    if component.contract_cases.len() > MAX_CASES_PER_COMPONENT {
        return Err(PolyglotError::TooManyCases {
            component: component.capsule_root.display().to_string(),
        });
    }
    for case in &component.contract_cases {
        if serde_json::to_vec(&case.input)?.len() > MAX_CONTRACT_BYTES
            || serde_json::to_vec(&case.expected_output)?.len() > MAX_CONTRACT_BYTES
        {
            return Err(PolyglotError::ContractFailed {
                capability_id: "candidate-preflight".into(),
                case_index: 0,
                reason: "contract exceeds size budget".into(),
            });
        }
    }
    let verified = verify_capsule(&component.capsule_root)?;
    let id = &verified.manifest.capability_id;
    validate_capability_id(id)?;
    validate_component(component, &verified)?;
    validate_image_id(&component.runtime_image_id)?;
    verify_local_image_id(&component.runtime_image_id)?;
    fs::create_dir(work)?;
    let runtime = work.join("runtime");
    materialize_runtime_tree(&verified, &runtime)?;
    for (i, case) in component.contract_cases.iter().enumerate() {
        capture(run_contract_case_captured(
            id,
            component,
            &runtime,
            work,
            i + 1,
            case,
            None,
        )?);
    }
    Ok(())
}
fn compose_graph_inner(
    options: &PolyglotOptions,
    requests: &[crate::PolyglotDependencyRequest],
    graph: Option<&[crate::PolyglotGraphNode]>,
    allow_single_runtime: bool,
) -> Result<PolyglotResult, PolyglotError> {
    use crate::polyglot_dependencies::{prepare, validate_requests};
    use sha2::{Digest, Sha256};
    validate_options_with_limit(
        options,
        if graph.is_some() {
            crate::polyglot_graph::MAX_GRAPH_COMPONENTS
        } else {
            MAX_COMPONENTS
        },
        allow_single_runtime,
    )?;
    validate_requests(options, requests)?;
    let family_count = options
        .components
        .iter()
        .map(|c| runtime_family(c.language))
        .collect::<BTreeSet<_>>()
        .len();
    let sorted = if let Some(nodes) = graph {
        let sorted = crate::polyglot_graph::order(nodes, options.components.len())?;
        if nodes.len() * options.pipeline_cases.len() > 128 {
            return Err("graph case execution budget exceeds 128".to_owned().into());
        }
        for case in &options.pipeline_cases {
            crate::polyglot_graph::validate_binding_contracts(
                nodes,
                &case.input,
                &case.expected_output,
                |id| &options.components[id].contract_cases,
            )?;
        }
        Some(sorted)
    } else {
        None
    };

    let target = options.target_root.canonicalize()?;
    let parent = options
        .output_root
        .parent()
        .ok_or_else(|| PolyglotError::InvalidOutput("output needs an existing parent".into()))?
        .canonicalize()?;
    let name = options
        .output_root
        .file_name()
        .ok_or_else(|| PolyglotError::InvalidOutput("output needs a directory name".into()))?;
    if !matches!(
        options.output_root.components().next_back(),
        Some(Component::Normal(_))
    ) {
        return Err(PolyglotError::InvalidOutput(
            "output must end with a normal directory name".into(),
        ));
    }
    let output = parent.join(name);
    if output.exists() {
        return Err(PolyglotError::OutputExists(output));
    }
    if output.starts_with(&target) || target.starts_with(&output) {
        return Err(PolyglotError::InvalidOutput(
            "output cannot overlap the source target".into(),
        ));
    }

    let staging = parent.join(format!(
        ".composer-polyglot-{}.tmp",
        Uuid::new_v4().simple()
    ));
    if staging.exists() {
        return Err(PolyglotError::OutputExists(staging));
    }

    let result = (|| {
        copy_target_tree(&target, &staging)?;

        let polyglot_root = staging.join(".composer").join("polyglot");
        let component_root = polyglot_root.join("components");
        fs::create_dir_all(&component_root)?;

        let mut capability_ids = HashSet::new();
        let mut evidence = Vec::new();
        let mut prepared_components = Vec::<(String, PathBuf, PathBuf, Option<PathBuf>)>::new();
        let mut dependency_evidence = Vec::new();
        let mut languages = BTreeSet::new();

        for (component_index, component) in options.components.iter().enumerate() {
            let verified = verify_capsule(&component.capsule_root)?;
            let capability_id = verified.manifest.capability_id.clone();
            validate_capability_id(&capability_id)?;
            if !capability_ids.insert(capability_id.clone()) {
                return Err(PolyglotError::DuplicateCapability(capability_id));
            }

            validate_component(component, &verified)?;
            let source_graph = analyze_repository(&verified.root.join("source"))?;
            if !source_graph.summary.languages.contains(&component.language) {
                return Err(PolyglotError::InvalidEntrypoint {
                    language: component.language,
                    path: component.entrypoint.clone(),
                });
            }

            verify_local_image_id(&component.runtime_image_id)?;

            let staged_component = component_root.join(&capability_id);
            let staged_capsule = staged_component.join("capsule");
            fs::create_dir_all(&staged_capsule)?;
            copy_verified_capsule(&verified, &staged_capsule)?;
            let staged_verified = verify_capsule(&staged_capsule)?;
            if staged_verified.verification.manifest_sha256 != verified.verification.manifest_sha256
            {
                return Err(PolyglotError::Capsule(VerificationError::HashMismatch(
                    PathBuf::from("manifest.json"),
                )));
            }

            let runtime_root = staged_component.join("runtime");
            materialize_runtime_tree(&staged_verified, &runtime_root)?;
            let dependency_root = if let Some(request) = requests
                .iter()
                .find(|r| r.component_index == component_index)
            {
                let root = staged_component.join("reviewed-dependencies");
                let report = prepare(request, &root, &runtime_root, &component.runtime_image_id)?;
                dependency_evidence.push(serde_json::json!({
                    "component_index": component_index, "capability_id": capability_id,
                    "runtime_image_id": component.runtime_image_id,
                    "resolution_sha256": format!("{:x}", Sha256::digest(serde_json::to_vec(&report)?)),
                    "resolution": report
                }));
                Some(root)
            } else {
                None
            };
            languages.insert(component.language);
            prepared_components.push((
                capability_id.clone(),
                runtime_root,
                staged_component.clone(),
                dependency_root,
            ));
            evidence.push(PolyglotComponentEvidence {
                capability_id,
                capsule_id: verified.manifest.capsule_id.clone(),
                language: component.language,
                entrypoint: component.entrypoint.clone(),
                runtime_image_id: component.runtime_image_id.clone(),
                contract_cases_passed: component.contract_cases.len(),
            });
        }

        // Resolve and stage every component before executing any application code.
        // A conflict in a later component cannot leave earlier contracts executed.
        let dependency_graph = crate::polyglot_dependencies::closure_graph(
            &prepared_components
                .iter()
                .map(|p| p.0.clone())
                .collect::<Vec<_>>(),
            &dependency_evidence,
        )?;
        for (component, (capability_id, runtime_root, staged_component, dependency_root)) in
            options.components.iter().zip(prepared_components.iter())
        {
            for (index, case) in component.contract_cases.iter().enumerate() {
                run_contract_case(
                    capability_id,
                    component,
                    runtime_root,
                    staged_component,
                    index + 1,
                    case,
                    dependency_root.as_deref(),
                )?;
            }
        }

        for (pipeline_index, pipeline_case) in options.pipeline_cases.iter().enumerate() {
            if let (Some(nodes), Some(order)) = (graph, sorted.as_ref()) {
                crate::polyglot_graph::execute(
                    nodes,
                    order,
                    &pipeline_case.input,
                    &pipeline_case.expected_output,
                    |id, input| {
                        let (capability_id, runtime_root, staged_component, dependency_root) =
                            &prepared_components[id];
                        execute_component_in_mode_with_dependencies(
                            capability_id,
                            &options.components[id],
                            runtime_root,
                            &staged_component.join(format!(
                                "graph-{}-node-{}",
                                pipeline_index + 1,
                                id
                            )),
                            pipeline_index + 1,
                            input,
                            (ComponentMode::Stateless, dependency_root.as_deref()),
                        )
                    },
                )?;
                continue;
            }
            let mut current = pipeline_case.input.clone();
            for (step_index, (component, prepared)) in options
                .components
                .iter()
                .zip(prepared_components.iter())
                .enumerate()
            {
                let (capability_id, runtime_root, staged_component, dependency_root) = prepared;
                current = execute_component_in_mode_with_dependencies(
                    capability_id,
                    component,
                    runtime_root,
                    &staged_component.join(format!(
                        "pipeline-{}-step-{}",
                        pipeline_index + 1,
                        step_index + 1
                    )),
                    pipeline_index + 1,
                    &current,
                    (ComponentMode::Stateless, dependency_root.as_deref()),
                )?;
            }
            if current != pipeline_case.expected_output {
                return Err(PolyglotError::OutputMismatch {
                    capability_id: "cross-language-pipeline".into(),
                    case_index: pipeline_index + 1,
                    reason: format!(
                        "expected final output {}, got {}",
                        pipeline_case.expected_output, current
                    ),
                });
            }
        }

        let languages = languages.into_iter().collect::<Vec<_>>();
        let evidence_path = polyglot_root.join("evidence.json");
        fs::write(
            &evidence_path,
            serde_json::to_vec_pretty(&serde_json::json!({
                "schema_version": 1,
                "kind": if family_count==1 {"verified_single_runtime_process_graph_bundle"}else if graph.is_some(){"verified_polyglot_graph_bundle"}else{"verified_polyglot_pipeline_bundle"},
                "runtime_family_count":family_count,
                "polyglot_verified":family_count>=2,
                                "status": if family_count==1 {"verified_single_runtime_graph_contracts"}else if graph.is_some(){"verified_cross_language_graph_contracts"}else{"verified_cross_language_pipeline_contracts"},
                "process_graph": graph,
                "all_graph_node_outputs_independently_verified": graph.is_some(),
                "target_source": target,
                "target_regression_tests_executed": false,
                "component_contracts_verified": true,
                "pipeline_cases_passed": options.pipeline_cases.len(),
                "published_only_after_every_component_and_pipeline_contract_passed": true,
                "sandbox": {
                    "runtime_images": "exact_local_sha256_ids",
                    "network": "none",
                    "read_only_root": true,
                    "capabilities": "all_dropped",
                    "no_new_privileges": true,
                    "memory_mb": 512,
                    "cpus": 1,
                    "pids": 64,
                    "timeout_seconds_per_case": CONTRACT_TIMEOUT.as_secs()
                },
                "languages": languages,
                "components": evidence,
                "reviewed_dependency_closures": dependency_evidence,
                "dependency_graph": if graph.is_some(){serde_json::json!(graph)}else{dependency_graph.clone()},
                "native_dependency_graph": dependency_graph,
            }))?,
        )?;

        fs::rename(&staging, &output)?;
        Ok(PolyglotResult {
            output_root: output.clone(),
            languages,
            components: evidence,
            pipeline_cases_passed: options.pipeline_cases.len(),
            evidence_path: output.join(".composer/polyglot/evidence.json"),
            target_regression_tests_executed: false,
            status: if family_count == 1 {
                "verified_single_runtime_graph_contracts"
            } else if graph.is_some() {
                "verified_cross_language_graph_contracts"
            } else {
                "verified_cross_language_pipeline_contracts"
            }
            .into(),
        })
    })();

    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

/// An independently authored transition. Input is {"state": previous actual
/// state, "operation": operation}. Output must equal the full reviewed
/// {"state": ..., "result": ...} expectation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationStateTransition {
    pub group_index: usize,
    pub component_index: usize,
    pub operation: serde_json::Value,
    pub expected_state: serde_json::Value,
    pub expected_result: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationStateTrace {
    pub initial_state: serde_json::Value,
    pub transitions: Vec<ApplicationStateTransition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<ApplicationSqliteContract>,
}

/// A disposable SQLite key/value store, independently read after the trace.
/// The observer is a fixed verifier-owned script, not application code.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationSqliteContract {
    pub python_image_id: String,
    pub expected_rows: std::collections::BTreeMap<String, i64>,
    /// Optional simultaneous requests after sequential transitions.
    /// Each receives its own immutable request; no implicit state merge.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub concurrent_calls: Vec<ApplicationConcurrentCall>,
    /// Two to four reviewed processes, each serving multiple separately dispatched requests.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub persistent_sessions: Vec<ApplicationServiceSession>,
    /// Optional exact partition of requests into ordered dependency waves.
    /// Zero-based indices; each wave waits for all prior responses to verify.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_request_waves: Vec<Vec<ServiceRequestRef>>,
    /// Explicit opt-in to a disposable internal Docker bridge for sessions.
    /// No arbitrary network IDs, host ports or external networks are accepted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub private_service_network: bool,
    /// Optional disposable PostgreSQL database for the private service cohort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postgres: Option<ApplicationPostgresContract>,
}

/// A fixed, independently observed key/value table in a fresh PostgreSQL 16+
/// database. No caller SQL, existing database URL or production credentials.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationPostgresContract {
    pub image_id: String,
    pub expected_rows: std::collections::BTreeMap<String, i64>,
    /// Optional verifier-owned, bounded PostgreSQL two-phase transaction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub two_phase: Option<ApplicationPostgresTwoPhaseContract>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationPostgresTwoPhaseContract {
    pub second_image_id: String,
    pub first_delta: i64,
    pub second_delta: i64,
    pub expected_first: i64,
    pub expected_second: i64,
    /// Controlled failure before the second PREPARE. This must fail publication
    /// after independently checking that neither database committed.
    #[serde(default)]
    pub inject_failure_after_first_prepare: bool,
    /// Resume from the persisted journal after the primary COMMIT.
    /// The independent subprocess acceptance exercises abrupt termination.
    #[serde(default)]
    pub inject_interruption_after_first_commit: bool,
}

/// A single request to a reviewed component in a concurrent database batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationConcurrentCall {
    pub group_index: usize,
    pub component_index: usize,
    pub input: serde_json::Value,
    pub expected_output: serde_json::Value,
}

/// A bounded, network-disabled request/response session with one process.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationServiceSession {
    pub group_index: usize,
    pub component_index: usize,
    pub requests: Vec<PolyglotContractCase>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceRequestRef {
    pub session_index: usize,
    pub request_index: usize,
}

fn validate_service_request_waves(
    sessions: &[ApplicationServiceSession],
    waves: &[Vec<ServiceRequestRef>],
) -> Result<(), PolyglotError> {
    if waves.is_empty() {
        return Ok(());
    }
    let invalid = || {
        PolyglotError::InvalidOutput(
            "service waves must cover every request exactly once in per-session order".into(),
        )
    };
    if sessions.is_empty() || waves.len() > 16 {
        return Err(invalid());
    }
    let mut next = vec![0usize; sessions.len()];
    for wave in waves {
        if wave.is_empty() || wave.len() > sessions.len() {
            return Err(invalid());
        }
        let mut used = std::collections::BTreeSet::new();
        for request in wave {
            let i = request.session_index;
            let Some(session) = sessions.get(i) else {
                return Err(invalid());
            };
            if !used.insert(i)
                || request.request_index != next[i]
                || request.request_index >= session.requests.len()
            {
                return Err(invalid());
            }
            next[i] += 1;
        }
    }
    if next
        .iter()
        .zip(sessions)
        .any(|(n, s)| *n != s.requests.len())
    {
        return Err(invalid());
    }
    Ok(())
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The verifier creates and owns this network; callers cannot select one.
/// Docker itself and the local host are trusted infrastructure.
struct PrivateServiceNetwork {
    id: String,
    subnet: String,
}
impl PrivateServiceNetwork {
    fn create() -> Result<Self, PolyglotError> {
        let name = format!("composer-private-services-{}", Uuid::new_v4().simple());
        let output = Command::new("docker")
            .args([
                "network",
                "create",
                "--driver",
                "bridge",
                "--internal",
                "--ipv6=false",
                "--opt",
                "com.docker.network.bridge.gateway_mode_ipv4=isolated",
                "--opt",
                "com.docker.network.bridge.enable_icc=true",
                &name,
            ])
            .output()?;
        if !output.status.success() {
            return Err(PolyglotError::Docker(
                "could not create isolated internal service bridge".into(),
            ));
        }
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            // The generated name belongs to this successful create call.
            let _ = Command::new("docker")
                .args(["network", "rm", &name])
                .output();
            return Err(PolyglotError::Docker(
                "invalid created network identity".into(),
            ));
        }
        let mut network = Self {
            id,
            subnet: String::new(),
        };
        let output = Command::new("docker")
            .args(["network", "inspect", &network.id])
            .output()?;
        if !output.status.success() {
            return Err(PolyglotError::Docker(
                "private network inspection failed".into(),
            ));
        }
        let inspected: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        let n = &inspected[0];
        if n["Id"] != network.id
            || n["Name"] != name
            || n["Driver"] != "bridge"
            || n["Scope"] != "local"
            || n["Internal"] != true
            || n["EnableIPv6"] != false
            || n["Options"]["com.docker.network.bridge.gateway_mode_ipv4"] != "isolated"
            || n["Options"]["com.docker.network.bridge.enable_icc"] != "true"
            || n["Containers"].as_object().is_none_or(|c| !c.is_empty())
        {
            return Err(PolyglotError::Docker(
                "private network isolation policy not satisfied".into(),
            ));
        }
        let configs = n["IPAM"]["Config"]
            .as_array()
            .ok_or_else(|| PolyglotError::Docker("missing private IPv4 subnet".into()))?;
        if configs.len() != 1 {
            return Err(PolyglotError::Docker(
                "unexpected private subnet count".into(),
            ));
        }
        let subnet = configs[0]["Subnet"]
            .as_str()
            .ok_or_else(|| PolyglotError::Docker("missing private subnet CIDR".into()))?;
        let (addr, prefix) = subnet
            .split_once('/')
            .ok_or_else(|| PolyglotError::Docker("invalid private subnet".into()))?;
        let address = addr
            .parse::<std::net::Ipv4Addr>()
            .map_err(|_| PolyglotError::Docker("invalid private IPv4 subnet".into()))?;
        let prefix = prefix
            .parse::<u8>()
            .map_err(|_| PolyglotError::Docker("invalid private IPv4 prefix".into()))?;
        if !address.is_private() || !(16..=30).contains(&prefix) {
            return Err(PolyglotError::Docker(
                "private bridge requires a bounded private IPv4 CIDR".into(),
            ));
        }
        network.subnet = format!("{address}/{prefix}");
        Ok(network)
    }
    fn remove(mut self) -> Result<(), PolyglotError> {
        let output = Command::new("docker")
            .args(["network", "rm", &self.id])
            .output()?;
        if !output.status.success() {
            return Err(PolyglotError::Docker(
                "owned private network cleanup failed".into(),
            ));
        }
        self.id.clear();
        Ok(())
    }
}
impl Drop for PrivateServiceNetwork {
    fn drop(&mut self) {
        if !self.id.is_empty() {
            let _ = Command::new("docker")
                .args(["network", "rm", &self.id])
                .output();
        }
    }
}

/// Owns a fresh PostgreSQL process, with all storage in a bounded tmpfs.
/// The privileged observer stays inside the database container; services
/// receive only an ephemeral non-owner role with row-level DML permissions.
struct DisposablePostgres {
    name: String,
    password: String,
}
impl DisposablePostgres {
    fn start(image: &str, network: &PrivateServiceNetwork) -> Result<Self, PolyglotError> {
        Self::start_as(image, network, "composer-db")
    }
    fn start_as(
        image: &str,
        network: &PrivateServiceNetwork,
        alias: &str,
    ) -> Result<Self, PolyglotError> {
        if !matches!(alias, "composer-db" | "composer-db-secondary") {
            return Err(PolyglotError::InvalidOutput(
                "unreviewed database alias".into(),
            ));
        }
        validate_image_id(image)?;
        verify_local_image_id(image)?;
        let db = Self {
            name: format!("composer-postgres-{}", Uuid::new_v4().simple()),
            password: Uuid::new_v4().simple().to_string(),
        };
        let out=Command::new("docker").args([
            "run","-d","--rm","--pull=never","--name",&db.name,
            "--network",&network.id,"--network-alias",alias,"--dns","127.0.0.1",
            "--read-only","--cap-drop=ALL","--security-opt=no-new-privileges",
            "--user","70:70","--memory=256m","--cpus=1","--pids-limit=64",
            "--shm-size=32m","--tmpfs=/data:rw,nosuid,nodev,noexec,uid=70,gid=70,mode=0700,size=192m",
            "--tmpfs=/tmp:rw,nosuid,nodev,noexec,mode=1777,size=16m",
            "--env",&format!("COMPOSER_PG_SUBNET={}",network.subnet),"--entrypoint","sh",image,"-c",
            "set -eu; initdb -D /data/db -U postgres --auth-local=trust --auth-host=scram-sha-256 >/dev/null; printf 'host postgres composer_worker %s scram-sha-256\n' \"$COMPOSER_PG_SUBNET\" >> /data/db/pg_hba.conf; exec postgres -D /data/db -c listen_addresses='*' -c unix_socket_directories=/tmp -c shared_buffers=16MB -c max_connections=12 -c statement_timeout=5000 -c idle_in_transaction_session_timeout=10000 -c max_prepared_transactions=8"
        ]).output()?;
        if !out.status.success() {
            return Err(PolyglotError::Docker(
                "disposable PostgreSQL startup failed".into(),
            ));
        }
        let started = Instant::now();
        loop {
            if db.query("SELECT 1").is_ok_and(|s| s.trim() == "1") {
                break;
            }
            if started.elapsed() > Duration::from_secs(30) {
                return Err(PolyglotError::Docker(
                    "disposable PostgreSQL readiness deadline exceeded".into(),
                ));
            }
            thread::sleep(Duration::from_millis(250));
        }
        let sql = format!(
            "CREATE ROLE composer_worker LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION PASSWORD '{}'; REVOKE TEMPORARY ON DATABASE postgres FROM PUBLIC; REVOKE CREATE ON SCHEMA public FROM PUBLIC; CREATE TABLE public.state(key text PRIMARY KEY CHECK (length(key) BETWEEN 1 AND 128), value bigint NOT NULL); GRANT SELECT, INSERT, UPDATE, DELETE ON public.state TO composer_worker; ALTER ROLE composer_worker SET statement_timeout='5s'; ALTER ROLE composer_worker SET idle_in_transaction_session_timeout='10s';",
            db.password
        );
        db.query(&sql)?;
        Ok(db)
    }
    fn query(&self, sql: &str) -> Result<String, PolyglotError> {
        Self::query_named(&self.name, sql)
    }
    fn verify_name(name: &str) -> Result<(), PolyglotError> {
        let suffix = name.strip_prefix("composer-postgres-").ok_or_else(|| {
            PolyglotError::InvalidOutput("unreviewed PostgreSQL container name".into())
        })?;
        if suffix.len() != 32 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(PolyglotError::InvalidOutput(
                "invalid PostgreSQL container identity".into(),
            ));
        }
        Ok(())
    }
    fn container_id(name: &str) -> Result<String, PolyglotError> {
        Self::verify_name(name)?;
        let out = Command::new("docker")
            .args(["inspect", "--format", "{{.Id}}", name])
            .output()?;
        if !out.status.success() {
            return Err(PolyglotError::Docker(
                "journal participant unavailable".into(),
            ));
        }
        let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(PolyglotError::Docker("invalid journal container id".into()));
        }
        Ok(id)
    }
    fn query_named(name: &str, sql: &str) -> Result<String, PolyglotError> {
        Self::verify_name(name)?;
        let out = Command::new("docker")
            .args([
                "exec",
                name,
                "psql",
                "-h",
                "/tmp",
                "-U",
                "postgres",
                "-d",
                "postgres",
                "-X",
                "-qAt",
                "-v",
                "ON_ERROR_STOP=1",
                "-c",
                sql,
            ])
            .output()?;
        if !out.status.success() {
            return Err(PolyglotError::Docker(
                "independent PostgreSQL query failed".into(),
            ));
        }
        if out.stdout.len() > MAX_CONTRACT_BYTES {
            return Err(PolyglotError::InvalidOutput(
                "PostgreSQL observer output exceeds bound".into(),
            ));
        }
        String::from_utf8(out.stdout)
            .map_err(|_| PolyglotError::InvalidOutput("invalid PostgreSQL observer UTF-8".into()))
    }
    fn rows(&self) -> Result<serde_json::Value, PolyglotError> {
        Self::rows_named(&self.name)
    }
    fn rows_named(name: &str) -> Result<serde_json::Value, PolyglotError> {
        let observed = Self::query_named(
            name,
            "BEGIN READ ONLY; SELECT COALESCE(json_object_agg(key,value),'{}'::json) FROM (SELECT key,value FROM public.state ORDER BY key LIMIT 257) AS observed; COMMIT;",
        )?;
        serde_json::from_str(&observed).map_err(Into::into)
    }
    fn prepared_count(&self, gid: &str) -> Result<u64, PolyglotError> {
        Self::prepared_count_named(&self.name, gid)
    }
    fn prepared_count_named(name: &str, gid: &str) -> Result<u64, PolyglotError> {
        if gid.len() != 32 || !gid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(PolyglotError::InvalidOutput(
                "invalid prepared transaction identity".into(),
            ));
        }
        Self::query_named(
            name,
            &format!("SELECT count(*) FROM pg_prepared_xacts WHERE gid='{gid}'"),
        )?
        .trim()
        .parse::<u64>()
        .map_err(|_| PolyglotError::InvalidOutput("invalid prepared transaction count".into()))
    }
    fn verify(&self, contract: &ApplicationPostgresContract) -> Result<(), PolyglotError> {
        let actual = self.rows()?;
        if actual != serde_json::to_value(&contract.expected_rows)? {
            return Err(PolyglotError::OutputMismatch {
                capability_id: "application-postgres".into(),
                case_index: 1,
                reason: "committed PostgreSQL rows differ from independent contract".into(),
            });
        }
        Ok(())
    }
    fn remove(mut self) -> Result<(), PolyglotError> {
        let out = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .output()?;
        if !out.status.success() {
            return Err(PolyglotError::Docker(
                "disposable PostgreSQL cleanup failed".into(),
            ));
        }
        self.name.clear();
        Ok(())
    }
}
/// A reviewer-owned commit decision. Names and transaction IDs are generated
/// by Composer, not selected by an application. No secrets or SQL are logged.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TwoPhaseCommitDecision {
    version: u8,
    action: String,
    primary_name: String,
    secondary_name: String,
    primary_container_id: String,
    secondary_container_id: String,
    primary_gid: String,
    secondary_gid: String,
    primary_before: i64,
    primary_after: i64,
    secondary_after: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TwoPhaseDecisionEnvelope {
    decision: TwoPhaseCommitDecision,
    sha256: String,
}

fn two_phase_decision_hash(record: &TwoPhaseCommitDecision) -> Result<String, PolyglotError> {
    use sha2::{Digest, Sha256};
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(record)?)))
}

fn validate_two_phase_decision(record: &TwoPhaseCommitDecision) -> Result<(), PolyglotError> {
    let invalid = || PolyglotError::InvalidOutput("invalid durable two-phase decision".into());
    if record.version != 1
        || record.action != "commit"
        || record.primary_name == record.secondary_name
        || record.primary_gid == record.secondary_gid
    {
        return Err(invalid());
    }
    for name in [&record.primary_name, &record.secondary_name] {
        DisposablePostgres::verify_name(name)?;
    }
    for id in [
        &record.primary_container_id,
        &record.secondary_container_id,
        &record.primary_gid,
        &record.secondary_gid,
    ] {
        let expected = if id == &record.primary_gid || id == &record.secondary_gid {
            32
        } else {
            64
        };
        if id.len() != expected || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid());
        }
    }
    if record
        .primary_before
        .checked_sub(record.primary_after)
        .is_none()
        || !(-1000000..=1000000).contains(&record.primary_after)
        || !(-1000000..=1000000).contains(&record.secondary_after)
    {
        return Err(invalid());
    }
    Ok(())
}

/// Write once, flush the file's contents, then atomically publish the decision
/// name within the verifier-owned directory before either COMMIT PREPARED.
/// On Unix the directory is also flushed. Windows metadata persistence across
/// host power loss has not been independently demonstrated.
fn record_two_phase_commit(
    directory: &Path,
    decision: &TwoPhaseCommitDecision,
) -> Result<PathBuf, PolyglotError> {
    validate_two_phase_decision(decision)?;
    let envelope = TwoPhaseDecisionEnvelope {
        decision: decision.clone(),
        sha256: two_phase_decision_hash(decision)?,
    };
    let bytes = serde_json::to_vec(&envelope)?;
    sync_commit_journal(directory, &bytes, 4096)
}

fn sync_commit_journal(
    directory: &Path,
    bytes: &[u8],
    max: usize,
) -> Result<PathBuf, PolyglotError> {
    use std::io::Write;
    fs::create_dir(directory)?;
    if bytes.len() > max {
        return Err(PolyglotError::InvalidOutput(
            "two-phase journal exceeds bound".into(),
        ));
    }
    let temp = directory.join("decision.tmp");
    let path = directory.join("decision.json");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, &path)?;
    // Windows requires a write-capable handle for FlushFileBuffers.
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)?
        .sync_all()?;
    #[cfg(unix)]
    fs::File::open(directory)?.sync_all()?;
    Ok(path)
}

fn load_two_phase_commit(path: &Path) -> Result<TwoPhaseCommitDecision, PolyglotError> {
    let invalid =
        || PolyglotError::InvalidOutput("missing, unsafe or damaged two-phase decision".into());
    if path.file_name().and_then(|n| n.to_str()) != Some("decision.json") {
        return Err(invalid());
    }
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(invalid());
        }
    }
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 4096 {
        return Err(invalid());
    }
    let envelope: TwoPhaseDecisionEnvelope = serde_json::from_slice(&fs::read(path)?)?;
    validate_two_phase_decision(&envelope.decision)?;
    if envelope.sha256 != two_phase_decision_hash(&envelope.decision)? {
        return Err(invalid());
    }
    Ok(envelope.decision)
}

/// Restart-safe while both Docker participants remain available: re-read the
/// synced decision and independently determine whether each participant is
/// still prepared or has already committed. Replaying a completed decision
/// is idempotent. No rollback is ever chosen after COMMIT was recorded.
fn recover_prepared_participant(
    name: &str,
    gid: &str,
    before: &serde_json::Value,
    after: &serde_json::Value,
    observe: impl Fn() -> Result<serde_json::Value, PolyglotError>,
) -> Result<bool, PolyglotError> {
    let prepared = DisposablePostgres::prepared_count_named(name, gid)?;
    let rows = observe()?;
    let replayed = if prepared == 1 && rows == *before {
        DisposablePostgres::query_named(name, &format!("COMMIT PREPARED '{gid}'"))?;
        true
    } else if prepared == 0 && rows == *after {
        false
    } else {
        return Err(PolyglotError::InvalidOutput(
            "database state disagrees with durable commit decision".into(),
        ));
    };
    if DisposablePostgres::prepared_count_named(name, gid)? != 0 || observe()? != *after {
        return Err(PolyglotError::InvalidOutput(
            "post-recovery participant state is not independently verified".into(),
        ));
    }
    Ok(replayed)
}

fn recover_two_phase_commit(path: &Path) -> Result<serde_json::Value, PolyglotError> {
    let decision = load_two_phase_commit(path)?;
    if DisposablePostgres::container_id(&decision.primary_name)? != decision.primary_container_id
        || DisposablePostgres::container_id(&decision.secondary_name)?
            != decision.secondary_container_id
    {
        return Err(PolyglotError::InvalidOutput(
            "journal participant identity mismatch".into(),
        ));
    }
    let mut commits_replayed = 0usize;
    let mut already_committed = 0usize;
    let before_first = serde_json::json!({"value":decision.primary_before});
    let after_first = serde_json::json!({"value":decision.primary_after});
    let after_second = serde_json::json!({"value":decision.secondary_after});
    for (name, gid, before, after) in [
        (
            &decision.primary_name,
            &decision.primary_gid,
            &before_first,
            &after_first,
        ),
        (
            &decision.secondary_name,
            &decision.secondary_gid,
            &serde_json::json!({}),
            &after_second,
        ),
    ] {
        if recover_prepared_participant(name, gid, before, after, || {
            DisposablePostgres::rows_named(name)
        })? {
            commits_replayed += 1;
        } else {
            already_committed += 1;
        }
    }
    Ok(serde_json::json!({
        "journal_version":1,"journal_sha256":two_phase_decision_hash(&decision)?,
        "participants_verified":2,"commits_replayed":commits_replayed,
        "already_committed":already_committed,
        "idempotent_replay_supported":true,
        "scope":"same-host verifier-owned PostgreSQL 2PC; participants must remain live"
    }))
}

/// Verifier-owned, bounded two-phase protocol on two *different* PostgreSQL
/// instances. This is not crash-safe distributed transaction management:
/// no durable coordinator log or recovery of an in-doubt commit exists.
fn verify_two_postgres(
    primary: &DisposablePostgres,
    network: &PrivateServiceNetwork,
    initial: &ApplicationPostgresContract,
    contract: &ApplicationPostgresTwoPhaseContract,
    journal_root: &Path,
) -> Result<serde_json::Value, PolyglotError> {
    let secondary =
        DisposablePostgres::start_as(&contract.second_image_id, network, "composer-db-secondary")?;
    let original_primary = serde_json::to_value(&initial.expected_rows)?;
    let original_secondary = serde_json::json!({});
    if primary.rows()? != original_primary || secondary.rows()? != original_secondary {
        return Err(PolyglotError::OutputMismatch {
            capability_id: "application-two-postgres".into(),
            case_index: 1,
            reason: "independent initial state differs from the reviewed expectations".into(),
        });
    }
    let gid_primary = Uuid::new_v4().simple().to_string();
    let gid_secondary = Uuid::new_v4().simple().to_string();
    let mut primary_prepared = false;
    let mut secondary_prepared = false;
    let mut commit_decided = false;
    let result = (|| {
        primary.query(&format!(
            "BEGIN; INSERT INTO public.state(key,value) VALUES ('value',{}) ON CONFLICT(key) DO UPDATE SET value=state.value+excluded.value; PREPARE TRANSACTION '{gid_primary}';",
            contract.first_delta
        ))?;
        primary_prepared = true;
        if primary.prepared_count(&gid_primary)? != 1
            || primary.rows()? != original_primary
            || secondary.rows()? != original_secondary
        {
            return Err(PolyglotError::InvalidOutput(
                "first database PREPARE was not isolated".into(),
            ));
        }
        if contract.inject_failure_after_first_prepare {
            primary.query(&format!("ROLLBACK PREPARED '{gid_primary}'"))?;
            primary_prepared = false;
            if primary.prepared_count(&gid_primary)? != 0
                || primary.rows()? != original_primary
                || secondary.rows()? != original_secondary
            {
                return Err(PolyglotError::InvalidOutput(
                    "injected failure did not leave both databases unchanged".into(),
                ));
            }
            return Err(PolyglotError::OutputMismatch{
                capability_id:"application-two-postgres".into(),case_index:1,
                reason:"injected second-prepare failure; independent checks verified rollback on both databases".into(),
            });
        }
        secondary.query(&format!(
            "BEGIN; INSERT INTO public.state(key,value) VALUES ('value',{}); PREPARE TRANSACTION '{gid_secondary}';",
            contract.second_delta
        ))?;
        secondary_prepared = true;
        if primary.prepared_count(&gid_primary)? != 1
            || secondary.prepared_count(&gid_secondary)? != 1
            || primary.rows()? != original_primary
            || secondary.rows()? != original_secondary
        {
            return Err(PolyglotError::InvalidOutput(
                "two prepared transactions failed independent isolation checks".into(),
            ));
        }
        // The durable decision MUST precede either participant COMMIT.
        let decision = TwoPhaseCommitDecision {
            version: 1,
            action: "commit".into(),
            primary_name: primary.name.clone(),
            secondary_name: secondary.name.clone(),
            primary_container_id: DisposablePostgres::container_id(&primary.name)?,
            secondary_container_id: DisposablePostgres::container_id(&secondary.name)?,
            primary_gid: gid_primary.clone(),
            secondary_gid: gid_secondary.clone(),
            primary_before: *initial.expected_rows.get("value").ok_or_else(|| {
                PolyglotError::InvalidOutput("missing primary initial row".into())
            })?,
            primary_after: contract.expected_first,
            secondary_after: contract.expected_second,
        };
        let journal = record_two_phase_commit(journal_root, &decision)?;
        commit_decided = true;
        primary.query(&format!("COMMIT PREPARED '{gid_primary}'"))?;
        primary_prepared = false;
        // Normal progress directly commits the second participant. Injected
        // interruption deliberately skips that step, so only journal replay
        // can finish the second transaction. Fresh-process recovery is also
        // exercised in a separate subprocess acceptance test.
        if !contract.inject_interruption_after_first_commit {
            secondary.query(&format!("COMMIT PREPARED '{gid_secondary}'"))?;
            secondary_prepared = false;
        }
        let recovery = recover_two_phase_commit(&journal)?;
        secondary_prepared = false;
        let again = recover_two_phase_commit(&journal)?;
        if again["commits_replayed"] != 0 || again["already_committed"] != 2 {
            return Err(PolyglotError::InvalidOutput(
                "two-phase recovery is not idempotent".into(),
            ));
        }
        if primary.rows()? != serde_json::json!({"value":contract.expected_first})
            || secondary.rows()? != serde_json::json!({"value":contract.expected_second})
            || primary.prepared_count(&gid_primary)? != 0
            || secondary.prepared_count(&gid_secondary)? != 0
        {
            return Err(PolyglotError::OutputMismatch {
                capability_id: "application-two-postgres".into(),
                case_index: 1,
                reason: "independent post-commit states differ or prepared transactions remain"
                    .into(),
            });
        }
        Ok(serde_json::json!({
            "instances":2,"transactions_prepared":2,"transactions_committed":2,
            "initial_database_observations":2,"final_database_observations":2,
            "durable_commit_decision_synced":true,
            "recovery_after_first_commit":contract.inject_interruption_after_first_commit,
            "recovery":recovery,"idempotent_replay":again,
            "scope":"same-host verifier-owned 2PC with synced journal replay; no autonomous cleanup/recovery discovery"
        }))
    })();
    if result.is_err() && !commit_decided {
        // Before the durable COMMIT decision, rollback is always safe.
        if primary_prepared {
            let _ = primary.query(&format!("ROLLBACK PREPARED '{gid_primary}'"));
        }
        if secondary_prepared {
            let _ = secondary.query(&format!("ROLLBACK PREPARED '{gid_secondary}'"));
        }
    }
    // After recording COMMIT, never choose rollback: fail publication and
    // destroy only the disposable test participants if recovery fails.
    if result.is_ok() {
        secondary.remove()?;
    }
    result
}

impl Drop for DisposablePostgres {
    fn drop(&mut self) {
        if !self.name.is_empty() {
            let _ = Command::new("docker")
                .args(["rm", "-f", &self.name])
                .output();
        }
    }
}

struct ServiceWaveCoordinator<'a> {
    waves: &'a [Vec<ServiceRequestRef>],
    network_id: Option<&'a str>,
    postgres: Option<&'a DisposablePostgres>,
    completed: std::sync::Mutex<std::collections::BTreeSet<ServiceRequestRef>>,
    failed: std::sync::atomic::AtomicBool,
}
impl ServiceWaveCoordinator<'_> {
    fn ready(&self, request: ServiceRequestRef) -> Result<bool, PolyglotError> {
        if self.failed.load(std::sync::atomic::Ordering::Acquire) {
            return Err(PolyglotError::InvalidOutput(
                "another persistent session failed".into(),
            ));
        }
        if self.waves.is_empty() {
            return Ok(true);
        }
        let completed = self
            .completed
            .lock()
            .map_err(|_| PolyglotError::InvalidOutput("service wave state poisoned".into()))?;
        for wave in self.waves {
            if wave.contains(&request) {
                return Ok(true);
            }
            if !wave.iter().all(|r| completed.contains(r)) {
                return Ok(false);
            }
        }
        Err(PolyglotError::InvalidOutput(
            "request missing from validated wave schedule".into(),
        ))
    }
    fn complete(&self, request: ServiceRequestRef) -> Result<(), PolyglotError> {
        self.completed
            .lock()
            .map_err(|_| PolyglotError::InvalidOutput("service wave state poisoned".into()))?
            .insert(request);
        Ok(())
    }
}

/// Validate bounded trace coverage before starting the transaction.
pub fn validate_application_state_traces(
    group_sizes: &[usize],
    traces: &[ApplicationStateTrace],
) -> Result<(), PolyglotError> {
    use std::collections::BTreeSet;
    let invalid = |s: &str| PolyglotError::InvalidOutput(s.into());
    if traces.is_empty() {
        return Ok(());
    }
    if !(1..=4).contains(&traces.len()) {
        return Err(invalid("state trace count exceeds four"));
    }
    let mut covered = BTreeSet::new();
    let mut transition_count = 0usize;
    let mut returns_across_groups = false;
    for trace in traces {
        if !(2..=16).contains(&trace.transitions.len())
            || serde_json::to_vec(&trace.initial_state)?.len() > MAX_CONTRACT_BYTES / 4
        {
            return Err(invalid("invalid initial state or transition count"));
        }
        if let Some(db) = &trace.database {
            validate_image_id(&db.python_image_id)?;
            if db.expected_rows.len() > 256
                || db
                    .expected_rows
                    .keys()
                    .any(|k| k.is_empty() || k.len() > 128 || k.chars().any(char::is_control))
            {
                return Err(invalid("database contract exceeds row or key bounds"));
            }
            if !db.concurrent_calls.is_empty() {
                if db.concurrent_calls.len() != 2 {
                    return Err(invalid(
                        "concurrent database batch requires exactly two calls",
                    ));
                }
                let mut distinct = BTreeSet::new();
                for call in &db.concurrent_calls {
                    if group_sizes
                        .get(call.group_index)
                        .is_none_or(|size| call.component_index >= *size)
                        || !distinct.insert(call.group_index)
                        || serde_json::to_vec(&call.input)?.len() > MAX_CONTRACT_BYTES / 4
                        || serde_json::to_vec(&call.expected_output)?.len() > MAX_CONTRACT_BYTES / 4
                    {
                        return Err(invalid(
                            "concurrent calls require distinct reviewed groups and bounded JSON",
                        ));
                    }
                }
                transition_count += db.concurrent_calls.len();
            }
            validate_service_request_waves(&db.persistent_sessions, &db.service_request_waves)?;
            if let Some(pg) = &db.postgres {
                validate_image_id(&pg.image_id)?;
                if let Some(pair) = &pg.two_phase {
                    validate_image_id(&pair.second_image_id)?;
                    let Some(start) = pg.expected_rows.get("value") else {
                        return Err(invalid(
                            "two-phase transactions require an independent initial value",
                        ));
                    };
                    if (pair.inject_failure_after_first_prepare
                        && pair.inject_interruption_after_first_commit)
                        || pg.expected_rows.len() != 1
                        || !(-1000000..=1000000).contains(&pair.first_delta)
                        || !(-1000000..=1000000).contains(&pair.second_delta)
                        || start.checked_add(pair.first_delta) != Some(pair.expected_first)
                        || pair.expected_second != pair.second_delta
                    {
                        return Err(invalid(
                            "two-phase expected states must match bounded, independent deltas",
                        ));
                    }
                }
                if !db.private_service_network
                    || pg.expected_rows.len() > 256
                    || pg
                        .expected_rows
                        .keys()
                        .any(|k| k.is_empty() || k.len() > 128 || k.chars().any(char::is_control))
                {
                    return Err(invalid(
                        "PostgreSQL requires private persistent sessions and bounded expected rows",
                    ));
                }
            }
            if db.private_service_network
                && (db.persistent_sessions.is_empty() || db.service_request_waves.is_empty())
            {
                return Err(invalid(
                    "private service network requires explicit persistent sessions and dependency waves",
                ));
            }
            if !db.persistent_sessions.is_empty() {
                if !db.concurrent_calls.is_empty()
                    || !(2..=4).contains(&db.persistent_sessions.len())
                {
                    return Err(invalid(
                        "persistent service mode requires two to four sessions and no concurrent one-shot batch",
                    ));
                }
                let mut distinct = BTreeSet::new();
                let mut groups = BTreeSet::new();
                for session in &db.persistent_sessions {
                    groups.insert(session.group_index);
                    if group_sizes
                        .get(session.group_index)
                        .is_none_or(|n| session.component_index >= *n)
                        || !distinct.insert((session.group_index, session.component_index))
                        || !(2..=4).contains(&session.requests.len())
                    {
                        return Err(invalid(
                            "service session requires a distinct reviewed component and 2-4 requests",
                        ));
                    }
                    for request in &session.requests {
                        if serde_json::to_vec(&request.input)?.len() > MAX_CONTRACT_BYTES / 4
                            || serde_json::to_vec(&request.expected_output)?.len()
                                > MAX_CONTRACT_BYTES / 4
                        {
                            return Err(invalid("service request or response exceeds JSON limit"));
                        }
                    }
                    transition_count += session.requests.len();
                }
                if groups.len() < 2 {
                    return Err(invalid("persistent sessions must span two or more groups"));
                }
            }
        }
        transition_count += trace.transitions.len();
        if transition_count > 32 {
            return Err(invalid("state transition budget exceeded"));
        }
        let mut visited = BTreeSet::new();
        let mut previous = None;
        for step in &trace.transitions {
            if group_sizes
                .get(step.group_index)
                .is_none_or(|size| step.component_index >= *size)
            {
                return Err(invalid(
                    "state transition references unknown group or component",
                ));
            }
            for value in [&step.operation, &step.expected_state, &step.expected_result] {
                if serde_json::to_vec(value)?.len() > MAX_CONTRACT_BYTES / 4 {
                    return Err(invalid("state transition JSON exceeds limit"));
                }
            }
            if previous != Some(step.group_index) && visited.contains(&step.group_index) {
                returns_across_groups = true;
            }
            visited.insert(step.group_index);
            previous = Some(step.group_index);
            covered.insert((step.group_index, step.component_index));
        }
    }
    if !returns_across_groups || covered.len() != group_sizes.iter().sum::<usize>() {
        return Err(invalid(
            "state traces must cover every staged component and revisit a group after another group",
        ));
    }
    Ok(())
}

/// Independently replay a pipeline spanning multiple staged polyglot output
/// groups. Only already reviewed components may participate. Runtime bytes
/// must match the staged and original verified capsules, with no extra files.
/// The supplied parent is an exclusively owned, unpublished transaction tree.
pub fn verify_staged_application_pipeline(
    groups: &[(PathBuf, Vec<PolyglotComponent>)],
    cases: &[PolyglotPipelineCase],
    parent: &Path,
) -> Result<serde_json::Value, PolyglotError> {
    verify_staged_application_workflows(groups, cases, &[], parent)
}

pub fn verify_staged_application_workflows(
    groups: &[(PathBuf, Vec<PolyglotComponent>)],
    cases: &[PolyglotPipelineCase],
    traces: &[ApplicationStateTrace],
    parent: &Path,
) -> Result<serde_json::Value, PolyglotError> {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    let invalid = |s: &str| PolyglotError::InvalidOutput(s.into());
    let total: usize = groups.iter().map(|(_, c)| c.len()).sum();
    if !(2..=4).contains(&groups.len())
        || !(4..=8).contains(&total)
        || !(1..=8).contains(&cases.len())
    {
        return Err(invalid(
            "application pipeline requires 2-4 groups, 4-8 components and 1-8 cases",
        ));
    }
    for case in cases {
        if serde_json::to_vec(&case.input)?.len() > MAX_CONTRACT_BYTES
            || serde_json::to_vec(&case.expected_output)?.len() > MAX_CONTRACT_BYTES
        {
            return Err(invalid("application contract exceeds JSON limit"));
        }
    }
    let sizes = groups
        .iter()
        .map(|(_, components)| components.len())
        .collect::<Vec<_>>();
    validate_application_state_traces(&sizes, traces)?;
    let mut prepared = Vec::new();
    let mut identity = Vec::new();
    let mut roots = HashSet::new();
    for (root, components) in groups {
        if root.parent() != Some(parent) || !roots.insert(root.clone()) || components.len() < 2 {
            return Err(invalid(
                "application group must be a distinct staged output",
            ));
        }
        let name = root
            .file_name()
            .ok_or_else(|| invalid("missing group name"))?;
        for component in components {
            let original = verify_capsule(&component.capsule_root)?;
            let id = &original.manifest.capability_id;
            validate_capability_id(id)?;
            let path = root.join(".composer/polyglot/components").join(id);
            let staged = verify_capsule(&path.join("capsule"))?;
            if staged.verification.manifest_sha256 != original.verification.manifest_sha256 {
                return Err(invalid("staged capsule differs from reviewed source"));
            }
            validate_component(component, &staged)?;
            validate_image_id(&component.runtime_image_id)?;
            verify_local_image_id(&component.runtime_image_id)?;
            // The original cross-group re-verifier has no dependency request
            // or trusted package identity input. Refuse instead of silently
            // dropping the dependency closure on replay.
            if path.join("reviewed-dependencies").exists() {
                return Err(invalid(
                    "dependency-enabled groups require explicit dependency-aware replay",
                ));
            }
            let runtime = path.join("runtime");
            let mut expected = BTreeMap::new();
            let mut bytes = 0u64;
            for file in &staged.manifest.files {
                if !matches!(file.file_kind.as_str(), "source" | "dependency_manifest") {
                    continue;
                }
                let Some(source) = file.source_path.as_deref() else {
                    continue;
                };
                let relative = safe_relative(source)?;
                bytes = bytes
                    .checked_add(file.size_bytes)
                    .ok_or_else(|| invalid("runtime size overflow"))?;
                if file.size_bytes > 16 * 1024 * 1024
                    || bytes > 128 * 1024 * 1024
                    || expected.len() >= 4096
                    || expected.insert(relative, file).is_some()
                {
                    return Err(invalid(
                        "runtime snapshot exceeds limits or duplicates paths",
                    ));
                }
            }
            let mut stack = vec![runtime.clone()];
            let mut visited = 0usize;
            while let Some(dir) = stack.pop() {
                let meta = fs::symlink_metadata(&dir)?;
                if !meta.is_dir() || meta.file_type().is_symlink() {
                    return Err(invalid("unsafe runtime directory"));
                }
                for entry in fs::read_dir(dir)? {
                    let entry = entry?;
                    visited += 1;
                    if visited > 8192 {
                        return Err(invalid("runtime entry limit exceeded"));
                    }
                    let file = entry.path();
                    let meta = fs::symlink_metadata(&file)?;
                    #[cfg(windows)]
                    let reparse = {
                        use std::os::windows::fs::MetadataExt;
                        meta.file_attributes() & 0x400 != 0
                    };
                    #[cfg(not(windows))]
                    let reparse = false;
                    if reparse || meta.file_type().is_symlink() {
                        return Err(invalid("unsafe runtime link"));
                    }
                    if meta.is_dir() {
                        stack.push(file);
                        continue;
                    }
                    let relative = file
                        .strip_prefix(&runtime)
                        .map_err(|_| invalid("runtime escaped root"))?;
                    let expected_file = expected
                        .remove(relative)
                        .ok_or_else(|| invalid("unreviewed runtime file"))?;
                    if !meta.is_file()
                        || meta.len() != expected_file.size_bytes
                        || format!("{:x}", Sha256::digest(fs::read(&file)?)) != expected_file.sha256
                    {
                        return Err(invalid("staged runtime differs from verified capsule"));
                    }
                }
            }
            if !expected.is_empty() {
                return Err(invalid("missing verified runtime file"));
            }
            identity.push(serde_json::json!({"group":name,"capability_id":id,
                "capsule_manifest_sha256":staged.verification.manifest_sha256,
                "runtime_image_id":component.runtime_image_id,"language":component.language,
                "entrypoint":component.entrypoint}));
            prepared.push((id.clone(), component, runtime));
        }
    }
    let scratch = parent.join(format!(".application-pipeline-{}", Uuid::new_v4().simple()));
    fs::create_dir(&scratch)?;
    let result = (|| {
        for (case_index, case) in cases.iter().enumerate() {
            let mut current = case.input.clone();
            for (step, (id, component, runtime)) in prepared.iter().enumerate() {
                current = execute_component(
                    id,
                    component,
                    runtime,
                    &scratch.join(format!("case-{}-step-{}", case_index + 1, step + 1)),
                    case_index + 1,
                    &current,
                )?;
            }
            if current != case.expected_output {
                return Err(PolyglotError::OutputMismatch {
                    capability_id: "application-pipeline".into(),
                    case_index: case_index + 1,
                    reason: "cross-group output differs from independent contract".into(),
                });
            }
        }
        let mut transitions_passed = 0usize;
        let mut traces_passed = 0usize;
        let mut database_checks = 0usize;
        let mut concurrent_calls_passed = 0usize;
        let mut concurrent_batches_passed = 0usize;
        let mut persistent_sessions_passed = 0usize;
        let mut persistent_requests_passed = 0usize;
        let mut service_waves_passed = 0usize;
        let mut private_networks_passed = 0usize;
        let mut postgres_checks_passed = 0usize;
        let mut postgres_pair_checks_passed = 0usize;
        let mut postgres_pair_proofs = Vec::new();
        let observer_runtime = scratch.join("database-observer");
        if traces.iter().any(|trace| trace.database.is_some()) {
            fs::create_dir(&observer_runtime)?;
            fs::write(
                observer_runtime.join("observe.py"),
                r#"import json
import sqlite3
with sqlite3.connect('file:/state/state.sqlite?mode=ro&immutable=1', uri=True) as db:
    db.execute('PRAGMA trusted_schema=OFF')
    db.execute('PRAGMA query_only=ON')
    if db.execute('PRAGMA quick_check(1)').fetchone() != ('ok',):
        raise ValueError('database integrity check failed')
    if db.execute("SELECT type FROM sqlite_schema WHERE name='state'").fetchone() != ('table',):
        raise ValueError('missing real state table')
    rows = db.execute('SELECT key,value FROM state ORDER BY key LIMIT 257').fetchall()
    if len(rows)>256 or any(type(k) is not str or type(v) is not int or len(k)>128 for k,v in rows):
        raise ValueError('invalid database rows')
    if len(dict(rows)) != len(rows):
        raise ValueError('duplicate keys')
    print(json.dumps(dict(rows)))
"#,
            )?;
        }
        for (trace_index, trace) in traces.iter().enumerate() {
            let mut state = trace.initial_state.clone();
            let database_root = scratch.join(format!("trace-{}-database", trace_index + 1));
            if let Some(db) = &trace.database {
                verify_local_image_id(&db.python_image_id)?;
                fs::create_dir(&database_root)?;
            }
            for (step_index, step) in trace.transitions.iter().enumerate() {
                let index = sizes[..step.group_index].iter().sum::<usize>() + step.component_index;
                let (id, component, runtime) = &prepared[index];
                let request = serde_json::json!({"state":state,"operation":step.operation});
                let actual = execute_component_with_storage(
                    id,
                    component,
                    runtime,
                    &scratch.join(format!(
                        "trace-{}-transition-{}",
                        trace_index + 1,
                        step_index + 1
                    )),
                    step_index + 1,
                    &request,
                    trace
                        .database
                        .as_ref()
                        .map(|_| (database_root.as_path(), false)),
                )?;
                if trace.database.is_some() {
                    validate_sqlite_storage(&database_root, false)?;
                }
                let expected =
                    serde_json::json!({"state":step.expected_state,"result":step.expected_result});
                if actual != expected {
                    return Err(PolyglotError::OutputMismatch {
                        capability_id: "application-state-trace".into(),
                        case_index: step_index + 1,
                        reason: format!("state or result mismatch in trace {}", trace_index + 1),
                    });
                }
                // Carry only the actual verified output into the next call.
                state = actual["state"].clone();
                transitions_passed += 1;
            }
            if let Some(db) = &trace.database {
                validate_sqlite_storage(&database_root, true)?;
                if !db.concurrent_calls.is_empty() {
                    // All workers are joined, including on failure, before the
                    // storage is inspected or the transaction directory removed.
                    let results = thread::scope(|scope| {
                        let handles = db
                            .concurrent_calls
                            .iter()
                            .enumerate()
                            .map(|(i, call)| {
                                let index = sizes[..call.group_index].iter().sum::<usize>()
                                    + call.component_index;
                                let (id, component, runtime) = &prepared[index];
                                let case_dir = scratch.join(format!(
                                    "trace-{}-concurrent-{}",
                                    trace_index + 1,
                                    i + 1
                                ));
                                let storage = database_root.as_path();
                                scope.spawn(move || {
                                    execute_component_with_storage(
                                        id,
                                        component,
                                        runtime,
                                        &case_dir,
                                        i + 1,
                                        &call.input,
                                        Some((storage, false)),
                                    )
                                })
                            })
                            .collect::<Vec<_>>();
                        handles
                            .into_iter()
                            .map(|handle| {
                                handle
                                    .join()
                                    .map_err(|_| invalid("concurrent worker panicked"))
                                    .and_then(|r| r)
                            })
                            .collect::<Vec<_>>()
                    });
                    validate_sqlite_storage(&database_root, true)?;
                    for (i, (result, call)) in
                        results.into_iter().zip(&db.concurrent_calls).enumerate()
                    {
                        if result? != call.expected_output {
                            return Err(PolyglotError::OutputMismatch {
                                capability_id: "application-concurrent-database".into(),
                                case_index: i + 1,
                                reason:
                                    "concurrent request output differs from independent contract"
                                        .into(),
                            });
                        }
                        concurrent_calls_passed += 1;
                    }
                    concurrent_batches_passed += 1;
                }
                if !db.persistent_sessions.is_empty() {
                    let private_network = if db.private_service_network {
                        Some(PrivateServiceNetwork::create()?)
                    } else {
                        None
                    };
                    let postgres = match &db.postgres {
                        Some(contract) => Some(DisposablePostgres::start(
                            &contract.image_id,
                            private_network
                                .as_ref()
                                .ok_or_else(|| invalid("missing private PostgreSQL network"))?,
                        )?),
                        None => None,
                    };
                    let coordinator = ServiceWaveCoordinator {
                        waves: &db.service_request_waves,
                        postgres: postgres.as_ref(),
                        network_id: private_network.as_ref().map(|n| n.id.as_str()),
                        completed: std::sync::Mutex::new(std::collections::BTreeSet::new()),
                        failed: std::sync::atomic::AtomicBool::new(false),
                    };
                    let results = thread::scope(|scope| {
                        let handles=db.persistent_sessions.iter().enumerate().map(|(i,session)| {
                            let index=sizes[..session.group_index].iter().sum::<usize>()+session.component_index;
                            let (id,component,runtime)=&prepared[index];
                            let case_dir=scratch.join(format!("trace-{}-session-{}",trace_index+1,i+1));
                            let storage=database_root.as_path();
                            let coordinator=&coordinator;
                            scope.spawn(move || {
                                let result=execute_component_in_mode(
                                    id,component,runtime,&case_dir,i+1,
                                    &serde_json::json!({"service_protocol":1,"request_count":session.requests.len()}),
                                    ComponentMode::Session{root:storage,requests:&session.requests,
                                        coordinator,session_index:i});
                                if result.as_ref().is_err() || result.as_ref().is_ok_and(|v|v!=&serde_json::json!({"completed":true})){
                                    coordinator.failed.store(true,std::sync::atomic::Ordering::Release);
                                }
                                result
                            })
                        }).collect::<Vec<_>>();
                        handles
                            .into_iter()
                            .map(|h| {
                                h.join()
                                    .map_err(|_| invalid("persistent service worker panicked"))
                                    .and_then(|r| r)
                            })
                            .collect::<Vec<_>>()
                    });
                    validate_sqlite_storage(&database_root, true)?;
                    for (i, (result, session)) in
                        results.into_iter().zip(&db.persistent_sessions).enumerate()
                    {
                        if result? != serde_json::json!({"completed":true}) {
                            return Err(PolyglotError::OutputMismatch {
                                capability_id: "application-service-session".into(),
                                case_index: i + 1,
                                reason: "persistent service did not acknowledge session completion"
                                    .into(),
                            });
                        }
                        persistent_sessions_passed += 1;
                        persistent_requests_passed += session.requests.len();
                    }
                    if let Some(database) = postgres {
                        let contract = db.postgres.as_ref().expect("validated PostgreSQL contract");
                        database.verify(contract)?;
                        if let Some(pair) = &contract.two_phase {
                            let network = private_network
                                .as_ref()
                                .ok_or_else(|| invalid("missing private two-phase network"))?;
                            let journal_dir = scratch
                                .join(format!("trace-{}-two-phase-decision", trace_index + 1));
                            let proof = verify_two_postgres(
                                &database,
                                network,
                                contract,
                                pair,
                                &journal_dir,
                            )?;
                            postgres_pair_proofs.push(proof);
                            postgres_pair_checks_passed += 1;
                        }
                        database.remove()?;
                        postgres_checks_passed += 1;
                    }
                    if let Some(network) = private_network {
                        network.remove()?;
                        private_networks_passed += 1;
                    }
                    service_waves_passed += db.service_request_waves.len();
                }
                let observer = PolyglotComponent {
                    capsule_root: observer_runtime.clone(),
                    language: SourceLanguage::Python,
                    entrypoint: PathBuf::from("observe.py"),
                    runtime_image_id: db.python_image_id.clone(),
                    contract_cases: vec![],
                };
                let actual = execute_component_with_storage(
                    "independent-sqlite-observer",
                    &observer,
                    &observer_runtime,
                    &scratch.join(format!("trace-{}-database-observation", trace_index + 1)),
                    trace_index + 1,
                    &serde_json::Value::Null,
                    Some((database_root.as_path(), true)),
                )?;
                if actual != serde_json::to_value(&db.expected_rows)? {
                    return Err(PolyglotError::OutputMismatch {
                        capability_id: "application-sqlite".into(),
                        case_index: trace_index + 1,
                        reason: "persisted database rows differ from independent contract".into(),
                    });
                }
                database_checks += 1;
            }
            traces_passed += 1;
        }
        Ok(
            serde_json::json!({"schema_version":1,"scope":"cross-group staged JSON process pipeline and explicit state transitions",
            "cases_passed":cases.len(),"contracts_sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(cases)?)),
            "state_traces_passed":traces_passed,"state_transitions_passed":transitions_passed,"database_checks_passed":database_checks,"concurrent_calls_passed":concurrent_calls_passed,"concurrent_batches_passed":concurrent_batches_passed,"persistent_sessions_passed":persistent_sessions_passed,"persistent_requests_passed":persistent_requests_passed,"service_waves_passed":service_waves_passed,"private_networks_passed":private_networks_passed,"postgres_checks_passed":postgres_checks_passed,"postgres_pair_checks_passed":postgres_pair_checks_passed,"postgres_pair_proofs":postgres_pair_proofs,
            "state_contracts_sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(traces)?)),
            "state_isolation":"fresh initial JSON and disposable database per trace; isolated processes or bounded persistent sessions; database observer uses read-only mount",
            "steps":identity,"network":if private_networks_passed>0{"isolated-internal-service-bridge"}else{"none"},"runtime_bytes_verified":true}),
        )
    })();
    fs::remove_dir_all(&scratch)?;
    result
}

#[cfg(test)]
fn validate_options(options: &PolyglotOptions) -> Result<(), PolyglotError> {
    validate_options_with_limit(options, MAX_COMPONENTS, false)
}
fn validate_options_with_limit(
    options: &PolyglotOptions,
    max_components: usize,
    allow_single_runtime: bool,
) -> Result<(), PolyglotError> {
    if !options.license_reviewed {
        return Err(PolyglotError::ReviewRequired);
    }
    if !(2..=max_components).contains(&options.components.len()) {
        return Err(PolyglotError::ComponentCount);
    }
    if !options.target_root.is_dir() {
        return Err(PolyglotError::MissingTarget(options.target_root.clone()));
    }
    let existing_polyglot = options.target_root.join(".composer").join("polyglot");
    if existing_polyglot.exists() {
        return Err(PolyglotError::ExistingPolyglotState(existing_polyglot));
    }
    if options.output_root.exists() {
        return Err(PolyglotError::OutputExists(options.output_root.clone()));
    }

    let families = options
        .components
        .iter()
        .map(|component| runtime_family(component.language))
        .collect::<BTreeSet<_>>();
    if families.len() < 2 && !allow_single_runtime {
        return Err(PolyglotError::DistinctLanguagesRequired);
    }
    if options.pipeline_cases.is_empty() {
        return Err(PolyglotError::MissingPipelineContract);
    }
    if options.pipeline_cases.len() > MAX_PIPELINE_CASES {
        return Err(PolyglotError::TooManyPipelineCases);
    }
    for (index, case) in options.pipeline_cases.iter().enumerate() {
        let input = serde_json::to_vec(&case.input)?;
        let expected = serde_json::to_vec(&case.expected_output)?;
        if input.len() > MAX_CONTRACT_BYTES || expected.len() > MAX_CONTRACT_BYTES {
            return Err(PolyglotError::ContractFailed {
                capability_id: "cross-language-pipeline".into(),
                case_index: index + 1,
                reason: "pipeline contract JSON exceeds 1 MiB".into(),
            });
        }
    }

    for component in &options.components {
        if component.language == SourceLanguage::Tsx {
            return Err(PolyglotError::UnsupportedRuntimeLanguage(
                SourceLanguage::Tsx,
            ));
        }
        if component.contract_cases.is_empty() {
            return Err(PolyglotError::MissingContract(
                component.capsule_root.display().to_string(),
            ));
        }
        if component.contract_cases.len() > MAX_CASES_PER_COMPONENT {
            return Err(PolyglotError::TooManyCases {
                component: component.capsule_root.display().to_string(),
            });
        }
        validate_image_id(&component.runtime_image_id)?;
        validate_entrypoint_shape(component.language, &component.entrypoint)?;
        for case in &component.contract_cases {
            let input = serde_json::to_vec(&case.input)?;
            let expected = serde_json::to_vec(&case.expected_output)?;
            if input.len() > MAX_CONTRACT_BYTES || expected.len() > MAX_CONTRACT_BYTES {
                return Err(PolyglotError::ContractFailed {
                    capability_id: component.capsule_root.display().to_string(),
                    case_index: 0,
                    reason: "contract JSON exceeds 1 MiB".into(),
                });
            }
        }
    }
    Ok(())
}

// Explicit opt-in to derive a build plan from all reviewed same-language
// translation units. The marker is not a file, and is never executed.
fn native_auto_entry(language: SourceLanguage, path: &Path) -> bool {
    matches!(language, SourceLanguage::C | SourceLanguage::Cpp)
        && path == Path::new("composer-native-auto")
}

fn native_auto_units(
    verified: &crate::VerifiedCapsule,
    language: SourceLanguage,
) -> Result<Vec<String>, PolyglotError> {
    let mut units = Vec::new();
    for file in &verified.manifest.files {
        if file.file_kind != "source" {
            continue;
        }
        let Some(path) = file.source_path.as_deref() else {
            continue;
        };
        let ext = path.extension().and_then(|x| x.to_str());
        if match language {
            SourceLanguage::C => ext == Some("c"),
            SourceLanguage::Cpp => matches!(ext, Some("cpp" | "cc" | "cxx")),
            _ => false,
        } {
            units.push(
                path.to_str()
                    .ok_or_else(|| PolyglotError::InvalidOutput("non-UTF8 native path".into()))?
                    .replace('\\', "/"),
            );
        }
    }
    units.sort();
    native_manifest_units(&(units.join("\n") + "\n"), language)
}

fn native_manifest_entry(language: SourceLanguage, path: &Path) -> bool {
    matches!(language, SourceLanguage::C | SourceLanguage::Cpp)
        && path
            .file_name()
            .is_some_and(|name| name == "composer-native.txt")
}

// The manifest is data, not a build script. All paths are exact, reviewed
// capsule source files. No compiler flags, response files or arbitrary libraries.
fn native_manifest_units(
    text: &str,
    language: SourceLanguage,
) -> Result<Vec<String>, PolyglotError> {
    let bad = || PolyglotError::InvalidOutput("invalid native build manifest".into());
    if text.len() > 4096 || !text.ends_with('\n') || text.contains('\r') {
        return Err(bad());
    }
    let mut units = Vec::new();
    let mut seen = BTreeSet::new();
    let mut math = false;
    for line in text.lines() {
        if line == "lib:m" {
            if math {
                return Err(bad());
            }
            math = true;
            continue;
        }
        if line.is_empty()
            || line.len() > 200
            || !line
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b))
            || line
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == ".." || p.starts_with('-'))
            || !seen.insert(line.to_ascii_lowercase())
        {
            return Err(bad());
        }
        let ext = Path::new(line).extension().and_then(|x| x.to_str());
        if !match language {
            SourceLanguage::C => ext == Some("c"),
            SourceLanguage::Cpp => matches!(ext, Some("cpp" | "cc" | "cxx")),
            _ => false,
        } {
            return Err(bad());
        }
        units.push(line.to_owned());
    }
    if units.is_empty() || units.len() > 16 {
        return Err(bad());
    }
    Ok(units)
}

fn validate_component(
    component: &PolyglotComponent,
    verified: &crate::VerifiedCapsule,
) -> Result<(), PolyglotError> {
    validate_entrypoint_shape(component.language, &component.entrypoint)?;
    if native_auto_entry(component.language, &component.entrypoint) {
        native_auto_units(verified, component.language)?;
        return Ok(());
    }
    let expected_kind = if component.language == SourceLanguage::Rust
        || native_manifest_entry(component.language, &component.entrypoint)
        || (component.language == SourceLanguage::Go
            && component
                .entrypoint
                .file_name()
                .is_some_and(|n| n == "go.mod"))
    {
        "dependency_manifest"
    } else {
        "source"
    };
    let Some(entry) = verified.manifest.files.iter().find(|file| {
        file.file_kind == expected_kind
            && file
                .source_path
                .as_deref()
                .is_some_and(|path| path == component.entrypoint)
    }) else {
        return Err(PolyglotError::EntrypointNotVerified(
            component.entrypoint.clone(),
        ));
    };

    let capsule_relative = safe_relative(Path::new(&entry.capsule_path))?;
    let path = verified.root.join(capsule_relative);
    let metadata = fs::symlink_metadata(&path)?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err(PolyglotError::EntrypointNotVerified(
            component.entrypoint.clone(),
        ));
    }
    if native_manifest_entry(component.language, &component.entrypoint) {
        let text = fs::read_to_string(&path)?;
        for unit in native_manifest_units(&text, component.language)? {
            if !verified.manifest.files.iter().any(|file| {
                file.file_kind == "source"
                    && file
                        .source_path
                        .as_deref()
                        .is_some_and(|p| p.to_string_lossy().replace('\\', "/") == unit)
            }) {
                return Err(PolyglotError::EntrypointNotVerified(PathBuf::from(unit)));
            }
        }
    }
    Ok(())
}

fn validate_entrypoint_shape(language: SourceLanguage, path: &Path) -> Result<(), PolyglotError> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || !path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(PolyglotError::InvalidEntrypoint {
            language,
            path: path.to_path_buf(),
        });
    }

    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    let valid = native_auto_entry(language, path)
        || native_manifest_entry(language, path)
        || match language {
            SourceLanguage::Rust => path.file_name().is_some_and(|name| name == "Cargo.toml"),
            SourceLanguage::Python => extension.as_deref() == Some("py"),
            SourceLanguage::JavaScript => {
                matches!(extension.as_deref(), Some("js" | "mjs" | "cjs"))
            }
            SourceLanguage::TypeScript => {
                matches!(extension.as_deref(), Some("ts" | "mts" | "cts"))
            }
            SourceLanguage::Tsx => false,
            SourceLanguage::C => extension.as_deref() == Some("c"),
            SourceLanguage::Cpp => matches!(extension.as_deref(), Some("cpp" | "cc" | "cxx")),
            SourceLanguage::Go => {
                extension.as_deref() == Some("go")
                    || path.file_name().is_some_and(|name| name == "go.mod")
            }
        };
    if !valid {
        return Err(PolyglotError::InvalidEntrypoint {
            language,
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

fn runtime_family(language: SourceLanguage) -> RuntimeFamily {
    match language {
        SourceLanguage::Rust => RuntimeFamily::Rust,
        SourceLanguage::C | SourceLanguage::Cpp => RuntimeFamily::Native,
        SourceLanguage::Python => RuntimeFamily::Python,
        SourceLanguage::JavaScript | SourceLanguage::TypeScript | SourceLanguage::Tsx => {
            RuntimeFamily::Node
        }
        SourceLanguage::Go => RuntimeFamily::Go,
    }
}

fn validate_capability_id(value: &str) -> Result<(), PolyglotError> {
    let bytes = value.as_bytes();
    let valid = (1..=80).contains(&bytes.len())
        && bytes
            .first()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes
            .last()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-');
    if !valid {
        return Err(PolyglotError::UnsafeCapabilityId(value.to_owned()));
    }
    Ok(())
}

fn validate_image_id(value: &str) -> Result<(), PolyglotError> {
    let Some(hex) = value.strip_prefix("sha256:") else {
        return Err(PolyglotError::MutableRuntimeImage);
    };
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(PolyglotError::MutableRuntimeImage);
    }
    Ok(())
}

fn verify_local_image_id(image_id: &str) -> Result<(), PolyglotError> {
    validate_image_id(image_id)?;
    let output = Command::new("docker")
        .args(["image", "inspect", image_id, "--format", "{{.Id}}"])
        .output()
        .map_err(|error| PolyglotError::Docker(format!("Docker CLI unavailable: {error}")))?;
    if !output.status.success() {
        return Err(PolyglotError::Docker(format!(
            "immutable runtime image is not available locally: {}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(1000)
                .collect::<String>()
        )));
    }
    let actual = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if actual != image_id {
        return Err(PolyglotError::Docker(
            "Docker image identity did not match the reviewed image ID".into(),
        ));
    }
    Ok(())
}

fn run_contract_case(
    capability_id: &str,
    component: &PolyglotComponent,
    runtime_root: &Path,
    staged_component: &Path,
    case_index: usize,
    case: &PolyglotContractCase,
    dependency_root: Option<&Path>,
) -> Result<(), PolyglotError> {
    run_contract_case_captured(
        capability_id,
        component,
        runtime_root,
        staged_component,
        case_index,
        case,
        dependency_root,
    )
    .map(|_| ())
}

fn run_contract_case_captured(
    capability_id: &str,
    component: &PolyglotComponent,
    runtime_root: &Path,
    staged_component: &Path,
    case_index: usize,
    case: &PolyglotContractCase,
    dependency_root: Option<&Path>,
) -> Result<VerifiedProcessOutput, PolyglotError> {
    let actual = execute_component_captured(
        capability_id,
        component,
        runtime_root,
        &staged_component.join(format!("contract-{case_index}")),
        case_index,
        &case.input,
        (ComponentMode::Stateless, dependency_root),
    )?;
    if actual.value != case.expected_output {
        return Err(PolyglotError::OutputMismatch {
            capability_id: capability_id.to_owned(),
            case_index,
            reason: "actual output differs from reviewed expectation".into(),
        });
    }
    Ok(actual)
}

fn validate_sqlite_storage(root: &Path, require_database: bool) -> Result<(), PolyglotError> {
    let invalid = || {
        PolyglotError::InvalidOutput(
            "database storage contains unexpected files, links or exceeds 16 MiB".into(),
        )
    };
    let safe = |meta: &fs::Metadata| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
        !meta.file_type().is_symlink()
    };
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || !safe(&meta) {
        return Err(invalid());
    }
    let mut count = 0;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if entry.file_name() != "state.sqlite"
            || !meta.is_file()
            || !safe(&meta)
            || meta.len() > 16 * 1024 * 1024
        {
            return Err(invalid());
        }
        count += 1;
    }
    if require_database && count != 1 {
        return Err(invalid());
    }
    Ok(())
}

fn execute_component(
    capability_id: &str,
    component: &PolyglotComponent,
    runtime_root: &Path,
    case_dir: &Path,
    case_index: usize,
    input: &serde_json::Value,
) -> Result<serde_json::Value, PolyglotError> {
    execute_component_with_storage(
        capability_id,
        component,
        runtime_root,
        case_dir,
        case_index,
        input,
        None,
    )
}

fn execute_component_with_storage(
    capability_id: &str,
    component: &PolyglotComponent,
    runtime_root: &Path,
    case_dir: &Path,
    case_index: usize,
    input: &serde_json::Value,
    storage: Option<(&Path, bool)>,
) -> Result<serde_json::Value, PolyglotError> {
    let mode = match storage {
        Some((root, readonly)) => ComponentMode::Storage { root, readonly },
        None => ComponentMode::Stateless,
    };
    execute_component_in_mode(
        capability_id,
        component,
        runtime_root,
        case_dir,
        case_index,
        input,
        mode,
    )
}

enum ComponentMode<'a> {
    Stateless,
    Storage {
        root: &'a Path,
        readonly: bool,
    },
    Session {
        root: &'a Path,
        requests: &'a [PolyglotContractCase],
        coordinator: &'a ServiceWaveCoordinator<'a>,
        session_index: usize,
    },
}

fn execute_component_in_mode(
    capability_id: &str,
    component: &PolyglotComponent,
    runtime_root: &Path,
    case_dir: &Path,
    case_index: usize,
    input: &serde_json::Value,
    mode: ComponentMode<'_>,
) -> Result<serde_json::Value, PolyglotError> {
    execute_component_in_mode_with_dependencies(
        capability_id,
        component,
        runtime_root,
        case_dir,
        case_index,
        input,
        (mode, None),
    )
}

fn execute_component_in_mode_with_dependencies(
    capability_id: &str,
    component: &PolyglotComponent,
    runtime_root: &Path,
    case_dir: &Path,
    case_index: usize,
    input: &serde_json::Value,
    execution: (ComponentMode<'_>, Option<&Path>),
) -> Result<serde_json::Value, PolyglotError> {
    execute_component_captured(
        capability_id,
        component,
        runtime_root,
        case_dir,
        case_index,
        input,
        execution,
    )
    .map(|output| output.value)
}

fn execute_component_captured(
    capability_id: &str,
    component: &PolyglotComponent,
    runtime_root: &Path,
    case_dir: &Path,
    case_index: usize,
    input: &serde_json::Value,
    execution: (ComponentMode<'_>, Option<&Path>),
) -> Result<VerifiedProcessOutput, PolyglotError> {
    let (mode, dependency_root) = execution;
    let (storage, session) = match mode {
        ComponentMode::Stateless => (None, None),
        ComponentMode::Storage { root, readonly } => (Some((root, readonly)), None),
        ComponentMode::Session {
            root,
            requests,
            coordinator,
            session_index,
        } => (
            Some((root, false)),
            Some((requests, coordinator, session_index)),
        ),
    };
    fs::create_dir(case_dir)?;
    let case_name = case_dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| PolyglotError::InvalidOutput("invalid contract case path".into()))?;
    let request_dir = case_dir
        .parent()
        .ok_or_else(|| PolyglotError::InvalidOutput("contract case has no parent".into()))?
        .join(format!(".{case_name}-request"));
    fs::create_dir(&request_dir)?;
    fs::write(request_dir.join("input.json"), serde_json::to_vec(input)?)?;

    let image_id = &component.runtime_image_id;
    let entrypoint = component.entrypoint.to_string_lossy().replace('\\', "/");
    let script = if let Some(root) = dependency_root {
        crate::polyglot_dependencies::validate_prepared(root, component.language, runtime_root)?;
        crate::polyglot_dependencies::dependency_runtime_script(
            component.language,
            runtime_script(component.language),
            root,
        )?
    } else {
        runtime_script(component.language).to_owned()
    };

    let name = format!("composer-polyglot-{}", Uuid::new_v4().simple());
    let mut command = Command::new("docker");
    command.args(["run", "--rm", "--pull=never", "--name", &name]);
    if native_auto_entry(component.language, &component.entrypoint) {
        let staged = verify_capsule(
            &runtime_root
                .parent()
                .ok_or_else(|| PolyglotError::InvalidOutput("missing runtime parent".into()))?
                .join("capsule"),
        )?;
        let original = verify_capsule(&component.capsule_root)?;
        if staged.verification.manifest_sha256 != original.verification.manifest_sha256 {
            return Err(PolyglotError::InvalidOutput(
                "native staged capsule differs from reviewed source".into(),
            ));
        }
        let units = native_auto_units(&staged, component.language)?;
        command.args([
            "--env",
            &format!("COMPOSER_NATIVE_UNITS={}", units.join(" ")),
        ]);
    }
    if let Some((_, coordinator, index)) = session {
        if let Some(database) = coordinator.postgres {
            command.args([
                "--env",
                "COMPOSER_POSTGRES_HOST=composer-db",
                "--env",
                "COMPOSER_POSTGRES_USER=composer_worker",
                "--env",
                "COMPOSER_POSTGRES_DB=postgres",
                "--env",
                &format!("COMPOSER_POSTGRES_PASSWORD={}", database.password),
            ]);
        }
        if let Some(network) = coordinator.network_id {
            command.args([
                "--network",
                network,
                "--network-alias",
                &format!("worker-{}", index + 1),
                "--dns",
                "127.0.0.1",
                "--env",
                "COMPOSER_PRIVATE_NETWORK=1",
            ]);
        } else {
            command.arg("--network=none");
        }
    } else {
        command.arg("--network=none");
    }
    command.args([
        "--ipc=none",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--pids-limit=64",
        "--memory=512m",
        "--cpus=1",
        "--ulimit=nofile=256:256",
        "--user",
        &container_user()?,
        "--tmpfs=/tmp:rw,nosuid,nodev,exec,mode=1777,size=256m",
        "--env",
        &format!("COMPOSER_ENTRYPOINT={entrypoint}"),
        "--mount",
        &mount_arg(runtime_root, "/input", true)?,
        "--mount",
        &mount_arg(&request_dir, "/request", true)?,
        "--mount",
        &mount_arg(case_dir, "/case", false)?,
    ]);
    if let Some((root, readonly)) = storage {
        command.args([
            "--mount",
            &mount_arg(root, "/state", readonly)?,
            "--ulimit",
            "fsize=16777216:16777216",
        ]);
    }
    if let Some(root) = dependency_root {
        command.args(["--mount", &mount_arg(root, "/deps", true)?]);
    }
    command.args(["--entrypoint", "sh", image_id, "-c", &script]);

    let docker_log = fs::File::create(case_dir.join("docker.log"))?;
    let docker_err = docker_log.try_clone()?;
    command.stdout(Stdio::from(docker_log));
    command.stderr(Stdio::from(docker_err));

    let mut child = command
        .spawn()
        .map_err(|error| PolyglotError::Docker(format!("could not launch Docker: {error}")))?;
    let started = Instant::now();
    if let Some((requests, coordinator, session_index)) = session {
        let result = dispatch_service_requests(
            &mut child,
            &request_dir,
            case_dir,
            requests,
            started,
            coordinator,
            session_index,
        );
        if let Err(error) = result {
            let _ = child.kill();
            let _ = child.wait();
            let _ = Command::new("docker").args(["rm", "-f", &name]).output();
            // Only bounded regular files are admitted; ephemeral credentials
            // are never copied to the evidence ledger.
            return Err(match error {
                PolyglotError::ContractFailed {
                    capability_id,
                    case_index,
                    reason,
                } => {
                    let mut diagnostic = format!(
                        "stderr={}; docker={}",
                        read_bounded(&case_dir.join("stderr.log"), 2000),
                        read_bounded(&case_dir.join("docker.log"), 1000)
                    );
                    if let Some(db) = coordinator.postgres {
                        diagnostic = diagnostic.replace(&db.password, "[redacted]");
                    }
                    PolyglotError::ContractFailed {
                        capability_id,
                        case_index,
                        reason: format!("{reason}; {diagnostic}"),
                    }
                }
                other => other,
            });
        }
    }
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > CONTRACT_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let _ = Command::new("docker").args(["rm", "-f", &name]).output();
            return Err(PolyglotError::ContractFailed {
                capability_id: capability_id.to_owned(),
                case_index,
                reason: format!(
                    "sandboxed component exceeded {} seconds",
                    CONTRACT_TIMEOUT.as_secs()
                ),
            });
        }
        thread::sleep(Duration::from_millis(50));
    };

    if !status.success() {
        let stderr = read_bounded(&case_dir.join("stderr.log"), 4000);
        let docker = read_bounded(&case_dir.join("docker.log"), 4000);
        let dependency_log = if dependency_root.is_some() {
            read_bounded(&case_dir.join("dependencies.log"), 4000)
        } else {
            String::new()
        };
        let mut reason = format!(
            "component exited unsuccessfully ({status}); stderr={stderr}; docker={docker}; dependencies={dependency_log}"
        );
        if let Some((_, coordinator, _)) = session
            && let Some(db) = coordinator.postgres
        {
            reason = reason.replace(&db.password, "[redacted]");
        }
        return Err(PolyglotError::ContractFailed {
            capability_id: capability_id.to_owned(),
            case_index,
            reason,
        });
    }

    let output_path = case_dir.join("output.json");
    let metadata =
        fs::symlink_metadata(&output_path).map_err(|_| PolyglotError::ContractFailed {
            capability_id: capability_id.to_owned(),
            case_index,
            reason: "component produced no JSON output".into(),
        })?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(PolyglotError::InvalidOutput(
                "unsafe output reparse point".into(),
            ));
        }
    }
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > MAX_CONTRACT_BYTES as u64
    {
        return Err(PolyglotError::ContractFailed {
            capability_id: capability_id.to_owned(),
            case_index,
            reason: "component JSON output exceeded 1 MiB".into(),
        });
    }

    use std::io::Read;
    let mut raw_json = Vec::new();
    fs::File::open(&output_path)?
        .take((MAX_CONTRACT_BYTES + 1) as u64)
        .read_to_end(&mut raw_json)?;
    if raw_json.len() > MAX_CONTRACT_BYTES {
        return Err(PolyglotError::ContractFailed {
            capability_id: capability_id.to_owned(),
            case_index,
            reason: "component JSON output exceeded 1 MiB".into(),
        });
    }
    let value = serde_json::from_slice(&raw_json).map_err(|_| PolyglotError::ContractFailed {
        capability_id: capability_id.to_owned(),
        case_index,
        reason: "component output was not one JSON value".into(),
    })?;
    Ok(VerifiedProcessOutput {
        case_index,
        raw_json,
        value,
    })
}

/// Release each request only after checking the preceding actual response.
/// The application publishes response-N.json via atomic rename. The request
/// mount is read-only, and no expected outputs are provided to the worker.
fn dispatch_service_requests(
    child: &mut std::process::Child,
    request_dir: &Path,
    case_dir: &Path,
    requests: &[PolyglotContractCase],
    started: Instant,
    coordinator: &ServiceWaveCoordinator<'_>,
    session_index: usize,
) -> Result<(), PolyglotError> {
    let invalid = |i: usize, reason: &str| PolyglotError::ContractFailed {
        capability_id: "persistent-service-session".into(),
        case_index: i,
        reason: reason.into(),
    };
    for (i, request) in requests.iter().enumerate() {
        let index = i + 1;
        let reference = ServiceRequestRef {
            session_index,
            request_index: i,
        };
        while !coordinator.ready(reference)? {
            if started.elapsed() > CONTRACT_TIMEOUT || child.try_wait()?.is_some() {
                return Err(invalid(
                    index,
                    "service exited or timed out waiting for dependencies",
                ));
            }
            thread::sleep(Duration::from_millis(50));
        }
        let response = case_dir.join(format!("response-{index}.json"));
        match fs::symlink_metadata(&response) {
            Ok(_) => return Err(invalid(index, "service responded before request dispatch")),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        if child.try_wait()?.is_some() {
            return Err(invalid(index, "service exited before request"));
        }
        let temp = request_dir.join(format!(".request-{index}.tmp"));
        fs::write(&temp, serde_json::to_vec(&request.input)?)?;
        fs::rename(&temp, request_dir.join(format!("request-{index}.json")))?;
        loop {
            // Inspect exit status before checking the response, so a worker
            // that has just exited after publishing its final response can
            // still have that response admitted.
            let exited = child.try_wait()?.is_some();
            if coordinator
                .failed
                .load(std::sync::atomic::Ordering::Acquire)
            {
                return Err(invalid(index, "peer session failed"));
            }
            if started.elapsed() > CONTRACT_TIMEOUT {
                return Err(invalid(
                    index,
                    "persistent service exceeded session deadline",
                ));
            }
            match fs::symlink_metadata(&response) {
                Ok(meta) => {
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        if meta.file_attributes() & 0x400 != 0 {
                            return Err(invalid(index, "unsafe response reparse point"));
                        }
                    }
                    if !meta.is_file()
                        || meta.file_type().is_symlink()
                        || meta.len() > (MAX_CONTRACT_BYTES / 4) as u64
                    {
                        return Err(invalid(index, "unsafe or oversized service response"));
                    }
                    let actual: serde_json::Value = serde_json::from_slice(&fs::read(&response)?)?;
                    if actual != request.expected_output {
                        return Err(PolyglotError::OutputMismatch {
                            capability_id: "persistent-service-session".into(),
                            case_index: index,
                            reason: "persistent service response differs from independent contract"
                                .into(),
                        });
                    }
                    break;
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            if exited {
                return Err(invalid(index, "service exited before responding"));
            }
            thread::sleep(Duration::from_millis(50));
        }
        coordinator.complete(reference)?;
    }
    Ok(())
}

fn runtime_script(language: SourceLanguage) -> &'static str {
    match language {
        SourceLanguage::C => {
            r#"set -eu; set --; math=0; case "$COMPOSER_ENTRYPOINT" in composer-native-auto) set -f; for unit in $COMPOSER_NATIVE_UNITS; do set -- "$@" "/input/$unit"; done; math=1;; composer-native.txt|*/composer-native.txt) while IFS= read -r unit; do case "$unit" in lib:m) math=1;; *) set -- "$@" "/input/$unit";; esac; done < "/input/$COMPOSER_ENTRYPOINT";; *) set -- "/input/$COMPOSER_ENTRYPOINT";; esac; if [ "$math" = 1 ]; then set -- "$@" -lm; fi; gcc -std=c17 -O0 -Wall -Wextra -o /tmp/component "$@" 2> /case/stderr.log; /tmp/component < /request/input.json > /case/output.json 2>> /case/stderr.log"#
        }
        SourceLanguage::Cpp => {
            r#"set -eu; set --; math=0; case "$COMPOSER_ENTRYPOINT" in composer-native-auto) set -f; for unit in $COMPOSER_NATIVE_UNITS; do set -- "$@" "/input/$unit"; done; math=1;; composer-native.txt|*/composer-native.txt) while IFS= read -r unit; do case "$unit" in lib:m) math=1;; *) set -- "$@" "/input/$unit";; esac; done < "/input/$COMPOSER_ENTRYPOINT";; *) set -- "/input/$COMPOSER_ENTRYPOINT";; esac; if [ "$math" = 1 ]; then set -- "$@" -lm; fi; g++ -std=c++17 -O0 -Wall -Wextra -o /tmp/component "$@" 2> /case/stderr.log; /tmp/component < /request/input.json > /case/output.json 2>> /case/stderr.log"#
        }
        SourceLanguage::Rust => {
            r#"set -eu; mkdir -p /tmp/work; cp -R /input/. /tmp/work/; CARGO_HOME=/tmp/cargo CARGO_TARGET_DIR=/tmp/target cargo run --offline --quiet --manifest-path "/tmp/work/$COMPOSER_ENTRYPOINT" < /request/input.json > /case/output.json 2> /case/stderr.log"#
        }
        SourceLanguage::Python => {
            r#"set -eu; python3 "/input/$COMPOSER_ENTRYPOINT" < /request/input.json > /case/output.json 2> /case/stderr.log"#
        }
        SourceLanguage::JavaScript => {
            r#"set -eu; node "/input/$COMPOSER_ENTRYPOINT" < /request/input.json > /case/output.json 2> /case/stderr.log"#
        }
        SourceLanguage::TypeScript => {
            r#"set -eu; node --experimental-strip-types "/input/$COMPOSER_ENTRYPOINT" < /request/input.json > /case/output.json 2> /case/stderr.log"#
        }
        SourceLanguage::Tsx => {
            r#"echo "TSX requires an explicit reviewed transpilation boundary" > /case/stderr.log; exit 78"#
        }
        SourceLanguage::Go => {
            r#"set -eu; export GOCACHE=/tmp/go-build GOPATH=/tmp/go GOPROXY=off GOSUMDB=off GOTOOLCHAIN=local GOWORK=off CGO_ENABLED=0; case "$COMPOSER_ENTRYPOINT" in go.mod|*/go.mod) cd "/input/$(dirname "$COMPOSER_ENTRYPOINT")"; GOFLAGS=-mod=readonly go run . < /request/input.json > /case/output.json 2> /case/stderr.log ;; *) go run "/input/$COMPOSER_ENTRYPOINT" < /request/input.json > /case/output.json 2> /case/stderr.log ;; esac"#
        }
    }
}

fn copy_verified_capsule(
    verified: &crate::VerifiedCapsule,
    destination: &Path,
) -> Result<(), PolyglotError> {
    for file in &verified.manifest.files {
        let relative = safe_relative(Path::new(&file.capsule_path))?;
        let source = verified.root.join(&relative);
        let target = destination.join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, target)?;
    }
    fs::copy(
        verified.root.join("manifest.json"),
        destination.join("manifest.json"),
    )?;
    Ok(())
}

fn materialize_runtime_tree(
    verified: &crate::VerifiedCapsule,
    destination: &Path,
) -> Result<(), PolyglotError> {
    fs::create_dir(destination)?;
    let mut seen = HashSet::new();

    for file in &verified.manifest.files {
        if !matches!(file.file_kind.as_str(), "source" | "dependency_manifest") {
            continue;
        }
        let Some(original_relative) = file.source_path.as_deref() else {
            continue;
        };
        let original_relative = safe_relative(original_relative)?;
        let key = original_relative
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if !seen.insert(key) {
            return Err(PolyglotError::InvalidOutput(format!(
                "duplicate runtime path reconstructed from capsule: {}",
                original_relative.display()
            )));
        }

        let capsule_relative = safe_relative(Path::new(&file.capsule_path))?;
        let source = verified.root.join(capsule_relative);
        let target = destination.join(&original_relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, target)?;
    }

    Ok(())
}

fn copy_target_tree(source: &Path, destination: &Path) -> Result<(), PolyglotError> {
    fs::create_dir(destination)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    copy_target_directory(source, destination, &mut files, &mut bytes, 0)
}

fn copy_target_directory(
    source: &Path,
    destination: &Path,
    files: &mut usize,
    bytes: &mut u64,
    depth: usize,
) -> Result<(), PolyglotError> {
    if depth > 24 || *files > 50_000 || *bytes > 1024 * 1024 * 1024 {
        return Err(PolyglotError::TargetCopyLimit);
    }
    let mut entries = fs::read_dir(source)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let source_path = entry.path();
        let target_path = destination.join(&name);
        let metadata = fs::symlink_metadata(&source_path)?;
        if metadata.file_type().is_symlink() {
            return Err(PolyglotError::TargetSymlink(source_path));
        }
        if metadata.is_dir() {
            fs::create_dir(&target_path)?;
            copy_target_directory(&source_path, &target_path, files, bytes, depth + 1)?;
        } else if metadata.is_file() {
            *files += 1;
            *bytes = bytes.saturating_add(metadata.len());
            if *files > 50_000 || *bytes > 1024 * 1024 * 1024 {
                return Err(PolyglotError::TargetCopyLimit);
            }
            fs::copy(source_path, target_path)?;
        }
    }
    Ok(())
}

fn safe_relative(path: &Path) -> Result<PathBuf, PolyglotError> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || !path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(PolyglotError::InvalidOutput(format!(
            "unsafe relative path: {}",
            path.display()
        )));
    }
    Ok(path.to_path_buf())
}

pub(crate) fn mount_arg(
    path: &Path,
    target: &str,
    readonly: bool,
) -> Result<String, PolyglotError> {
    let source = path.canonicalize()?.to_string_lossy().into_owned();
    #[cfg(windows)]
    let source = {
        if source.starts_with(r"\\?\UNC\") {
            return Err(PolyglotError::Docker(
                "UNC Docker volume paths are not supported".into(),
            ));
        }
        source.strip_prefix(r"\\?\").unwrap_or(&source).to_owned()
    };
    if source.contains(',') || source.contains('\n') || source.contains('\r') {
        return Err(PolyglotError::Docker(
            "unsupported Docker mount path characters".into(),
        ));
    }
    Ok(format!(
        "type=bind,source={source},target={target}{}",
        if readonly { ",readonly" } else { "" }
    ))
}

#[cfg(windows)]
pub(crate) fn container_user() -> Result<String, PolyglotError> {
    Ok("65534:65534".into())
}

#[cfg(unix)]
pub(crate) fn container_user() -> Result<String, PolyglotError> {
    let mut values = Vec::new();
    for flag in ["-u", "-g"] {
        let output = Command::new("id").arg(flag).output().map_err(|error| {
            PolyglotError::Docker(format!("could not get host identity: {error}"))
        })?;
        if !output.status.success() {
            return Err(PolyglotError::Docker(
                "could not get non-root host identity".into(),
            ));
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if value.is_empty() || value == "0" || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(PolyglotError::Docker(
                "polyglot verification requires a non-root Unix identity".into(),
            ));
        }
        values.push(value);
    }
    Ok(format!("{}:{}", values[0], values[1]))
}

fn read_bounded(path: &Path, limit: usize) -> String {
    use std::io::Read;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return String::new();
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return String::new();
        }
    }
    if !meta.is_file() || meta.file_type().is_symlink() {
        return String::new();
    }
    let Ok(file) = fs::File::open(path) else {
        return String::new();
    };
    let mut bytes = Vec::new();
    if file.take(limit as u64).read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires Docker with the immutable local PostgreSQL 16 image"]
    fn live_two_postgres_coordinator_process_restart() {
        use super::*;
        let journal_path = std::env::var_os("COMPOSER_TEST_2PC_DECISION");
        if let Some(path) = journal_path {
            let path = PathBuf::from(path);
            match std::env::var("COMPOSER_TEST_2PC_PHASE").as_deref() {
                Ok("commit-primary-then-exit") => {
                    let decision = load_two_phase_commit(&path).unwrap();
                    assert_eq!(
                        DisposablePostgres::container_id(&decision.primary_name).unwrap(),
                        decision.primary_container_id
                    );
                    DisposablePostgres::query_named(
                        &decision.primary_name,
                        &format!("COMMIT PREPARED '{}'", decision.primary_gid),
                    )
                    .unwrap();
                    // This subprocess is the short-lived coordinator, not
                    // either PostgreSQL server or the supervising test runner.
                    std::process::exit(73);
                }
                Ok("recover-in-fresh-process") => {
                    let evidence = recover_two_phase_commit(&path).unwrap();
                    assert_eq!(evidence["participants_verified"], 2);
                    println!("recovery evidence: {evidence}");
                    return;
                }
                _ => panic!("unknown test coordinator phase"),
            }
        }
        let image = std::env::var("COMPOSER_POSTGRES_IMAGE_ID")
            .expect("immutable local PostgreSQL 16 image ID required");
        validate_image_id(&image).unwrap();
        verify_local_image_id(&image).unwrap();
        let exe = std::env::current_exe().unwrap();
        // Repeat against separate fresh instances and decisions; no state
        // or credentials are inherited from the previous trial.
        for trial in 0..2 {
            let network = PrivateServiceNetwork::create().unwrap();
            let primary = DisposablePostgres::start(&image, &network).unwrap();
            let secondary =
                DisposablePostgres::start_as(&image, &network, "composer-db-secondary").unwrap();
            let parent = std::env::temp_dir().join(format!(
                "composer-two-phase-restart-{}-{}-{}",
                std::process::id(),
                trial,
                Uuid::new_v4().simple()
            ));
            primary
                .query("INSERT INTO public.state VALUES ('value',2)")
                .unwrap();
            let gid_first = Uuid::new_v4().simple().to_string();
            let gid_second = Uuid::new_v4().simple().to_string();
            primary.query(&format!(
                "BEGIN; UPDATE public.state SET value=value+3 WHERE key='value'; PREPARE TRANSACTION '{gid_first}'"
            )).unwrap();
            secondary.query(&format!(
                "BEGIN; INSERT INTO public.state VALUES ('value',7); PREPARE TRANSACTION '{gid_second}'"
            )).unwrap();
            assert_eq!(primary.prepared_count(&gid_first).unwrap(), 1);
            assert_eq!(secondary.prepared_count(&gid_second).unwrap(), 1);
            assert_eq!(primary.rows().unwrap(), serde_json::json!({"value":2}));
            assert_eq!(secondary.rows().unwrap(), serde_json::json!({}));
            let decision = TwoPhaseCommitDecision {
                version: 1,
                action: "commit".into(),
                primary_name: primary.name.clone(),
                secondary_name: secondary.name.clone(),
                primary_container_id: DisposablePostgres::container_id(&primary.name).unwrap(),
                secondary_container_id: DisposablePostgres::container_id(&secondary.name).unwrap(),
                primary_gid: gid_first.clone(),
                secondary_gid: gid_second.clone(),
                primary_before: 2,
                primary_after: 5,
                secondary_after: 7,
            };
            let path = record_two_phase_commit(&parent, &decision).unwrap();
            // Accidental journal corruption must fail before touching either
            // participant. The integrity hash is not a MAC against an attacker.
            let bad_dir = parent.join("corrupt");
            fs::create_dir(&bad_dir).unwrap();
            let bad_path = bad_dir.join("decision.json");
            let data = String::from_utf8(fs::read(&path).unwrap()).unwrap();
            assert!(data.contains("\"primary_after\":5"));
            fs::write(
                &bad_path,
                data.replace("\"primary_after\":5", "\"primary_after\":6"),
            )
            .unwrap();
            assert!(recover_two_phase_commit(&bad_path).is_err());
            assert_eq!(primary.prepared_count(&gid_first).unwrap(), 1);
            assert_eq!(secondary.prepared_count(&gid_second).unwrap(), 1);
            let child = |phase: &str| -> std::process::Output {
                Command::new(&exe)
                    .args([
                        "--exact",
                        "polyglot::tests::live_two_postgres_coordinator_process_restart",
                        "--ignored",
                        "--nocapture",
                    ])
                    .env("COMPOSER_TEST_2PC_DECISION", &path)
                    .env("COMPOSER_TEST_2PC_PHASE", phase)
                    .output()
                    .unwrap()
            };
            let crashed = child("commit-primary-then-exit");
            assert_eq!(
                crashed.status.code(),
                Some(73),
                "coordinator child did not exit as injected: {} {}",
                String::from_utf8_lossy(&crashed.stdout),
                String::from_utf8_lossy(&crashed.stderr)
            );
            // The aborted coordinator left one committed and one prepared;
            // neither database is reset and no other process is terminated.
            assert_eq!(primary.prepared_count(&gid_first).unwrap(), 0);
            assert_eq!(primary.rows().unwrap(), serde_json::json!({"value":5}));
            assert_eq!(secondary.prepared_count(&gid_second).unwrap(), 1);
            assert_eq!(secondary.rows().unwrap(), serde_json::json!({}));
            let recovered = child("recover-in-fresh-process");
            assert!(
                recovered.status.success(),
                "{} {}",
                String::from_utf8_lossy(&recovered.stdout),
                String::from_utf8_lossy(&recovered.stderr)
            );
            assert_eq!(primary.rows().unwrap(), serde_json::json!({"value":5}));
            assert_eq!(secondary.rows().unwrap(), serde_json::json!({"value":7}));
            assert_eq!(primary.prepared_count(&gid_first).unwrap(), 0);
            assert_eq!(secondary.prepared_count(&gid_second).unwrap(), 0);
            let replay = child("recover-in-fresh-process");
            assert!(
                replay.status.success(),
                "{} {}",
                String::from_utf8_lossy(&replay.stdout),
                String::from_utf8_lossy(&replay.stderr)
            );
            assert!(
                String::from_utf8_lossy(&replay.stdout).contains("\"already_committed\":2"),
                "idempotence evidence missing: {}",
                String::from_utf8_lossy(&replay.stdout)
            );
            secondary.remove().unwrap();
            primary.remove().unwrap();
            network.remove().unwrap();
            fs::remove_dir_all(parent).unwrap();
            println!(
                "trial {trial}: child exited 73; new process recovered two PostgreSQL instances; repeat replay idempotent"
            );
        }
    }

    #[test]
    #[ignore = "requires Docker and an exact local Python image ID"]
    fn live_private_service_bridge_isolates_independent_canaries() {
        use super::*;
        let image = std::env::var("COMPOSER_PYTHON_IMAGE_ID").expect("pinned Python image");
        validate_image_id(&image).unwrap();
        verify_local_image_id(&image).unwrap();
        // A separate, controlled network is the negative-control destination.
        // No real external hosts or other user containers are contacted.
        let inside = PrivateServiceNetwork::create().unwrap();
        let outside = PrivateServiceNetwork::create().unwrap();
        let names = [
            format!("composer-isolation-canary-{}", Uuid::new_v4().simple()),
            format!("composer-isolation-canary-{}", Uuid::new_v4().simple()),
        ];
        struct Canaries([String; 2]);
        impl Drop for Canaries {
            fn drop(&mut self) {
                for name in &self.0 {
                    let _ = Command::new("docker").args(["rm", "-f", name]).output();
                }
            }
        }
        let canaries = Canaries(names);
        let marker = Uuid::new_v4().simple().to_string();
        for (i, network) in [&inside, &outside].into_iter().enumerate() {
            let response=Command::new("docker").args([
                "run","-d","--rm","--pull=never","--name",&canaries.0[i],
                "--network",&network.id,"--network-alias","canary",
                "--dns","127.0.0.1","--read-only","--cap-drop=ALL",
                "--security-opt=no-new-privileges","--user","65534:65534",
                "--memory=128m","--cpus=0.5","--pids-limit=32",
                "--env",&format!("MARKER={marker}-{i}"),"--entrypoint","python3",&image,
                "-c","import os,socket; s=socket.socket(); s.bind(('0.0.0.0',8080)); s.listen();\nwhile True:\n c,_=s.accept(); c.sendall(os.environ['MARKER'].encode()); c.close()"
            ]).output().unwrap();
            assert!(
                response.status.success(),
                "{}",
                String::from_utf8_lossy(&response.stderr)
            );
        }
        let mut addresses = Vec::new();
        for (i, network) in [&inside, &outside].into_iter().enumerate() {
            let out = Command::new("docker")
                .args(["inspect", &canaries.0[i]])
                .output()
                .unwrap();
            assert!(out.status.success());
            let info: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let networks = info[0]["NetworkSettings"]["Networks"].as_object().unwrap();
            assert_eq!(networks.len(), 1);
            let endpoint = networks.values().next().unwrap();
            assert_eq!(endpoint["NetworkID"], network.id);
            assert!(
                info[0]["HostConfig"]["PortBindings"]
                    .as_object()
                    .is_none_or(|m| m.is_empty())
            );
            let ip = endpoint["IPAddress"].as_str().unwrap();
            ip.parse::<std::net::Ipv4Addr>().unwrap();
            addresses.push(ip.to_owned());
        }
        // Independent probe, using only the two test-owned canary addresses.
        let probe = |network: &PrivateServiceNetwork, own: usize, other: usize| {
            let out=Command::new("docker").args([
                "run","--rm","--pull=never","--network",&network.id,
                "--dns","127.0.0.1","--read-only","--cap-drop=ALL",
                "--security-opt=no-new-privileges","--user","65534:65534",
                "--memory=128m","--cpus=0.5","--pids-limit=32",
                "--entrypoint","python3",&image,"-c",
                r#"import socket,sys,time
def read(host):
    with socket.create_connection((host,8080),timeout=1) as s:
        return s.recv(128).decode()
for _ in range(30):
    try:
        assert read('canary')==sys.argv[3]
        assert read(sys.argv[1])==sys.argv[3]
        break
    except OSError:
        time.sleep(.1)
else:
    raise RuntimeError('positive control unavailable')
try:
    read(sys.argv[2])
except OSError:
    pass
else:
    raise RuntimeError('cross-network canary unexpectedly reachable')
assert not any(row.split()[1]=='00000000' for row in open('/proc/net/route').read().splitlines()[1:])
print('same-network positive control passed; cross-network TCP blocked; no IPv4 default route')
"#,
                &addresses[own],&addresses[other],&format!("{marker}-{own}")
            ]).output().unwrap();
            assert!(
                out.status.success(),
                "{} {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            println!("{}", String::from_utf8_lossy(&out.stdout));
        };
        probe(&inside, 0, 1);
        probe(&outside, 1, 0);
        drop(canaries);
        let ids = [inside.id.clone(), outside.id.clone()];
        inside.remove().unwrap();
        outside.remove().unwrap();
        for id in ids {
            assert!(
                !Command::new("docker")
                    .args(["network", "inspect", &id])
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        }
    }
    use super::*;

    fn image() -> String {
        format!("sha256:{}", "a".repeat(64))
    }

    fn component(language: SourceLanguage, entrypoint: &str) -> PolyglotComponent {
        PolyglotComponent {
            capsule_root: PathBuf::from("capsule"),
            language,
            entrypoint: PathBuf::from(entrypoint),
            runtime_image_id: image(),
            contract_cases: vec![PolyglotContractCase {
                input: serde_json::json!({"value": 2}),
                expected_output: serde_json::json!({"value": 4}),
            }],
        }
    }

    #[test]
    fn requires_two_runtime_language_families() {
        let options = PolyglotOptions {
            components: vec![
                component(SourceLanguage::JavaScript, "main.js"),
                component(SourceLanguage::TypeScript, "main.ts"),
            ],
            pipeline_cases: vec![PolyglotPipelineCase {
                input: serde_json::json!({"value": 1}),
                expected_output: serde_json::json!({"value": 1}),
            }],
            target_root: PathBuf::from("missing"),
            output_root: PathBuf::from("output"),
            license_reviewed: true,
        };
        assert!(matches!(
            validate_options(&options),
            Err(PolyglotError::MissingTarget(_)) | Err(PolyglotError::DistinctLanguagesRequired)
        ));
        let families = options
            .components
            .iter()
            .map(|item| runtime_family(item.language))
            .collect::<BTreeSet<_>>();
        assert_eq!(families.len(), 1);
    }

    #[test]
    fn single_runtime_graph_is_explicit_and_keeps_contract_gate() {
        let root =
            std::env::temp_dir().join(format!("composer-graph-mode-{}", Uuid::new_v4().simple()));
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        let mut options = PolyglotOptions {
            components: vec![
                component(SourceLanguage::JavaScript, "main.js"),
                component(SourceLanguage::JavaScript, "index.js"),
            ],
            pipeline_cases: vec![PolyglotPipelineCase {
                input: serde_json::json!({}),
                expected_output: serde_json::json!({}),
            }],
            target_root: target,
            output_root: root.join("output"),
            license_reviewed: true,
        };
        let strict = validate_options_with_limit(&options, MAX_COMPONENTS, false);
        let single = validate_options_with_limit(&options, MAX_COMPONENTS, true);
        options.components[0].contract_cases.clear();
        let missing = validate_options_with_limit(&options, MAX_COMPONENTS, true);
        fs::remove_dir_all(root).unwrap();
        assert!(matches!(
            strict,
            Err(PolyglotError::DistinctLanguagesRequired)
        ));
        assert!(single.is_ok());
        assert!(matches!(missing, Err(PolyglotError::MissingContract(_))));
    }

    #[test]
    fn candidate_preflight_rejects_missing_independent_contracts() {
        let mut c = component(SourceLanguage::Python, "main.py");
        c.contract_cases.clear();
        let root =
            std::env::temp_dir().join(format!("composer-preflight-{}", Uuid::new_v4().simple()));
        assert!(matches!(
            preflight_verified_process_component(&c, &root),
            Err(PolyglotError::MissingContract(_))
        ));
        assert!(!root.exists());
    }
    #[test]
    fn rejects_mutable_runtime_tags() {
        assert!(validate_image_id("python:3.11").is_err());
        assert!(validate_image_id("sha256:abc").is_err());
        assert!(validate_image_id(&image()).is_ok());
    }

    #[test]
    fn capability_ids_cannot_escape_the_component_directory() {
        assert!(validate_capability_id("python-double").is_ok());
        for value in ["../escape", "a/b", "Upper", "-leading", "trailing-", ""] {
            assert!(validate_capability_id(value).is_err(), "{value}");
        }
    }

    #[test]
    fn validates_language_specific_entrypoints() {
        assert!(validate_entrypoint_shape(SourceLanguage::Python, Path::new("main.py")).is_ok());
        assert!(
            validate_entrypoint_shape(SourceLanguage::JavaScript, Path::new("main.js")).is_ok()
        );
        assert!(
            validate_entrypoint_shape(SourceLanguage::TypeScript, Path::new("main.ts")).is_ok()
        );
        assert!(validate_entrypoint_shape(SourceLanguage::Go, Path::new("main.go")).is_ok());
        assert!(validate_entrypoint_shape(SourceLanguage::Go, Path::new("nested/go.mod")).is_ok());
        assert!(validate_entrypoint_shape(SourceLanguage::Go, Path::new("../go.mod")).is_err());
        assert!(validate_entrypoint_shape(SourceLanguage::Rust, Path::new("Cargo.toml")).is_ok());
        assert!(validate_entrypoint_shape(SourceLanguage::Python, Path::new("types.pyi")).is_err());
        assert!(
            validate_entrypoint_shape(SourceLanguage::JavaScript, Path::new("view.jsx")).is_err()
        );
        assert!(validate_entrypoint_shape(SourceLanguage::Tsx, Path::new("view.tsx")).is_err());
        assert!(
            validate_entrypoint_shape(SourceLanguage::Python, Path::new("../main.py")).is_err()
        );
        assert!(validate_entrypoint_shape(SourceLanguage::Rust, Path::new("src/main.rs")).is_err());
    }

    #[test]
    fn rust_capsule_reconstructs_verified_manifest_and_source_layout() {
        use composer_intelligence::{CapsuleOptions, create_feature_capsule};

        let workspace =
            std::env::temp_dir().join(format!("composer-polyglot-rust-{}", Uuid::new_v4()));
        let source = workspace.join("source");
        let capsule = workspace.join("capsule");
        let runtime = workspace.join("runtime");
        fs::create_dir_all(source.join("src")).unwrap();
        fs::write(
            source.join("Cargo.toml"),
            "[package]\nname = \"polyglot_rust_fixture\"\nversion = \"0.1.0\"\nlicense = \"MIT\"\n",
        )
        .unwrap();
        fs::write(source.join("LICENSE-MIT"), "MIT License\n").unwrap();
        fs::write(
            source.join("src/main.rs"),
            "pub fn double(value: i64) -> i64 { value * 2 }\nfn main() {}\n",
        )
        .unwrap();

        let graph = analyze_repository(&source).unwrap();
        let seed = graph
            .symbols
            .iter()
            .find(|symbol| symbol.name == "double")
            .unwrap();
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "rust-double".into(),
                description: "Double a numeric value".into(),
                seed_symbol_ids: vec![seed.id.clone()],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();

        let verified = verify_capsule(&capsule).unwrap();
        let component = PolyglotComponent {
            capsule_root: capsule,
            language: SourceLanguage::Rust,
            entrypoint: PathBuf::from("Cargo.toml"),
            runtime_image_id: image(),
            contract_cases: vec![PolyglotContractCase {
                input: serde_json::json!({"value": 2}),
                expected_output: serde_json::json!({"value": 4}),
            }],
        };
        validate_component(&component, &verified).unwrap();
        materialize_runtime_tree(&verified, &runtime).unwrap();

        assert!(runtime.join("Cargo.toml").is_file());
        assert!(runtime.join("src/main.rs").is_file());
        assert!(!runtime.join("LICENSE-MIT").exists());

        let _ = fs::remove_dir_all(workspace);
    }

    #[test]
    fn runtime_scripts_do_not_interpolate_user_paths() {
        for language in [
            SourceLanguage::Rust,
            SourceLanguage::Python,
            SourceLanguage::JavaScript,
            SourceLanguage::TypeScript,
            SourceLanguage::Go,
        ] {
            let script = runtime_script(language);
            assert!(script.contains("$COMPOSER_ENTRYPOINT"));
            assert!(!script.contains("capsule_root"));
        }
        assert!(
            runtime_script(SourceLanguage::Tsx)
                .contains("requires an explicit reviewed transpilation boundary")
        );
    }

    #[test]
    #[ignore = "requires Docker plus COMPOSER_PYTHON_IMAGE_ID and COMPOSER_NODE_IMAGE_ID"]
    fn live_python_node_capsules_publish_only_after_both_contracts_pass() {
        use composer_intelligence::{CapsuleOptions, create_feature_capsule};

        let python_image = std::env::var("COMPOSER_PYTHON_IMAGE_ID")
            .expect("set COMPOSER_PYTHON_IMAGE_ID to an exact local sha256 image ID");
        let node_image = std::env::var("COMPOSER_NODE_IMAGE_ID")
            .expect("set COMPOSER_NODE_IMAGE_ID to an exact local sha256 image ID");

        let workspace =
            std::env::temp_dir().join(format!("composer-polyglot-live-{}", Uuid::new_v4()));
        let python_source = workspace.join("python-source");
        let node_source = workspace.join("node-source");
        let target = workspace.join("target");
        let python_capsule = workspace.join("python-capsule");
        let node_capsule = workspace.join("node-capsule");
        let output = workspace.join("composed-app");

        fs::create_dir_all(&python_source).unwrap();
        fs::create_dir_all(&node_source).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(python_source.join("LICENSE-MIT"), "MIT License\n").unwrap();
        fs::write(node_source.join("LICENSE-MIT"), "MIT License\n").unwrap();
        fs::write(target.join("README.md"), "polyglot target\n").unwrap();
        fs::write(
            python_source.join("main.py"),
            r#"import json
import sys

def double(value):
    return value * 2

if __name__ == "__main__":
    request = json.load(sys.stdin)
    print(json.dumps({"value": double(request["value"])}))
"#,
        )
        .unwrap();
        fs::write(
            node_source.join("main.js"),
            r#"const fs = require("fs");

function increment(value) {
  return value + 1;
}

const request = JSON.parse(fs.readFileSync(0, "utf8"));
process.stdout.write(JSON.stringify({ value: increment(request.value) }));
"#,
        )
        .unwrap();

        let python_graph = analyze_repository(&python_source).unwrap();
        let python_seed = python_graph
            .symbols
            .iter()
            .find(|symbol| symbol.name == "double")
            .unwrap();
        create_feature_capsule(
            &python_graph,
            &CapsuleOptions {
                capability_id: "python-double".into(),
                description: "Double a JSON numeric value".into(),
                seed_symbol_ids: vec![python_seed.id.clone()],
                output_dir: python_capsule.clone(),
            },
        )
        .unwrap();

        let node_graph = analyze_repository(&node_source).unwrap();
        let node_seed = node_graph
            .symbols
            .iter()
            .find(|symbol| symbol.name == "increment")
            .unwrap();
        create_feature_capsule(
            &node_graph,
            &CapsuleOptions {
                capability_id: "node-increment".into(),
                description: "Increment a JSON numeric value".into(),
                seed_symbol_ids: vec![node_seed.id.clone()],
                output_dir: node_capsule.clone(),
            },
        )
        .unwrap();

        let result = compose_verified_polyglot(&PolyglotOptions {
            components: vec![
                PolyglotComponent {
                    capsule_root: python_capsule.clone(),
                    language: SourceLanguage::Python,
                    entrypoint: PathBuf::from("main.py"),
                    runtime_image_id: python_image.clone(),
                    contract_cases: vec![PolyglotContractCase {
                        input: serde_json::json!({"value": 4}),
                        expected_output: serde_json::json!({"value": 8}),
                    }],
                },
                PolyglotComponent {
                    capsule_root: node_capsule.clone(),
                    language: SourceLanguage::JavaScript,
                    entrypoint: PathBuf::from("main.js"),
                    runtime_image_id: node_image.clone(),
                    contract_cases: vec![PolyglotContractCase {
                        input: serde_json::json!({"value": 8}),
                        expected_output: serde_json::json!({"value": 9}),
                    }],
                },
            ],
            pipeline_cases: vec![PolyglotPipelineCase {
                input: serde_json::json!({"value": 4}),
                expected_output: serde_json::json!({"value": 9}),
            }],
            target_root: target.clone(),
            output_root: output.clone(),
            license_reviewed: true,
        })
        .unwrap();

        assert_eq!(result.status, "verified_cross_language_pipeline_contracts");
        assert!(!result.target_regression_tests_executed);
        assert_eq!(result.components.len(), 2);
        assert_eq!(result.pipeline_cases_passed, 1);
        assert!(output.join("README.md").is_file());
        assert!(result.evidence_path.is_file());
        assert!(
            output
                .join(".composer/polyglot/components/python-double/capsule/manifest.json")
                .is_file()
        );
        assert!(
            output
                .join(".composer/polyglot/components/node-increment/capsule/manifest.json")
                .is_file()
        );

        let rejected_output = workspace.join("rejected-app");
        let rejected = compose_verified_polyglot(&PolyglotOptions {
            components: vec![
                PolyglotComponent {
                    capsule_root: python_capsule,
                    language: SourceLanguage::Python,
                    entrypoint: PathBuf::from("main.py"),
                    runtime_image_id: python_image,
                    contract_cases: vec![PolyglotContractCase {
                        input: serde_json::json!({"value": 4}),
                        expected_output: serde_json::json!({"value": 8}),
                    }],
                },
                PolyglotComponent {
                    capsule_root: node_capsule,
                    language: SourceLanguage::JavaScript,
                    entrypoint: PathBuf::from("main.js"),
                    runtime_image_id: node_image,
                    contract_cases: vec![PolyglotContractCase {
                        input: serde_json::json!({"value": 8}),
                        expected_output: serde_json::json!({"value": 9}),
                    }],
                },
            ],
            pipeline_cases: vec![PolyglotPipelineCase {
                input: serde_json::json!({"value": 4}),
                expected_output: serde_json::json!({"value": 10}),
            }],
            target_root: target,
            output_root: rejected_output.clone(),
            license_reviewed: true,
        });
        assert!(matches!(
            rejected,
            Err(PolyglotError::OutputMismatch { .. })
        ));
        assert!(!rejected_output.exists());

        let _ = fs::remove_dir_all(workspace);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostgresSchemaContract {
    pub image_id: String,
    pub current: crate::DatabaseSchema,
    pub desired: crate::DatabaseSchema,
}

// Read actual public tables, column types, nullability and ordered primary keys.
// The observer is fixed and is not generated by the application or model.
const SCHEMA_CATALOG: &str = r#"SELECT COALESCE(jsonb_object_agg(c.relname, jsonb_build_object(
'columns', COALESCE((SELECT jsonb_object_agg(a.attname, jsonb_build_object(
'kind', CASE WHEN a.atttypmod<>-1 THEN 'unsupported' ELSE CASE a.atttypid WHEN 20 THEN 'integer' WHEN 25 THEN 'text' WHEN 16 THEN 'boolean' WHEN 17 THEN 'bytes' ELSE 'unsupported' END END,
'nullable', NOT a.attnotnull))
FROM pg_catalog.pg_attribute a WHERE a.attrelid=c.oid AND a.attnum>0 AND NOT a.attisdropped), '{}'::jsonb),
'primary_key', COALESCE((SELECT jsonb_agg(a.attname ORDER BY k.ord)
FROM pg_catalog.pg_index i CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY k(attnum,ord)
JOIN pg_catalog.pg_attribute a ON a.attrelid=c.oid AND a.attnum=k.attnum
WHERE i.indrelid=c.oid AND i.indisprimary AND k.ord<=i.indnkeyatts), '[]'::jsonb)
)), '{}'::jsonb) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
WHERE n.nspname='public' AND c.relkind IN ('r','p')"#;

fn check_schema_catalog(
    observed: &str,
    expected: &crate::DatabaseSchema,
) -> Result<(), PolyglotError> {
    let actual: serde_json::Value = serde_json::from_str(observed)?;
    if actual != serde_json::to_value(&expected.tables)? {
        return Err(PolyglotError::InvalidOutput(
            "independent PostgreSQL catalog differs from typed schema".into(),
        ));
    }
    Ok(())
}

/// Verify generated migrations on a fresh isolated PostgreSQL instance.
/// This is schema-only evidence, not proof that application code uses the schema.
pub fn verify_postgres_schema(
    contract: &PostgresSchemaContract,
) -> Result<serde_json::Value, PolyglotError> {
    use crate::{DatabaseSchema, SchemaMigrationRequest, SqlDialect, compile_schema_migration};
    let compile = |current: DatabaseSchema, desired: DatabaseSchema| {
        compile_schema_migration(&SchemaMigrationRequest {
            dialect: SqlDialect::Postgres,
            current,
            desired,
        })
        .map_err(PolyglotError::InvalidOutput)
    };
    let initial = compile(DatabaseSchema::default(), contract.current.clone())?;
    let migration = compile(contract.current.clone(), contract.desired.clone())?;
    let network = PrivateServiceNetwork::create()?;
    let db = DisposablePostgres::start(&contract.image_id, &network)?;
    // Remove only the fixed verifier-owned fixture before the schema-only check.
    db.query("DROP TABLE public.state;")?;
    check_schema_catalog(&db.query(SCHEMA_CATALOG)?, &DatabaseSchema::default())?;
    if !initial.transactional_sql.is_empty() {
        db.query(&initial.transactional_sql)?;
    }
    check_schema_catalog(&db.query(SCHEMA_CATALOG)?, &contract.current)?;
    if !migration.transactional_sql.is_empty() {
        db.query(&migration.transactional_sql)?;
    }
    let observed = db.query(SCHEMA_CATALOG)?;
    check_schema_catalog(&observed, &contract.desired)?;
    db.remove()?;
    network.remove()?;
    Ok(
        serde_json::json!({"scope":"isolated PostgreSQL schema-only verification","image_id":contract.image_id,
      "initial_sql":initial.transactional_sql,"migration_sql":migration.transactional_sql,
      "observed_tables":serde_json::from_str::<serde_json::Value>(&observed)?}),
    )
}

#[cfg(test)]
mod schema_catalog_tests {
    use super::*;
    #[test]
    fn rejects_wrong_catalog_and_extra_table() {
        let schema: crate::DatabaseSchema = serde_json::from_value(serde_json::json!({"tables":{"items":{"columns":{"id":{"kind":"integer","nullable":false}},"primary_key":["id"]}}})).unwrap();
        let exact = serde_json::to_string(&schema.tables).unwrap();
        assert!(check_schema_catalog(&exact, &schema).is_ok());
        assert!(check_schema_catalog("{}", &schema).is_err());
        let mut wrong = serde_json::to_value(&schema.tables).unwrap();
        wrong["items"]["columns"]["id"]["nullable"] = true.into();
        assert!(check_schema_catalog(&wrong.to_string(), &schema).is_err());
        let mut wrong = serde_json::to_value(&schema.tables).unwrap();
        wrong["extra"] = wrong["items"].clone();
        assert!(check_schema_catalog(&wrong.to_string(), &schema).is_err());
    }

    #[test]
    #[ignore = "requires a reviewed local PostgreSQL Docker image"]
    fn live_postgres_schema_catalog() {
        let contract: PostgresSchemaContract = serde_json::from_value(serde_json::json!({
            "image_id":std::env::var("COMPOSER_POSTGRES_IMAGE_ID").unwrap(),
            "current":{"tables":{"orders":{"columns":{"tenant":{"kind":"text"},"id":{"kind":"integer"}},"primary_key":["tenant","id"]}}},
            "desired":{"tables":{"orders":{"columns":{"tenant":{"kind":"text"},"id":{"kind":"integer"},"paid":{"kind":"boolean","nullable":true}},"primary_key":["tenant","id"]},
                "receipts":{"columns":{"id":{"kind":"integer"},"payload":{"kind":"bytes"}},"primary_key":["id"]}}}
        })).unwrap();
        let proof = verify_postgres_schema(&contract).unwrap();
        assert_eq!(
            proof["observed_tables"],
            serde_json::to_value(&contract.desired.tables).unwrap()
        );
        let mut bad = contract.clone();
        bad.desired.tables.clear();
        assert!(verify_postgres_schema(&bad).is_err());
    }
}

#[cfg(test)]
#[path = "polyglot_go_module_tests.rs"]
mod go_module_tests;

#[cfg(test)]
#[path = "polyglot_native_tests.rs"]
mod native_tests;

#[cfg(test)]
#[path = "polyglot_native_multifile_tests.rs"]
mod native_multifile_tests;

#[path = "relational_postgres.rs"]
mod relational_postgres;
pub use relational_postgres::{
    RelationalPostgresParticipant, RelationalPostgresTransaction,
    verify_relational_postgres_transaction,
};

#[cfg(test)]
#[path = "polyglot_abi_tests.rs"]
mod abi_tests;
