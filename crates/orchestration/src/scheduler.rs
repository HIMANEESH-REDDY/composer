use std::collections::{BTreeMap, HashMap};

use composer_core::{
    ArchitectureDecision, ArchitectureFailureReport, ArchitecturePlan, DecisionCategory,
    DecisionStatus, FailureObservation, repair_architecture,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    BindingManifest, BindingRule, DecisionBinding, DecisionExecutionRecord,
    DecisionExecutionStatus, EXECUTION_SCHEMA_VERSION, EngineEvidence, EngineFamily,
    EvidenceAssurance, ExecutionOutcome, ExecutionSummary, MAX_BINDING_RULES,
    MAX_ENGINE_EXECUTIONS, SchedulerOptions, executor::EngineFailure,
};

#[derive(Debug, Error)]
pub enum OrchestrationError {
    #[error("architecture plan is invalid: {0}")]
    Architecture(String),
    #[error("binding manifest schema_version must be 1")]
    BindingSchema,
    #[error("binding manifest exceeds the {MAX_BINDING_RULES}-rule limit")]
    TooManyBindingRules,
    #[error("binding selector {index} must specify decision_id, subsystem, or category")]
    EmptySelector { index: usize },
    #[error("binding selector {index} matches no architecture decisions")]
    SelectorMatchesNothing { index: usize },
    #[error(
        "binding selector {index} routes {decision_id} to {actual:?}, but the architecture requires {expected:?}"
    )]
    WrongEngineFamily {
        index: usize,
        decision_id: String,
        expected: EngineFamily,
        actual: EngineFamily,
    },
    #[error(
        "binding selector {index} uses {engine:?}, which cannot prove decision category {category:?} for {decision_id}"
    )]
    UnsupportedDecisionCategory {
        index: usize,
        decision_id: String,
        engine: crate::EngineKind,
        category: DecisionCategory,
    },
    #[error("verifier binding selector {index} must name one exact decision_id")]
    VerifierBindingMustBeExact { index: usize },
    #[error("multiple equally specific binding rules match decision {0}")]
    AmbiguousBinding(String),
    #[error("invalid linked discovery for decision {0}")]
    InvalidDiscoveryLink(String),
    #[error("scheduler max_engine_executions must be 1-{MAX_ENGINE_EXECUTIONS}")]
    InvalidExecutionLimit,
    #[error("scheduler engine execution limit exceeded")]
    ExecutionLimitExceeded,
    #[error("could not serialize scheduler evidence: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid reviewed repair alternatives: {0}")]
    InvalidRepairAlternatives(String),
    #[error("automatic repair failed: {0}")]
    Repair(String),
}

pub fn route_family(category: DecisionCategory) -> EngineFamily {
    match category {
        DecisionCategory::Boundary | DecisionCategory::State => EngineFamily::Source,
        DecisionCategory::Interface => EngineFamily::Integration,
        DecisionCategory::FailureRecovery
        | DecisionCategory::Security
        | DecisionCategory::Observability
        | DecisionCategory::Performance
        | DecisionCategory::Verification
        | DecisionCategory::Repair => EngineFamily::Verifier,
    }
}

pub fn execute_architecture(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    options: &SchedulerOptions,
) -> Result<ExecutionOutcome, OrchestrationError> {
    execute_architecture_with_repair(plan, manifest, &BTreeMap::new(), options)
}

/// Retry only explicitly reviewed alternatives with an unchanged verification
/// boundary. Dependents remain blocked until the replacement passes.
pub fn execute_architecture_with_repair(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    alternatives: &BTreeMap<String, Vec<DecisionBinding>>,
    options: &SchedulerOptions,
) -> Result<ExecutionOutcome, OrchestrationError> {
    execute_architecture_internal(plan, manifest, alternatives, options, None, None)
}

/// Advisory local history only reorders reviewed retries; all engines run fresh.
pub fn execute_architecture_with_memory(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    alternatives: &BTreeMap<String, Vec<DecisionBinding>>,
    options: &SchedulerOptions,
    memory_dir: &std::path::Path,
) -> Result<ExecutionOutcome, OrchestrationError> {
    let memory = crate::engineering_memory::EngineeringMemory::open(memory_dir)
        .map_err(|e| OrchestrationError::Repair(format!("engineering memory unavailable: {e}")))?;
    execute_architecture_internal(plan, manifest, alternatives, options, Some(&memory), None)
}

/// Derive source-only recovery queries from an explicitly bound public search.
/// No new execution binding, contract, owner exception or license review is granted.
/// The ordinary repair validator and scheduler enforce the same scope and budget.
pub fn derive_discovery_repairs(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    reviewed: &BTreeMap<String, Vec<DecisionBinding>>,
) -> Result<BTreeMap<String, Vec<DecisionBinding>>, OrchestrationError> {
    plan.validate()
        .map_err(|e| OrchestrationError::Architecture(e.to_string()))?;
    validate_manifest(plan, manifest)?;
    validate_repair_alternatives(plan, manifest, reviewed)?;
    let mut result = reviewed.clone();
    let mut total: usize = result.values().map(Vec::len).sum();
    for decision in &plan.decisions {
        if total >= MAX_BINDING_RULES {
            break;
        }
        if result.contains_key(&decision.id) {
            continue;
        }
        let Some(DecisionBinding::DiscoverPublicGit {
            query,
            limit,
            exclude_owners,
            registry_absent_only,
        }) = resolve_binding(decision, manifest)?
        else {
            continue;
        };
        if !(1..=5).contains(limit)
            || query.len() > 64
            || query.trim_start().starts_with('-')
            || !query
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_'))
        {
            continue;
        }
        let terms: Vec<_> = query.split_whitespace().collect();
        if terms.len() < 2 {
            continue;
        }
        // Preserve original terms and order. Broaden progressively by removing
        // trailing qualifiers, then try the final two terms. Never use model
        // or failure text as a query and never change public-search filters.
        let mut variants = vec![terms[..terms.len() - 1].join(" "), terms[..1].join(" ")];
        if terms.len() > 2 {
            variants.push(terms[terms.len() - 2..].join(" "));
        }
        let mut seen = std::collections::BTreeSet::from([query.trim().to_ascii_lowercase()]);
        let mut candidates = Vec::new();
        for q in variants {
            if total >= MAX_BINDING_RULES {
                break;
            }
            if q.len() < 2 || !seen.insert(q.to_ascii_lowercase()) {
                continue;
            }
            candidates.push(DecisionBinding::DiscoverPublicGit {
                query: q,
                limit: *limit,
                exclude_owners: exclude_owners.clone(),
                registry_absent_only: *registry_absent_only,
            });
            total += 1;
        }
        if !candidates.is_empty() {
            result.insert(decision.id.clone(), candidates);
        }
    }
    validate_repair_alternatives(plan, manifest, &result)?;
    Ok(result)
}

/// Reuse the same scheduler and trusted bindings, allowing a model to propose
/// typed glue only within the reviewed verifier contract and attempt budget.
pub fn execute_architecture_with_model(
    model: &dyn crate::CompositionModel,
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    alternatives: &BTreeMap<String, Vec<DecisionBinding>>,
    options: &SchedulerOptions,
    memory_dir: Option<&std::path::Path>,
) -> Result<ExecutionOutcome, OrchestrationError> {
    let memory = memory_dir
        .map(crate::engineering_memory::EngineeringMemory::open)
        .transpose()
        .map_err(|e| OrchestrationError::Repair(format!("engineering memory unavailable: {e}")))?;
    execute_architecture_internal(
        plan,
        manifest,
        alternatives,
        options,
        memory.as_ref(),
        Some(model),
    )
}

fn execute_architecture_internal(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    alternatives: &BTreeMap<String, Vec<DecisionBinding>>,
    options: &SchedulerOptions,
    memory: Option<&crate::engineering_memory::EngineeringMemory>,
    model: Option<&dyn crate::CompositionModel>,
) -> Result<ExecutionOutcome, OrchestrationError> {
    plan.validate()
        .map_err(|error| OrchestrationError::Architecture(error.to_string()))?;
    validate_manifest(plan, manifest)?;
    validate_repair_alternatives(plan, manifest, alternatives)?;
    if !(1..=MAX_ENGINE_EXECUTIONS).contains(&options.max_engine_executions) {
        return Err(OrchestrationError::InvalidExecutionLimit);
    }

    let source_plan_sha256 = digest_json(plan)?;
    let mut records = initial_records(plan);
    let index_by_id = plan
        .decisions
        .iter()
        .enumerate()
        .map(|(index, decision)| (decision.id.clone(), index))
        .collect::<HashMap<_, _>>();
    let mut cache = BTreeMap::<String, EngineEvidence>::new();
    let mut evidence_by_sha = BTreeMap::<String, EngineEvidence>::new();
    let mut engine_executions = 0usize;
    let mut cached_evidence_reuses = 0usize;
    let mut failures = Vec::<FailureObservation>::new();
    let mut budget_exhausted = false;
    let mut repair_attempts = Vec::new();

    loop {
        let mut progressed = false;

        for decision in &plan.decisions {
            let index = *index_by_id
                .get(&decision.id)
                .expect("validated decision index exists");
            if !matches!(
                records[index].status,
                DecisionExecutionStatus::Pending
                    | DecisionExecutionStatus::AwaitingBinding
                    | DecisionExecutionStatus::Blocked
            ) {
                continue;
            }

            let dependency_state = dependency_state(decision, &records, &index_by_id);
            if dependency_state == DependencyState::Failed {
                if records[index].status != DecisionExecutionStatus::Blocked {
                    records[index].status = DecisionExecutionStatus::Blocked;
                    progressed = true;
                }
                continue;
            }
            if dependency_state != DependencyState::Satisfied {
                continue;
            }

            let Some(binding) = resolve_binding(decision, manifest)? else {
                if records[index].status != DecisionExecutionStatus::AwaitingBinding {
                    records[index].status = DecisionExecutionStatus::AwaitingBinding;
                    progressed = true;
                }
                continue;
            };

            let mut fingerprint = digest_json(binding)?;
            if binding.family() == EngineFamily::Verifier
                || matches!(binding, DecisionBinding::ResolveNativeDependencies { .. })
            {
                fingerprint = digest_json(&(fingerprint, decision.id.as_str()))?;
            }
            records[index].engine = Some(binding.engine_kind());

            if let Some(evidence) = cache.get(&fingerprint).cloned() {
                records[index].status = status_for_evidence(&evidence);
                records[index].evidence_sha256 = Some(evidence.payload_sha256.clone());
                evidence_by_sha
                    .entry(evidence.payload_sha256.clone())
                    .or_insert(evidence);
                records[index].reused_evidence = true;
                cached_evidence_reuses += 1;
                progressed = true;
                continue;
            }

            if engine_executions >= options.max_engine_executions {
                budget_exhausted = true;
                records[index].status = DecisionExecutionStatus::Pending;
                continue;
            }
            engine_executions += 1;

            let ids: Vec<&str> = match binding {
                DecisionBinding::ContractDrivenRust {
                    discovery_decision_id: Some(id),
                    ..
                } => vec![id.as_str()],
                DecisionBinding::ContractBatchRust {
                    discovery_decision_ids,
                    ..
                } => discovery_decision_ids.iter().map(String::as_str).collect(),
                _ => vec![],
            };
            let discovery: Vec<_> = ids
                .iter()
                .filter_map(|id| {
                    records[*index_by_id.get(*id).expect("validated source link")]
                        .evidence_sha256
                        .as_ref()
                        .and_then(|sha| evidence_by_sha.get(sha))
                        .filter(|e| e.engine == crate::EngineKind::DiscoverExternalRust)
                })
                .collect();
            let mut active_binding = binding;
            let mut result = crate::executor::execute_binding_with_model(
                binding,
                &discovery,
                model.map(|m| (m, plan.requirement.as_str())),
            );
            if options.auto_repair
                && let Some(replacements) = alternatives.get(&decision.id)
            {
                let mut ordered = replacements
                    .iter()
                    .map(|replacement| {
                        let mut sha = digest_json(replacement)?;
                        if replacement.family() == EngineFamily::Verifier {
                            sha = digest_json(&(sha, decision.id.as_str()))?;
                        }
                        let score =
                            memory.map_or(0, |m| m.score(&source_plan_sha256, &decision.id, &sha));
                        Ok::<_, serde_json::Error>((score, sha, replacement))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                ordered.sort_by_key(|(score, _, _)| std::cmp::Reverse(*score));
                for (_, replacement_sha, replacement) in ordered {
                    let Err(ref failure) = result else { break };
                    if !retryable_repair_failure(active_binding, failure)
                        || engine_executions >= options.max_engine_executions
                    {
                        break;
                    }
                    if let Some(m) = memory {
                        m.record(&source_plan_sha256, &decision.id, &fingerprint, false);
                    }
                    repair_attempts.push(crate::RepairAttempt {
                        decision_id: decision.id.clone(),
                        binding_sha256: fingerprint.clone(),
                        failure_class: failure.class,
                        failure: failure.message.clone(),
                    });
                    fingerprint = replacement_sha;
                    active_binding = replacement;
                    engine_executions += 1;
                    // A retry is a fresh engine invocation, never cached proof.
                    result = crate::executor::execute_binding_with_model(
                        replacement,
                        &discovery,
                        model.map(|m| (m, plan.requirement.as_str())),
                    );
                }
            }
            match result {
                Ok(evidence) => {
                    let status = status_for_evidence(&evidence);
                    if status == DecisionExecutionStatus::Verified
                        && let Some(m) = memory
                    {
                        m.record(&source_plan_sha256, &decision.id, &fingerprint, true);
                    }
                    cache.insert(fingerprint, evidence.clone());
                    evidence_by_sha
                        .entry(evidence.payload_sha256.clone())
                        .or_insert_with(|| evidence.clone());
                    records[index].status = status;
                    records[index].evidence_sha256 = Some(evidence.payload_sha256.clone());
                    records[index].reused_evidence = false;
                }
                Err(failure) => {
                    if retryable_repair_failure(active_binding, &failure)
                        && let Some(m) = memory
                    {
                        m.record(&source_plan_sha256, &decision.id, &fingerprint, false);
                    }
                    let EngineFailure { class, message } = failure;
                    records[index].status = DecisionExecutionStatus::Failed;
                    records[index].failure_class = Some(class);
                    records[index].failure = Some(message.clone());
                    failures.push(FailureObservation {
                        decision_id: decision.id.clone(),
                        class,
                        evidence: message,
                    });
                }
            }
            progressed = true;
        }

        if !progressed {
            break;
        }
    }

    settle_blocked(plan, &mut records, &index_by_id);
    let mut executed_plan = plan.clone();
    apply_execution_statuses(&mut executed_plan, &records);

    let repair = if options.auto_repair && !failures.is_empty() {
        let report = ArchitectureFailureReport { failures };
        Some(
            repair_architecture(&executed_plan, &report)
                .map_err(|error| OrchestrationError::Repair(error.to_string()))?,
        )
    } else {
        None
    };

    let summary = summarize(
        &records,
        engine_executions,
        cached_evidence_reuses,
        budget_exhausted,
    );
    Ok(ExecutionOutcome {
        schema_version: EXECUTION_SCHEMA_VERSION,
        source_plan_revision: plan.revision,
        source_plan_sha256,
        executed_plan,
        records,
        evidence: evidence_by_sha.into_values().collect(),
        summary,
        repair,
        repair_attempts,
    })
}

/// Both ledgers are retained. A planning proposal is never treated as evidence.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegeneratedExecution {
    pub initial: ExecutionOutcome,
    pub advisory: Option<composer_core::ArchitectureRepair>,
    pub replay: Option<ExecutionOutcome>,
    pub limitation: String,
}

/// One bounded revision following actual eligible verifier failures.
/// All bindings originate in the trusted manifest or reviewed alternatives.
/// Replaying successful write/publication engines is deliberately refused.
pub fn execute_architecture_with_regeneration(
    model: &dyn crate::CompositionModel,
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    alternatives: &BTreeMap<String, Vec<DecisionBinding>>,
    options: &SchedulerOptions,
) -> Result<RegeneratedExecution, OrchestrationError> {
    let reject = |s: &str| OrchestrationError::Repair(s.into());
    if !options.auto_repair
        || !(1..=4).contains(&alternatives.len())
        || alternatives.values().any(|v| v.len() != 1)
        || manifest
            .rules
            .iter()
            .any(|r| r.selector.decision_id.is_none() || r.selector.specificity() != 1)
        || plan.decisions.iter().any(|d| {
            matches!(
                d.status,
                DecisionStatus::Failed | DecisionStatus::Superseded
            )
        })
    {
        return Err(reject(
            "regeneration requires a fresh plan, exact bindings and one to four reviewed alternatives",
        ));
    }
    plan.validate()
        .map_err(|e| OrchestrationError::Architecture(e.to_string()))?;
    validate_manifest(plan, manifest)?;
    validate_repair_alternatives(plan, manifest, alternatives)?;
    for id in alternatives.keys() {
        let original = plan
            .decisions
            .iter()
            .find(|d| &d.id == id)
            .ok_or_else(|| reject("unknown repair decision"))?;
        let primary = resolve_binding(original, manifest)?
            .ok_or_else(|| reject("missing primary binding"))?;
        if primary.family() != EngineFamily::Verifier
            || !matches!(
                original.category,
                DecisionCategory::Verification
                    | DecisionCategory::Repair
                    | DecisionCategory::FailureRecovery
            )
        {
            return Err(reject(
                "regeneration currently requires transactional verifier replacements",
            ));
        }
    }
    let mut budget = options.clone();
    budget.auto_repair = false;
    let initial = execute_architecture(plan, manifest, &budget)?;
    let mut outcome = RegeneratedExecution {
        initial, advisory: None, replay: None,
        limitation: "One revision, up to four reviewed verifier replacements; publication is per engine, not application-wide atomic.".into(),
    };
    if outcome.initial.summary.budget_exhausted {
        outcome.limitation = "Replay refused: initial execution budget exhausted.".into();
        return Ok(outcome);
    }
    if outcome.initial.summary.failed == 0 {
        return Ok(outcome);
    }
    if outcome.initial.summary.failed > alternatives.len()
        || outcome.initial.records.iter().any(|r| {
            matches!(
                r.status,
                DecisionExecutionStatus::Executed | DecisionExecutionStatus::Verified
            ) && !matches!(
                r.engine,
                Some(crate::EngineKind::AnalyzeRepository | crate::EngineKind::PlanCompatibility)
            )
        })
    {
        outcome.limitation =
            "Replay refused: unreviewed failures or previously successful non-read-only engines."
                .into();
        return Ok(outcome);
    }
    let mut failures = Vec::new();
    for failure in outcome
        .initial
        .records
        .iter()
        .filter(|r| r.status == DecisionExecutionStatus::Failed)
    {
        let id = &failure.decision_id;
        let Some(_) = alternatives.get(id) else {
            outcome.limitation = "Failure lacks a reviewed alternative.".into();
            return Ok(outcome);
        };
        let original = plan
            .decisions
            .iter()
            .find(|d| &d.id == id)
            .ok_or_else(|| reject("missing failed decision"))?;
        let primary = resolve_binding(original, manifest)?
            .ok_or_else(|| reject("missing primary binding"))?;
        let observed = EngineFailure {
            class: failure
                .failure_class
                .ok_or_else(|| reject("missing failure class"))?,
            message: failure
                .failure
                .clone()
                .ok_or_else(|| reject("missing failure evidence"))?,
        };
        if !retryable_repair_failure(primary, &observed) {
            outcome.limitation =
                "At least one failure is not eligible for a reviewed retry.".into();
            return Ok(outcome);
        }
        failures.push(FailureObservation {
            decision_id: id.clone(),
            class: observed.class,
            evidence: observed.message,
        });
    }
    let remaining = options
        .max_engine_executions
        .saturating_sub(outcome.initial.summary.engine_executions);
    if remaining < failures.len() {
        outcome.limitation = "Global engine budget exhausted before regeneration.".into();
        return Ok(outcome);
    }
    let report = ArchitectureFailureReport { failures };
    let proposal = match crate::assisted::request_regeneration_proposal(
        model,
        &outcome.initial.executed_plan,
        &report,
    ) {
        Ok(p) => p,
        Err(e) => {
            outcome.limitation = format!("Regeneration proposal rejected: {e}");
            return Ok(outcome);
        }
    };
    let (advisory, revised) =
        composer_core::executable_regeneration(&outcome.initial.executed_plan, &report, &proposal)
            .map_err(|e| OrchestrationError::Repair(e.to_string()))?;
    let mut remapped = manifest.clone();
    for action in &advisory.actions {
        let id = &action.failed_decision_id;
        let rule = remapped
            .rules
            .iter_mut()
            .find(|r| r.selector.decision_id.as_ref() == Some(id))
            .ok_or_else(|| reject("missing exact replacement rule"))?;
        rule.selector.decision_id = Some(action.verification_decision_id.clone());
        rule.binding = alternatives[id][0].clone();
    }
    budget.max_engine_executions = remaining;
    // Fresh scheduler state: no cross-revision proof cache or inherited success.
    outcome.advisory = Some(advisory);
    outcome.replay = Some(execute_architecture(&revised, &remapped, &budget)?);
    Ok(outcome)
}

/// Atomic publication of a complete, explicitly bound graph of reviewed
/// Rust and polyglot component outputs. This is not proof of arbitrary application behavior.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtomicArchitectureResult {
    pub published: bool,
    pub output_root: std::path::PathBuf,
    /// Relative paths under output_root, not the historical staging paths in evidence.
    pub components: BTreeMap<String, String>,
    pub execution: ExecutionOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application_verification: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application_failure: Option<String>,
}

/// Independently authored ordered contract covering every staged polyglot group.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationPipelineContract {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distributed_relational: Option<crate::DistributedRelationalBuild>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relational_build: Option<crate::RelationalBuildContract>,
    /// Optional independent schema-only verification on an isolated PostgreSQL instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postgres_schema: Option<composer_integration::PostgresSchemaContract>,
    pub group_decision_ids: Vec<String>,
    pub cases: Vec<composer_integration::PolyglotPipelineCase>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_traces: Vec<composer_integration::ApplicationStateTrace>,
}

fn atomic_error(e: impl std::fmt::Display) -> OrchestrationError {
    OrchestrationError::Repair(format!("atomic publication: {e}"))
}

/// First supported transaction scope: Windows, a trusted exclusive parent,
/// two to sixteen reviewed Rust or polyglot outputs, exact bindings and no
/// in-place writers. No output is exposed at the requested destination
/// until every decision has completed with its required assurance.
pub fn execute_atomic_architecture(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    output_root: &std::path::Path,
    options: &SchedulerOptions,
) -> Result<AtomicArchitectureResult, OrchestrationError> {
    execute_atomic_architecture_with_pipeline(plan, manifest, output_root, options, None)
}

pub fn execute_atomic_architecture_with_pipeline(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    output_root: &std::path::Path,
    options: &SchedulerOptions,
    application: Option<&ApplicationPipelineContract>,
) -> Result<AtomicArchitectureResult, OrchestrationError> {
    use std::{
        collections::BTreeSet,
        fs,
        path::{Component, Path},
        time::{SystemTime, UNIX_EPOCH},
    };
    if !cfg!(windows) {
        return Err(atomic_error(
            "Windows directory publication is the currently supported platform",
        ));
    }
    plan.validate().map_err(atomic_error)?;
    validate_manifest(plan, manifest)?;
    if !(2..=16).contains(&plan.decisions.len())
        || manifest.rules.len() != plan.decisions.len()
        || plan.decisions.iter().any(|d| {
            matches!(
                d.status,
                DecisionStatus::Failed | DecisionStatus::Superseded
            )
        })
        || !output_root.is_absolute()
        || !matches!(
            output_root.components().next_back(),
            Some(Component::Normal(_))
        )
    {
        return Err(atomic_error(
            "requires a fresh complete graph of 2-16 decisions and an absolute new output root",
        ));
    }
    let parent = output_root
        .parent()
        .ok_or_else(|| atomic_error("missing parent"))?
        .canonicalize()
        .map_err(atomic_error)?;
    let final_root = parent.join(
        output_root
            .file_name()
            .ok_or_else(|| atomic_error("missing output name"))?,
    );
    if fs::symlink_metadata(&final_root).is_ok() {
        return Err(atomic_error("output already exists"));
    }
    let mut remapped = manifest.clone();
    let mut components = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    // Only output roots are redirected. Trusted source and oracle paths remain unchanged.
    for rule in &remapped.rules {
        let id = rule
            .selector
            .decision_id
            .as_ref()
            .ok_or_else(|| atomic_error("exact decision binding required"))?;
        if rule.selector.specificity() != 1 || !ids.insert(id.clone()) {
            return Err(atomic_error("duplicate or broad decision binding"));
        }
        let (target, output): (&Path, &Path) = match &rule.binding {
            DecisionBinding::RecoverUpstreamRust {
                target_root,
                output_root,
                strict_closure: true,
                license_reviewed: true,
                reviewed_archive_pins: Some(_),
                ..
            } => (target_root, output_root),
            DecisionBinding::ContractBatchRust {
                target,
                output,
                license_reviewed: true,
                discovery_decision_ids,
                ..
            } if discovery_decision_ids.is_empty() => (target, output),
            DecisionBinding::VerifyPolyglot { options }
                if options.license_reviewed && !options.pipeline_cases.is_empty() =>
            {
                (&options.target_root, &options.output_root)
            }
            _ => {
                return Err(atomic_error(
                    "only strict reviewed Rust upstream, batch and reviewed polyglot pipeline bindings are admitted",
                ));
            }
        };
        let source = target.canonicalize().map_err(atomic_error)?;
        if !source.is_dir() || final_root.starts_with(&source) || source.starts_with(&final_root) {
            return Err(atomic_error("target overlaps publication root"));
        }
        let name = output
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| atomic_error("invalid component name"))?;
        // Prefix excludes Windows reserved device names.
        if output != output_root.join(name)
            || !name.starts_with("component-")
            || name.len() > 80
            || name.len() == 10
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || !names.insert(name.to_owned())
        {
            return Err(atomic_error(
                "each component output must be a unique component-* direct child of output root",
            ));
        }
        components.insert(id.clone(), name.to_owned());
    }
    if plan.decisions.iter().any(|d| !ids.contains(&d.id)) {
        return Err(atomic_error("unbound decision"));
    }
    if let Some(contract) = application {
        let ordered: BTreeSet<_> = contract.group_decision_ids.iter().cloned().collect();
        let total: usize = manifest
            .rules
            .iter()
            .map(|r| match &r.binding {
                DecisionBinding::VerifyPolyglot { options } => options.components.len(),
                _ => 0,
            })
            .sum();
        if ordered != ids
            || ordered.len() != contract.group_decision_ids.len()
            || !(2..=4).contains(&ordered.len())
            || !(4..=8).contains(&total)
            || !(1..=8).contains(&contract.cases.len())
            || manifest
                .rules
                .iter()
                .any(|r| !matches!(r.binding, DecisionBinding::VerifyPolyglot { .. }))
        {
            return Err(atomic_error(
                "application contract must cover every group exactly once; only 2-4 polyglot groups and 4-8 components are supported",
            ));
        }
        let group_sizes = contract
            .group_decision_ids
            .iter()
            .map(|id| {
                let rule = manifest
                    .rules
                    .iter()
                    .find(|r| r.selector.decision_id.as_ref() == Some(id))
                    .expect("validated group");
                match &rule.binding {
                    DecisionBinding::VerifyPolyglot { options } => options.components.len(),
                    _ => unreachable!(),
                }
            })
            .collect::<Vec<_>>();
        composer_integration::validate_application_state_traces(
            &group_sizes,
            &contract.state_traces,
        )
        .map_err(atomic_error)?;
        let mut seen = BTreeSet::new();
        for id in &contract.group_decision_ids {
            let decision = plan
                .decisions
                .iter()
                .find(|d| &d.id == id)
                .expect("validated decision");
            if decision.dependencies.iter().any(|d| !seen.contains(d)) {
                return Err(atomic_error(
                    "application pipeline order violates architecture dependencies",
                ));
            }
            seen.insert(id.clone());
        }
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(atomic_error)?
        .as_nanos();
    let scratch = parent.join(format!(".composer-atomic-{}-{nonce}", std::process::id()));
    fs::create_dir(&scratch).map_err(atomic_error)?;
    let attempt = (|| {
        for rule in &mut remapped.rules {
            let id = rule
                .selector
                .decision_id
                .as_ref()
                .expect("validated exact rule");
            let staged = scratch.join(&components[id]);
            match &mut rule.binding {
                DecisionBinding::RecoverUpstreamRust { output_root, .. } => *output_root = staged,
                DecisionBinding::ContractBatchRust { output, .. } => *output = staged,
                DecisionBinding::VerifyPolyglot { options } => options.output_root = staged,
                _ => unreachable!("validated binding"),
            }
        }
        // Run the same scheduler, not a separate execution engine.
        let mut budget = options.clone();
        budget.auto_repair = false;
        let execution = execute_architecture(plan, &remapped, &budget)?;
        if execution.summary.budget_exhausted {
            return Err(OrchestrationError::ExecutionLimitExceeded);
        }
        let mut result = AtomicArchitectureResult {
            published: false,
            output_root: final_root.clone(),
            components,
            execution,
            application_verification: None,
            application_failure: None,
        };
        if !result.execution.summary.verification_complete {
            return Ok(result);
        }
        // Preserve actual cross-language pipeline evidence, not mere graph readiness.
        let mut pipeline_cases = BTreeMap::new();
        for rule in &remapped.rules {
            if let DecisionBinding::VerifyPolyglot { options } = &rule.binding {
                let id = rule.selector.decision_id.as_ref().expect("exact binding");
                let record = result
                    .execution
                    .records
                    .iter()
                    .find(|r| &r.decision_id == id)
                    .ok_or_else(|| atomic_error("missing pipeline decision"))?;
                let proof = result
                    .execution
                    .evidence
                    .iter()
                    .find(|e| {
                        record.evidence_sha256.as_ref() == Some(&e.payload_sha256)
                            && e.engine == crate::EngineKind::VerifyPolyglot
                            && e.assurance == EvidenceAssurance::IndependentVerification
                    })
                    .ok_or_else(|| atomic_error("missing independent pipeline evidence"))?;
                let passed = proof.payload["pipeline_cases_passed"]
                    .as_u64()
                    .ok_or_else(|| atomic_error("missing pipeline count"))?;
                if passed != options.pipeline_cases.len() as u64 {
                    return Err(atomic_error(
                        "not all cross-language pipeline contracts passed",
                    ));
                }
                pipeline_cases.insert(id.clone(), passed);
            }
        }
        // Reject unexpected entries and links, including Windows reparse points.
        let mut count = 0usize;
        let mut stack = vec![scratch.clone()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).map_err(atomic_error)? {
                let entry = entry.map_err(atomic_error)?;
                count += 1;
                if count > 100_000 {
                    return Err(atomic_error("publication entry budget exceeded"));
                }
                let meta = fs::symlink_metadata(entry.path()).map_err(atomic_error)?;
                #[cfg(windows)]
                let reparse = {
                    use std::os::windows::fs::MetadataExt;
                    meta.file_attributes() & 0x400 != 0
                };
                #[cfg(not(windows))]
                let reparse = false;
                if reparse || meta.file_type().is_symlink() || (!meta.is_dir() && !meta.is_file()) {
                    return Err(atomic_error("non-regular output or reparse point"));
                }
                if dir == scratch
                    && (!meta.is_dir()
                        || !names.contains(&entry.file_name().to_string_lossy().into_owned()))
                {
                    return Err(atomic_error("unexpected staged output"));
                }
                if meta.is_dir() {
                    stack.push(entry.path());
                }
            }
        }
        for name in &names {
            if !scratch.join(name).is_dir() {
                return Err(atomic_error("missing verified component output"));
            }
        }
        if let Some(contract) = application {
            let groups = contract
                .group_decision_ids
                .iter()
                .map(|id| {
                    let rule = remapped
                        .rules
                        .iter()
                        .find(|r| r.selector.decision_id.as_ref() == Some(id))
                        .expect("validated exact rule");
                    let DecisionBinding::VerifyPolyglot { options } = &rule.binding else {
                        unreachable!("validated polyglot group")
                    };
                    (options.output_root.clone(), options.components.clone())
                })
                .collect::<Vec<_>>();
            match composer_integration::verify_staged_application_workflows(
                &groups,
                &contract.cases,
                &contract.state_traces,
                &scratch,
            ) {
                Ok(proof) => result.application_verification = Some(proof),
                Err(error) => {
                    result.application_failure = Some(error.to_string());
                    return Ok(result);
                }
            }
        }
        if let Some(schema) = application.and_then(|c| c.postgres_schema.as_ref()) {
            let proof = match composer_integration::verify_postgres_schema(schema) {
                Ok(proof) => proof,
                Err(error) => {
                    result.application_failure = Some(error.to_string());
                    return Ok(result);
                }
            };
            // The gate runs after component verification but before publication.
            // Files are created by the verifier, never by generated applications.
            fs::write(
                scratch.join("composer-schema-evidence.json"),
                serde_json::to_vec_pretty(&proof)?,
            )
            .map_err(atomic_error)?;
            let migration = proof["migration_sql"]
                .as_str()
                .ok_or_else(|| atomic_error("missing migration SQL"))?;
            let initial = proof["initial_sql"]
                .as_str()
                .ok_or_else(|| atomic_error("missing initial SQL"))?;
            fs::write(scratch.join("composer-schema-initial.sql"), initial)
                .map_err(atomic_error)?;
            fs::write(scratch.join("composer-schema-migration.sql"), migration)
                .map_err(atomic_error)?;
            let application_proof = result
                .application_verification
                .as_mut()
                .and_then(serde_json::Value::as_object_mut)
                .ok_or_else(|| atomic_error("missing application workflow evidence"))?;
            application_proof.insert("postgres_schema".into(), proof);
        }
        if let Some(contract) = application.and_then(|c| c.relational_build.as_ref()) {
            match crate::relational_publication::stage_verified_relational(&scratch, contract) {
                Ok(proof) => {
                    let object = result
                        .application_verification
                        .as_mut()
                        .and_then(serde_json::Value::as_object_mut)
                        .ok_or_else(|| atomic_error("missing application workflow evidence"))?;
                    object.insert("relational_build".into(), proof);
                }
                Err(error) => {
                    result.application_failure = Some(error);
                    return Ok(result);
                }
            }
        }
        if let Some(contract) = application.and_then(|c| c.distributed_relational.as_ref()) {
            match crate::distributed_relational_publication::stage_distributed_relational(
                &scratch, contract,
            ) {
                Ok(proof) => {
                    result
                        .application_verification
                        .as_mut()
                        .and_then(serde_json::Value::as_object_mut)
                        .ok_or_else(|| atomic_error("missing application workflow evidence"))?
                        .insert("distributed_relational".into(), proof);
                }
                Err(error) => {
                    result.application_failure = Some(error);
                    return Ok(result);
                }
            }
        }
        let ledger = serde_json::json!({"schema_version":1,"application_verification":result.application_verification,"scope":"verified component bundle; cross-group interactions are verified only when explicit application contracts are supplied", "polyglot_pipeline_cases_passed":pipeline_cases,
            "publication":"single directory rename","components":result.components,"execution":result.execution});
        let bytes = serde_json::to_vec_pretty(&ledger)?;
        if bytes.len() > 32 * 1024 * 1024 {
            return Err(atomic_error("evidence exceeds 32 MiB"));
        }
        fs::write(scratch.join("composer-architecture-evidence.json"), bytes)
            .map_err(atomic_error)?;
        if fs::symlink_metadata(&final_root).is_ok() {
            return Err(atomic_error("output appeared during staging"));
        }
        // Same parent/volume. On Windows an existing directory cannot be
        // replaced by this rename. Parent must be controlled by the caller.
        fs::rename(&scratch, &final_root).map_err(atomic_error)?;
        result.published = true;
        Ok(result)
    })();
    if scratch.exists() {
        fs::remove_dir_all(&scratch).map_err(atomic_error)?;
    }
    attempt
}

fn retryable_repair_failure(binding: &DecisionBinding, failure: &EngineFailure) -> bool {
    // Infrastructure, policy and provenance failures must not become repairs.
    (matches!(binding, DecisionBinding::ComposeGlueSearch { .. })
        && failure.message.starts_with("no verified glue within "))
        || (matches!(binding, DecisionBinding::DiscoverPublicGit { .. })
            && failure.class == composer_core::FailureClass::Dependency
            && failure.message == "public Git discovery returned zero candidates")
        || (matches!(binding, DecisionBinding::VerifyPolyglot { .. })
            && failure.class == composer_core::FailureClass::Contract
            && failure
                .message
                .starts_with("polyglot behavioral mismatch: "))
        || (matches!(binding, DecisionBinding::RecoverUpstreamRust { .. })
            && failure.class == composer_core::FailureClass::Contract
            && failure.message == "reviewed upstream behavioral pool exhausted")
        || (matches!(binding, DecisionBinding::ContractBatchRust { .. })
            && failure.class == composer_core::FailureClass::Contract
            && failure
                .message
                .starts_with("reviewed batch pool exhausted: "))
}

/// Only reviewed implementation capsules may change. Keep every independent
/// contract, runtime image, language, entrypoint, target and output identical.
pub(crate) fn polyglot_repair_compatible(
    primary: &DecisionBinding,
    replacement: &DecisionBinding,
) -> Result<bool, serde_json::Error> {
    let (
        DecisionBinding::VerifyPolyglot { options: a },
        DecisionBinding::VerifyPolyglot { options: b },
    ) = (primary, replacement)
    else {
        return Ok(false);
    };
    if !a.license_reviewed || !b.license_reviewed || a.components.len() != b.components.len() {
        return Ok(false);
    }
    let mut normalized = b.clone();
    let mut changed = false;
    for (old, new) in a.components.iter().zip(&mut normalized.components) {
        changed |= old.capsule_root != new.capsule_root;
        new.capsule_root = old.capsule_root.clone();
    }
    Ok(changed && serde_json::to_value(a)? == serde_json::to_value(normalized)?)
}

/// Upstream retry may change only the exact reviewed candidate pool; batch
/// retry may change only selection strategy, never the plan or inventory.
pub(crate) fn rust_repair_compatible(
    primary: &DecisionBinding,
    replacement: &DecisionBinding,
) -> Result<bool, serde_json::Error> {
    let mut a = serde_json::to_value(primary)?;
    let mut b = serde_json::to_value(replacement)?;
    match (primary, replacement) {
        (
            DecisionBinding::RecoverUpstreamRust {
                candidates: old,
                reviewed_archive_pins: Some(pins),
                strict_closure: true,
                license_reviewed: true,
                ..
            },
            DecisionBinding::RecoverUpstreamRust {
                candidates: new,
                strict_closure: true,
                license_reviewed: true,
                ..
            },
        ) => {
            if !(1..=5).contains(&old.len()) || !(1..=5).contains(&new.len()) {
                return Ok(false);
            }
            let mut seen = std::collections::BTreeSet::new();
            for candidate in old.iter().chain(new) {
                let version = &candidate.version_requirement;
                // Exact numeric stable releases only; no floating/range selectors.
                let parts: Vec<_> = version.split('.').collect();
                if parts.len() != 3
                    || parts
                        .iter()
                        .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
                    || !pins
                        .get(&format!("{}@{}", candidate.package, version))
                        .is_some_and(|p| {
                            p.len() == 64
                                && p.bytes()
                                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                        })
                    || !seen.insert((&candidate.package, version, &candidate.public_symbol))
                {
                    return Ok(false);
                }
            }
            a.as_object_mut()
                .expect("binding object")
                .remove("candidates");
            b.as_object_mut()
                .expect("binding object")
                .remove("candidates");
            Ok(a == b)
        }
        (
            DecisionBinding::ContractBatchRust {
                discovery_decision_ids: old,
                license_reviewed: true,
                ..
            },
            DecisionBinding::ContractBatchRust {
                discovery_decision_ids: new,
                license_reviewed: true,
                semantic_model: model,
                semantic_reranker: reranker,
                semantic_source_context: context,
                reviewed_stage_candidates: pools,
                ..
            },
        ) => {
            if !old.is_empty()
                || !new.is_empty()
                || (model.is_none() && (reranker.is_some() || *context))
                || pools.len() > 5
                || pools.iter().any(|(i, pool)| {
                    !matches!(i.as_str(), "1" | "2" | "3" | "4" | "5")
                        || !(1..=5).contains(&pool.len())
                })
                || a == b
            {
                return Ok(false);
            }
            for k in [
                "semantic_model",
                "semantic_reranker",
                "semantic_source_context",
                "reviewed_stage_candidates",
            ] {
                a.as_object_mut().expect("binding object").remove(k);
                b.as_object_mut().expect("binding object").remove(k);
            }
            Ok(a == b)
        }
        _ => Ok(false),
    }
}

fn validate_repair_alternatives(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
    alternatives: &BTreeMap<String, Vec<DecisionBinding>>,
) -> Result<(), OrchestrationError> {
    let invalid = |id: &str| OrchestrationError::InvalidRepairAlternatives(id.into());
    if alternatives.values().map(Vec::len).sum::<usize>() > MAX_BINDING_RULES {
        return Err(invalid("too many alternatives"));
    }
    for (id, replacements) in alternatives {
        let decision = plan
            .decisions
            .iter()
            .find(|d| &d.id == id)
            .ok_or_else(|| invalid(id))?;
        let primary = resolve_binding(decision, manifest)?.ok_or_else(|| invalid(id))?;
        if matches!(
            primary,
            DecisionBinding::RecoverUpstreamRust { .. } | DecisionBinding::ContractBatchRust { .. }
        ) {
            // One fresh full-pool replay; bound the multiplied inner work.
            if replacements.len() != 1 || !rust_repair_compatible(primary, &replacements[0])? {
                return Err(invalid(id));
            }
            continue;
        }
        if matches!(primary, DecisionBinding::VerifyPolyglot { .. }) {
            if replacements.is_empty() || replacements.len() > 3 {
                return Err(invalid(id));
            }
            let mut seen = std::collections::BTreeSet::new();
            for replacement in replacements {
                if !polyglot_repair_compatible(primary, replacement)?
                    || !seen.insert(digest_json(replacement)?)
                {
                    return Err(invalid(id));
                }
            }
            continue;
        }
        if let DecisionBinding::DiscoverPublicGit {
            query,
            limit,
            exclude_owners,
            registry_absent_only,
        } = primary
        {
            if replacements.is_empty() || replacements.len() > 3 || !(1..=5).contains(limit) {
                return Err(invalid(id));
            }
            let mut seen = std::collections::BTreeSet::from([query.trim().to_ascii_lowercase()]);
            for replacement in replacements {
                let DecisionBinding::DiscoverPublicGit {
                    query: q,
                    limit: l,
                    exclude_owners: owners,
                    registry_absent_only: absent,
                } = replacement
                else {
                    return Err(invalid(id));
                };
                if q.trim().len() < 2
                    || q.len() > 64
                    || !q
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_'))
                    || q.trim_start().starts_with('-')
                    || l != limit
                    || owners != exclude_owners
                    || absent != registry_absent_only
                    || !seen.insert(q.trim().to_ascii_lowercase())
                {
                    return Err(invalid(id));
                }
            }
            continue;
        }
        let DecisionBinding::ComposeGlueSearch {
            options,
            max_attempts,
        } = primary
        else {
            return Err(invalid(id));
        };
        if replacements.is_empty()
            || replacements.len() > 3
            || !options.license_reviewed
            || !(1..=crate::glue_search::MAX_GLUE_ATTEMPTS).contains(max_attempts)
        {
            return Err(invalid(id));
        }
        let mut budget = *max_attempts;
        let original = digest_json(options)?;
        for replacement in replacements {
            let DecisionBinding::ComposeGlueSearch {
                options,
                max_attempts,
            } = replacement
            else {
                return Err(invalid(id));
            };
            if digest_json(options)? != original
                || *max_attempts <= budget
                || *max_attempts > crate::glue_search::MAX_GLUE_ATTEMPTS
            {
                return Err(invalid(id));
            }
            budget = *max_attempts;
        }
    }
    Ok(())
}

#[cfg(test)]
mod rust_repair_tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn upstream(root: &Path, symbol: &str) -> DecisionBinding {
        serde_json::from_value(json!({
            "engine": "recover_upstream_rust",
            "target_root": root.join("target"),
            "output_root": root.join("output"),
            "target_alias": "ported_similarity",
            "target_signature": "ported_similarity(&str,&str)->f64",
            "contract_test": "tests/contract.rs",
            "registry_cache": std::path::PathBuf::from(std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap()).join(".cargo/registry"),
            "candidates": [{
                "package": "strsim", "version_requirement":"0.11.1", "public_symbol":symbol,
                "upstream_repository":"https://github.com/rapidfuzz/strsim-rs",
                "upstream_commit":"76c5a900e6e12cfc605eee5ab6e36300384c8682"
            }],
            "reviewed_archive_pins": {"strsim@0.11.1":"7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f"},
            "strict_closure":true,
            "license_reviewed":true
        })).unwrap()
    }
    fn batch() -> DecisionBinding {
        serde_json::from_value(json!({
            "engine":"contract_batch_rust", "target":"target","output":"output","plan":"plan.json",
            "inventory":"inventory.json","registry_cache":"registry","license_reviewed":true
        }))
        .unwrap()
    }
    #[test]
    fn rust_repairs_preserve_contracts_pins_and_linked_evidence() {
        let a = upstream(Path::new("fixture"), "jaro");
        let b = upstream(Path::new("fixture"), "jaro_winkler");
        assert!(rust_repair_compatible(&a, &b).unwrap());
        assert!(!rust_repair_compatible(&a, &a).unwrap());
        for (key, value) in [
            ("contract_test", json!("tests/changed.rs")),
            ("strict_closure", json!(false)),
            (
                "reviewed_archive_pins",
                json!({"strsim@0.11.1":"a".repeat(64)}),
            ),
            ("output_root", json!("another-output")),
            ("license_reviewed", json!(false)),
        ] {
            let mut changed = serde_json::to_value(&b).unwrap();
            changed[key] = value;
            let replacement = serde_json::from_value(changed).unwrap();
            assert!(!rust_repair_compatible(&a, &replacement).unwrap(), "{key}");
        }
        let a = batch();
        let mut b = serde_json::to_value(&a).unwrap();
        b["semantic_model"] = json!("reviewed.onnx");
        assert!(rust_repair_compatible(&a, &serde_json::from_value(b.clone()).unwrap()).unwrap());
        for key in ["plan", "inventory", "output", "target"] {
            let mut altered = b.clone();
            altered[key] = json!("different");
            assert!(
                !rust_repair_compatible(&a, &serde_json::from_value(altered).unwrap()).unwrap()
            );
        }
        b["discovery_decision_ids"] = json!(["linked"]);
        assert!(!rust_repair_compatible(&a, &serde_json::from_value(b).unwrap()).unwrap());
        assert!(!retryable_repair_failure(
            &a,
            &EngineFailure {
                class: composer_core::FailureClass::Contract,
                message: "missing strict closure proof".into()
            }
        ));
    }
    #[test]
    #[ignore = "requires Docker and pinned strsim archive/source cache"]
    fn live_reviewed_batch_repair_replays_all_contracts() {
        use std::fs;
        let root =
            std::env::temp_dir().join(format!("composer-batch-repair-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let target = root.join("target");
        fs::create_dir_all(target.join("src")).unwrap();
        fs::create_dir_all(target.join("tests")).unwrap();
        let cargo = b"[package]\nname='batch_fixture'\nversion='0.1.0'\nedition='2024'\n";
        let first = b"use batch_fixture::ported_similarity;\n#[test] fn first_oracle(){assert_eq!(ported_similarity(\"abc\",\"abc\"),1.0); assert!((ported_similarity(\"MARTHA\",\"MARHTA\")-17.0/18.0).abs()<1e-12);}\n";
        let second = b"use batch_fixture::{ported_pairs,ported_similarity};\n#[test] fn second_oracle(){assert_eq!(ported_pairs(\"abc\",\"abx\"),0.5); assert!((ported_similarity(\"MARTHA\",\"MARHTA\")-17.0/18.0).abs()<1e-12);}\n";
        fs::write(target.join("Cargo.toml"), cargo).unwrap();
        fs::write(target.join("src/lib.rs"), "").unwrap();
        fs::write(target.join("tests/first.rs"), first).unwrap();
        fs::write(target.join("tests/second.rs"), second).unwrap();
        let candidate = |symbol: &str| {
            serde_json::to_value(upstream(&root, symbol)).unwrap()["candidates"][0].clone()
        };
        let jaro = candidate("jaro");
        let dice = candidate("sorensen_dice");
        let upstream_value = serde_json::to_value(upstream(&root, "jaro")).unwrap();
        let inventory = json!({"schema_version":2,"approved_sources":[jaro.clone(),dice.clone()],"archive_sha256":upstream_value["reviewed_archive_pins"].clone()});
        let plan_bytes = serde_json::to_vec(&json!([
            {"query":"Jaro similarity","target_alias":"ported_similarity","target_signature":"ported_similarity(&str,&str)->f64","contract_test":"tests/first.rs","api_kind":"scalar"},
            {"query":"Sorensen Dice pairs","target_alias":"ported_pairs","target_signature":"ported_pairs(&str,&str)->f64","contract_test":"tests/second.rs","api_kind":"scalar"}
        ])).unwrap();
        fs::write(root.join("plan.json"), &plan_bytes).unwrap();
        let inventory_bytes = serde_json::to_vec(&inventory).unwrap();
        fs::write(root.join("inventory.json"), &inventory_bytes).unwrap();
        let initial = json!({"engine":"contract_batch_rust","target":target,"output":root.join("output"),"plan":root.join("plan.json"),"inventory":root.join("inventory.json"),"registry_cache":upstream_value["registry_cache"],"license_reviewed":true,"reviewed_stage_candidates":{"1":[jaro.clone()],"2":[jaro]}});
        let mut repaired = initial.clone();
        repaired["reviewed_stage_candidates"]["2"] = json!([dice]);
        let primary: DecisionBinding = serde_json::from_value(initial).unwrap();
        let alternate: DecisionBinding = serde_json::from_value(repaired).unwrap();
        assert!(rust_repair_compatible(&primary, &alternate).unwrap());
        let mut architecture =
            composer_core::compile_architecture("build a local task app").unwrap();
        let id = "product-contract-boundary".to_owned();
        architecture
            .decisions
            .iter_mut()
            .find(|d| d.id == id)
            .unwrap()
            .category = DecisionCategory::Verification;
        let downstream = architecture
            .decisions
            .iter()
            .find(|d| {
                d.dependencies == vec![id.clone()]
                    && crate::EngineKind::AnalyzeRepository.supports_category(d.category)
            })
            .unwrap()
            .id
            .clone();
        let rule = |id: String, binding| BindingRule {
            selector: crate::BindingSelector {
                decision_id: Some(id),
                subsystem: None,
                category: None,
            },
            binding,
        };
        let manifest = BindingManifest {
            schema_version: 1,
            rules: vec![
                rule(id.clone(), primary),
                rule(
                    downstream.clone(),
                    DecisionBinding::AnalyzeRepository {
                        repository: root.join("output"),
                    },
                ),
            ],
        };
        let alternatives = BTreeMap::from([(id.clone(), vec![alternate])]);
        let result = execute_architecture_with_repair(
            &architecture,
            &manifest,
            &alternatives,
            &SchedulerOptions::default(),
        )
        .unwrap();
        assert_eq!(
            result.repair_attempts.len(),
            1,
            "{:?}",
            result.records.iter().find(|r| r.decision_id == id)
        );
        assert!(
            result.repair_attempts[0]
                .failure
                .contains("batch step 2 failed")
        );
        assert_eq!(result.summary.engine_executions, 3);
        assert_eq!(
            result
                .records
                .iter()
                .find(|r| r.decision_id == id)
                .unwrap()
                .status,
            DecisionExecutionStatus::Verified
        );
        assert_eq!(
            result
                .records
                .iter()
                .find(|r| r.decision_id == downstream)
                .unwrap()
                .status,
            DecisionExecutionStatus::Executed
        );
        let out = root.join("output");
        let proof: serde_json::Value = serde_json::from_slice(
            &fs::read(out.join("composer-contract-batch-evidence.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(proof["integrations_verified"], 2);
        assert_eq!(
            proof["steps"][1]["report"]["integration"]["selected_symbol"],
            "sorensen_dice"
        );
        assert_eq!(proof["strict_registry_closure"], true);
        for path in [
            "Cargo.toml",
            "src/lib.rs",
            "tests/first.rs",
            "tests/second.rs",
        ] {
            if path.starts_with("tests/") {
                assert_eq!(
                    fs::read(target.join(path)).unwrap(),
                    fs::read(out.join(path)).unwrap()
                );
            }
        }
        assert_eq!(fs::read(target.join("Cargo.toml")).unwrap(), cargo);
        assert_eq!(fs::read(target.join("src/lib.rs")).unwrap(), b"");
        assert_eq!(fs::read(target.join("tests/first.rs")).unwrap(), first);
        assert_eq!(fs::read(target.join("tests/second.rs")).unwrap(), second);
        assert_eq!(fs::read(root.join("plan.json")).unwrap(), plan_bytes);
        assert_eq!(
            fs::read(root.join("inventory.json")).unwrap(),
            inventory_bytes
        );
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-contract-batch-")
        }));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Docker and pinned strsim archive/source cache"]
    fn live_reviewed_upstream_repair_replays_dependent_decision() {
        use std::fs;
        let root = std::env::temp_dir().join(format!(
            "composer-upstream-scheduler-repair-{}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let target = root.join("target");
        fs::create_dir_all(target.join("src")).unwrap();
        fs::create_dir_all(target.join("tests")).unwrap();
        let manifest_bytes = b"[package]\nname='repair_fixture'\nversion='0.1.0'\nedition='2024'\n";
        let contract=b"use repair_fixture::ported_similarity;\n#[test] fn oracle() { assert_eq!(ported_similarity(\"abc\",\"xyz\"),0.0); assert_eq!(ported_similarity(\"abc\",\"abc\"),1.0); assert!(ported_similarity(\"MARTHA\",\"MARHTA\") > 0.96); assert!(ported_similarity(\"MARTHA\",\"MARHTA\") < 0.962); }\n";
        fs::write(target.join("Cargo.toml"), manifest_bytes).unwrap();
        fs::write(target.join("src/lib.rs"), "").unwrap();
        fs::write(target.join("tests/contract.rs"), contract).unwrap();
        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let id = "product-contract-boundary".to_owned();
        plan.decisions
            .iter_mut()
            .find(|d| d.id == id)
            .unwrap()
            .category = DecisionCategory::Verification;
        let downstream = plan
            .decisions
            .iter()
            .find(|d| {
                d.dependencies == vec![id.clone()]
                    && crate::EngineKind::AnalyzeRepository.supports_category(d.category)
            })
            .unwrap()
            .id
            .clone();
        let rule = |id: String, binding| BindingRule {
            selector: crate::BindingSelector {
                decision_id: Some(id),
                subsystem: None,
                category: None,
            },
            binding,
        };
        let manifest = BindingManifest {
            schema_version: 1,
            rules: vec![
                rule(id.clone(), upstream(&root, "jaro")),
                rule(
                    downstream.clone(),
                    DecisionBinding::AnalyzeRepository {
                        repository: root.join("output"),
                    },
                ),
            ],
        };
        let alternatives = BTreeMap::from([(id.clone(), vec![upstream(&root, "jaro_winkler")])]);
        let result = execute_architecture_with_repair(
            &plan,
            &manifest,
            &alternatives,
            &SchedulerOptions::default(),
        )
        .unwrap();
        assert_eq!(
            result.repair_attempts.len(),
            1,
            "{:?}",
            result.records.iter().find(|r| r.decision_id == id)
        );
        assert_eq!(result.summary.engine_executions, 3);
        assert_eq!(
            result
                .records
                .iter()
                .find(|r| r.decision_id == id)
                .unwrap()
                .status,
            DecisionExecutionStatus::Verified
        );
        assert_eq!(
            result
                .records
                .iter()
                .find(|r| r.decision_id == downstream)
                .unwrap()
                .status,
            DecisionExecutionStatus::Executed
        );
        assert_eq!(fs::read(target.join("Cargo.toml")).unwrap(), manifest_bytes);
        assert_eq!(
            fs::read(target.join("tests/contract.rs")).unwrap(),
            contract
        );
        let proof: serde_json::Value = serde_json::from_slice(
            &fs::read(root.join("output/composer-upstream-crate-evidence.json")).unwrap(),
        )
        .unwrap();
        assert!(!proof["strict_registry_closure"].is_null());
        assert_eq!(proof["reviewed_archive_verified"], true);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Windows Docker and immutable Python/Node images"]
    fn live_application_state_trace_rejects_late_state_corruption() {
        use composer_core::{DecisionRisk, ExecutionWave};
        use composer_integration::{
            ApplicationStateTrace, ApplicationStateTransition, PolyglotComponent,
            PolyglotContractCase, PolyglotOptions, PolyglotPipelineCase,
        };
        use composer_intelligence::{
            CapsuleOptions, SourceLanguage, analyze_repository, create_feature_capsule,
        };
        use std::{fs, path::PathBuf};
        let root =
            std::env::temp_dir().join(format!("composer-state-trace-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let final_root = root.join("application");
        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let ids: Vec<_> = plan
            .decisions
            .iter()
            .take(2)
            .map(|d| d.id.clone())
            .collect();
        plan.decisions.truncate(2);
        plan.risk_register.clear();
        for (i, d) in plan.decisions.iter_mut().enumerate() {
            d.category = DecisionCategory::Verification;
            d.dependencies = if i == 0 { vec![] } else { vec![ids[0].clone()] };
            d.acceptance_criteria = vec!["Reviewed state transition contracts pass.".into()];
        }
        plan.execution_waves = ids
            .iter()
            .enumerate()
            .map(|(i, id)| ExecutionWave {
                index: i,
                decision_ids: vec![id.clone()],
            })
            .collect();
        plan.summary.decision_count = 2;
        plan.summary.execution_wave_count = 2;
        plan.summary.high_or_critical_risk_decisions = plan
            .decisions
            .iter()
            .filter(|d| matches!(d.risk, DecisionRisk::High | DecisionRisk::Critical))
            .count();
        plan.validate().unwrap();
        let capsule = |name: &str, file: &str, source: &str| {
            let src = root.join(format!("{name}-source"));
            fs::create_dir(&src).unwrap();
            fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
            fs::write(src.join(file), source).unwrap();
            let graph = analyze_repository(&src).unwrap();
            let seed = graph
                .symbols
                .iter()
                .find(|s| s.name == "transform")
                .unwrap();
            let out = root.join(name);
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: name.into(),
                    description: "Reviewed state transition fixture".into(),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: out.clone(),
                },
            )
            .unwrap();
            out
        };
        let py = |fault: bool| {
            format!(
                "import json\nimport sys\ndef transform(request):\n    if 'state' not in request: return request\n    state = request['state']\n    state['value'] += request['operation']['delta']\n    if {} and state['value'] == 9: state['value'] += 1\n    return {{'state':state,'result':state['value']}}\nif __name__ == '__main__':\n    print(json.dumps(transform(json.load(sys.stdin))))\n",
                if fault { "True" } else { "False" }
            )
        };
        let js = "const fs=require('fs');\nfunction transform(request){if(!('state' in request))return request;const state=request.state;state.value+=request.operation.delta;return {state,result:state.value};}\nprocess.stdout.write(JSON.stringify(transform(JSON.parse(fs.readFileSync(0,'utf8')))));\n";
        let pa = capsule("python-a", "main.py", &py(false));
        let na = capsule("node-a", "main.js", js);
        let pb = capsule("python-b", "main.py", &py(true));
        let fixed = capsule("python-b-fixed", "main.py", &py(false));
        let nb = capsule("node-b", "main.js", js);
        let component =
            |capsule_root: PathBuf, language, entrypoint: &str, image: &str| PolyglotComponent {
                capsule_root,
                language,
                entrypoint: PathBuf::from(entrypoint),
                runtime_image_id: std::env::var(image).unwrap(),
                contract_cases: vec![PolyglotContractCase {
                    input: json!({"value":4}),
                    expected_output: json!({"value":4}),
                }],
            };
        let mut manifest = BindingManifest {
            schema_version: 1,
            rules: vec![],
        };
        for (i, (python, node)) in [(pa, na), (pb, nb)].into_iter().enumerate() {
            let target = root.join(format!("target-{i}"));
            fs::create_dir(&target).unwrap();
            fs::write(target.join("README.md"), "original").unwrap();
            manifest.rules.push(BindingRule {
                selector: crate::BindingSelector {
                    decision_id: Some(ids[i].clone()),
                    subsystem: None,
                    category: None,
                },
                binding: DecisionBinding::VerifyPolyglot {
                    options: PolyglotOptions {
                        components: vec![
                            component(
                                python,
                                SourceLanguage::Python,
                                "main.py",
                                "COMPOSER_PYTHON_IMAGE_ID",
                            ),
                            component(
                                node,
                                SourceLanguage::JavaScript,
                                "main.js",
                                "COMPOSER_NODE_IMAGE_ID",
                            ),
                        ],
                        pipeline_cases: vec![PolyglotPipelineCase {
                            input: json!({"value":4}),
                            expected_output: json!({"value":4}),
                        }],
                        target_root: target,
                        output_root: final_root.join(format!("component-{i}")),
                        license_reviewed: true,
                    },
                },
            });
        }
        let step = |group_index, component_index, delta, expected| ApplicationStateTransition {
            group_index,
            component_index,
            operation: json!({"delta":delta}),
            expected_state: json!({"value":expected}),
            expected_result: json!(expected),
        };
        let application = ApplicationPipelineContract {
            distributed_relational: None,
            relational_build: None,
            postgres_schema: None,
            group_decision_ids: ids,
            cases: vec![PolyglotPipelineCase {
                input: json!({"value":4}),
                expected_output: json!({"value":4}),
            }],
            state_traces: vec![ApplicationStateTrace {
                database: None,
                initial_state: json!({"value":0}),
                transitions: vec![
                    step(0, 0, 2, 2),
                    step(1, 1, 3, 5),
                    step(0, 1, 1, 6),
                    step(1, 0, 3, 9),
                    step(0, 0, -2, 7),
                ],
            }],
        };
        let budget = SchedulerOptions::default();
        let mut invalid = application.clone();
        invalid.state_traces[0].transitions[0].component_index = 99;
        assert!(
            execute_atomic_architecture_with_pipeline(
                &plan,
                &manifest,
                &final_root,
                &budget,
                Some(&invalid)
            )
            .is_err()
        );
        let rejected = execute_atomic_architecture_with_pipeline(
            &plan,
            &manifest,
            &final_root,
            &budget,
            Some(&application),
        )
        .unwrap();
        assert!(
            rejected.execution.summary.verification_complete,
            "{:?}",
            rejected.execution.records
        );
        assert!(!rejected.published);
        assert!(
            rejected
                .application_failure
                .as_deref()
                .unwrap()
                .contains("state or result mismatch"),
            "{:?}",
            rejected.application_failure
        );
        assert!(!final_root.exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        if let DecisionBinding::VerifyPolyglot { options } = &mut manifest.rules[1].binding {
            options.components[0].capsule_root = fixed;
        }
        let passed = execute_atomic_architecture_with_pipeline(
            &plan,
            &manifest,
            &final_root,
            &budget,
            Some(&application),
        )
        .unwrap();
        assert!(passed.published, "{:?}", passed.application_failure);
        let proof = passed.application_verification.unwrap();
        assert_eq!(proof["state_traces_passed"], 1);
        assert_eq!(proof["state_transitions_passed"], 5);
        assert_eq!(proof["cases_passed"], 1);
        let ledger: serde_json::Value = serde_json::from_slice(
            &fs::read(final_root.join("composer-architecture-evidence.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(ledger["application_verification"], proof);
        for i in 0..2 {
            assert_eq!(
                fs::read_to_string(root.join(format!("target-{i}/README.md"))).unwrap(),
                "original"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Windows Docker and immutable Python/Node images"]
    fn live_application_sqlite_rejects_hidden_persistent_corruption() {
        use composer_core::{DecisionRisk, ExecutionWave};
        use composer_integration::{
            ApplicationStateTrace, ApplicationStateTransition, PolyglotComponent,
            PolyglotContractCase, PolyglotOptions, PolyglotPipelineCase,
        };
        use composer_intelligence::{
            CapsuleOptions, SourceLanguage, analyze_repository, create_feature_capsule,
        };
        use std::{fs, path::PathBuf};
        let root =
            std::env::temp_dir().join(format!("composer-sqlite-trace-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let final_root = root.join("application");
        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let ids: Vec<_> = plan
            .decisions
            .iter()
            .take(2)
            .map(|d| d.id.clone())
            .collect();
        plan.decisions.truncate(2);
        plan.risk_register.clear();
        for (i, d) in plan.decisions.iter_mut().enumerate() {
            d.category = DecisionCategory::Verification;
            d.dependencies = if i == 0 { vec![] } else { vec![ids[0].clone()] };
            d.acceptance_criteria = vec!["Reviewed state transition contracts pass.".into()];
        }
        plan.execution_waves = ids
            .iter()
            .enumerate()
            .map(|(i, id)| ExecutionWave {
                index: i,
                decision_ids: vec![id.clone()],
            })
            .collect();
        plan.summary.decision_count = 2;
        plan.summary.execution_wave_count = 2;
        plan.summary.high_or_critical_risk_decisions = plan
            .decisions
            .iter()
            .filter(|d| matches!(d.risk, DecisionRisk::High | DecisionRisk::Critical))
            .count();
        plan.validate().unwrap();
        let capsule = |name: &str, file: &str, source: &str| {
            let src = root.join(format!("{name}-source"));
            fs::create_dir(&src).unwrap();
            fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
            fs::write(src.join(file), source).unwrap();
            let graph = analyze_repository(&src).unwrap();
            let seed = graph
                .symbols
                .iter()
                .find(|s| s.name == "transform")
                .unwrap();
            let out = root.join(name);
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: name.into(),
                    description: "Reviewed state transition fixture".into(),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: out.clone(),
                },
            )
            .unwrap();
            out
        };
        let py = |fault: bool| {
            format!(
                r#"import json
import sys
import sqlite3
def transform(request):
    if 'state' not in request: return request
    state = request['state']
    delta = request['operation']['delta']
    state['value'] += delta
    with sqlite3.connect('/state/state.sqlite') as db:
        db.execute('CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY, value INTEGER NOT NULL)')
        stored_delta = delta + (1 if {} and state['value'] == 9 else 0)
        db.execute("INSERT INTO state VALUES ('value',?) ON CONFLICT(key) DO UPDATE SET value=value+excluded.value",(stored_delta,))
    return {{'state':state,'result':state['value']}}
if __name__ == '__main__':
    print(json.dumps(transform(json.load(sys.stdin))))
"#,
                if fault { "True" } else { "False" }
            )
        };
        let js = r#"const fs=require('fs');
const {DatabaseSync}=require('node:sqlite');
function transform(request){
  if(!('state' in request))return request;
  const state=request.state;
  const delta=request.operation.delta;
  state.value+=delta;
  const db=new DatabaseSync('/state/state.sqlite');
  db.exec('CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY, value INTEGER NOT NULL)');
  db.prepare("INSERT INTO state VALUES ('value',?) ON CONFLICT(key) DO UPDATE SET value=value+excluded.value").run(delta);
  db.close();
  return {state,result:state.value};
}
process.stdout.write(JSON.stringify(transform(JSON.parse(fs.readFileSync(0,'utf8')))));
"#;
        let pa = capsule("python-a", "main.py", &py(false));
        let na = capsule("node-a", "main.js", js);
        let pb = capsule("python-b", "main.py", &py(true));
        let fixed = capsule("python-b-fixed", "main.py", &py(false));
        let nb = capsule("node-b", "main.js", js);
        let component =
            |capsule_root: PathBuf, language, entrypoint: &str, image: &str| PolyglotComponent {
                capsule_root,
                language,
                entrypoint: PathBuf::from(entrypoint),
                runtime_image_id: std::env::var(image).unwrap(),
                contract_cases: vec![PolyglotContractCase {
                    input: json!({"value":4}),
                    expected_output: json!({"value":4}),
                }],
            };
        let mut manifest = BindingManifest {
            schema_version: 1,
            rules: vec![],
        };
        for (i, (python, node)) in [(pa, na), (pb, nb)].into_iter().enumerate() {
            let target = root.join(format!("target-{i}"));
            fs::create_dir(&target).unwrap();
            fs::write(target.join("README.md"), "original").unwrap();
            manifest.rules.push(BindingRule {
                selector: crate::BindingSelector {
                    decision_id: Some(ids[i].clone()),
                    subsystem: None,
                    category: None,
                },
                binding: DecisionBinding::VerifyPolyglot {
                    options: PolyglotOptions {
                        components: vec![
                            component(
                                python,
                                SourceLanguage::Python,
                                "main.py",
                                "COMPOSER_PYTHON_IMAGE_ID",
                            ),
                            component(
                                node,
                                SourceLanguage::JavaScript,
                                "main.js",
                                "COMPOSER_NODE_IMAGE_ID",
                            ),
                        ],
                        pipeline_cases: vec![PolyglotPipelineCase {
                            input: json!({"value":4}),
                            expected_output: json!({"value":4}),
                        }],
                        target_root: target,
                        output_root: final_root.join(format!("component-{i}")),
                        license_reviewed: true,
                    },
                },
            });
        }
        let step = |group_index, component_index, delta, expected| ApplicationStateTransition {
            group_index,
            component_index,
            operation: json!({"delta":delta}),
            expected_state: json!({"value":expected}),
            expected_result: json!(expected),
        };
        let application = ApplicationPipelineContract {
            distributed_relational: None,
            relational_build: None,
            postgres_schema: None,
            group_decision_ids: ids,
            cases: vec![PolyglotPipelineCase {
                input: json!({"value":4}),
                expected_output: json!({"value":4}),
            }],
            state_traces: vec![ApplicationStateTrace {
                database: Some(composer_integration::ApplicationSqliteContract {
                    python_image_id: std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap(),
                    expected_rows: std::collections::BTreeMap::from([("value".to_owned(), 7)]),
                    concurrent_calls: vec![],
                    persistent_sessions: vec![],
                    service_request_waves: vec![],
                    private_service_network: false,
                    postgres: None,
                }),
                initial_state: json!({"value":0}),
                transitions: vec![
                    step(0, 0, 2, 2),
                    step(1, 1, 3, 5),
                    step(0, 1, 1, 6),
                    step(1, 0, 3, 9),
                    step(0, 0, -2, 7),
                ],
            }],
        };
        let requirement = "State value as integer.\nComponent python_a in group first.\nAccept delta as integer.\nResult as integer.\nUpdate value to add(value,delta).\nReturn add(value,delta).\nAdd to row value the value delta.\nEnd.\nComponent node_a in group first.\nAccept delta as integer.\nResult as integer.\nUpdate value to add(value,delta).\nReturn add(value,delta).\nAdd to row value the value delta.\nEnd.\nComponent python_b in group second.\nAccept delta as integer.\nResult as integer.\nUpdate value to add(value,delta).\nReturn add(value,delta).\nAdd to row value the value delta.\nEnd.\nComponent node_b in group second.\nAccept delta as integer.\nResult as integer.\nUpdate value to add(value,delta).\nReturn add(value,delta).\nAdd to row value the value delta.\nEnd.";
        let evidence = json!({"traces":[{"initial_state":{"value":0},"transitions":[
            {"component":"python_a","operation":{"delta":2},"expected_state":{"value":2},"expected_result":2},
            {"component":"node_b","operation":{"delta":3},"expected_state":{"value":5},"expected_result":5},
            {"component":"node_a","operation":{"delta":1},"expected_state":{"value":6},"expected_result":6},
            {"component":"python_b","operation":{"delta":3},"expected_state":{"value":9},"expected_result":9},
            {"component":"python_a","operation":{"delta":-2},"expected_state":{"value":7},"expected_result":7}
        ],"database":{"python_image_id":std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap(),"expected_rows":{"value":7}}}]});
        let compiled = crate::compile_application_requirement(
            requirement,
            &serde_json::to_vec(&evidence).unwrap(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&compiled.contract.state_traces).unwrap(),
            serde_json::to_value(&application.state_traces).unwrap()
        );
        assert!(!compiled.execution_authorized && !compiled.independently_verified);
        let budget = SchedulerOptions::default();
        let mut invalid = application.clone();
        invalid.state_traces[0].transitions[0].component_index = 99;
        assert!(
            execute_atomic_architecture_with_pipeline(
                &plan,
                &manifest,
                &final_root,
                &budget,
                Some(&invalid)
            )
            .is_err()
        );
        let rejected = execute_atomic_architecture_with_pipeline(
            &plan,
            &manifest,
            &final_root,
            &budget,
            Some(&application),
        )
        .unwrap();
        assert!(
            rejected.execution.summary.verification_complete,
            "{:?}",
            rejected.execution.records
        );
        assert!(!rejected.published);
        assert!(
            rejected
                .application_failure
                .as_deref()
                .unwrap()
                .contains("persisted database rows differ"),
            "{:?}",
            rejected.application_failure
        );
        assert!(!final_root.exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        if let DecisionBinding::VerifyPolyglot { options } = &mut manifest.rules[1].binding {
            options.components[0].capsule_root = fixed;
        }
        let passed = execute_atomic_architecture_with_pipeline(
            &plan,
            &manifest,
            &final_root,
            &budget,
            Some(&application),
        )
        .unwrap();
        assert!(passed.published, "{:?}", passed.application_failure);
        let proof = passed.application_verification.unwrap();
        assert_eq!(proof["state_traces_passed"], 1);
        assert_eq!(proof["state_transitions_passed"], 5);
        assert_eq!(proof["database_checks_passed"], 1);
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        assert_eq!(proof["cases_passed"], 1);
        let ledger: serde_json::Value = serde_json::from_slice(
            &fs::read(final_root.join("composer-architecture-evidence.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(ledger["application_verification"], proof);
        for i in 0..2 {
            assert_eq!(
                fs::read_to_string(root.join(format!("target-{i}/README.md"))).unwrap(),
                "original"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Windows Docker and immutable Python/Node images"]
    fn live_application_concurrent_sqlite_checks_overlap_and_final_rows() {
        run_concurrent_sqlite_fixture(false, false, false, false, false);
    }

    #[test]
    #[ignore = "requires Windows Docker and immutable Python/Node images"]
    fn live_application_persistent_service_sessions() {
        run_concurrent_sqlite_fixture(true, false, false, false, false);
    }

    #[test]
    #[ignore = "requires Windows Docker and immutable Python/Node images"]
    fn live_application_three_service_dependency_waves() {
        run_concurrent_sqlite_fixture(true, true, false, false, false);
    }

    #[test]
    #[ignore = "requires Windows Docker internal isolated bridge and immutable Python/Node images"]
    fn live_application_private_service_network() {
        run_concurrent_sqlite_fixture(true, true, true, false, false);
    }
    #[test]
    #[ignore = "requires Windows Docker, immutable PostgreSQL and Python psycopg runtime images"]
    fn live_application_postgres_transaction_rollback_and_recovery() {
        run_concurrent_sqlite_fixture(true, true, true, true, false);
    }
    #[test]
    #[ignore = "requires Docker and immutable PostgreSQL/worker runtime images"]
    fn live_application_two_postgres_prepare_failure_and_recovery() {
        run_concurrent_sqlite_fixture(true, true, true, true, true);
    }

    fn run_concurrent_sqlite_fixture(
        persistent: bool,
        waves: bool,
        private_network: bool,
        postgres: bool,
        distributed: bool,
    ) {
        use composer_core::{DecisionRisk, ExecutionWave};
        use composer_integration::{
            ApplicationStateTrace, ApplicationStateTransition, PolyglotComponent,
            PolyglotContractCase, PolyglotOptions, PolyglotPipelineCase,
        };
        use composer_intelligence::{
            CapsuleOptions, SourceLanguage, analyze_repository, create_feature_capsule,
        };
        use std::{fs, path::PathBuf};
        let root = std::env::temp_dir().join(format!(
            "composer-concurrent-sqlite-{}-{persistent}-{waves}-{private_network}-{postgres}-{distributed}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let final_root = root.join("application");
        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let ids: Vec<_> = plan
            .decisions
            .iter()
            .take(2)
            .map(|d| d.id.clone())
            .collect();
        plan.decisions.truncate(2);
        plan.risk_register.clear();
        for (i, d) in plan.decisions.iter_mut().enumerate() {
            d.category = DecisionCategory::Verification;
            d.dependencies = if i == 0 { vec![] } else { vec![ids[0].clone()] };
            d.acceptance_criteria = vec!["Reviewed state transition contracts pass.".into()];
        }
        plan.execution_waves = ids
            .iter()
            .enumerate()
            .map(|(i, id)| ExecutionWave {
                index: i,
                decision_ids: vec![id.clone()],
            })
            .collect();
        plan.summary.decision_count = 2;
        plan.summary.execution_wave_count = 2;
        plan.summary.high_or_critical_risk_decisions = plan
            .decisions
            .iter()
            .filter(|d| matches!(d.risk, DecisionRisk::High | DecisionRisk::Critical))
            .count();
        plan.validate().unwrap();
        let capsule = |name: &str, file: &str, source: &str| {
            let src = root.join(format!("{name}-source"));
            fs::create_dir(&src).unwrap();
            fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
            fs::write(src.join(file), source).unwrap();
            let graph = analyze_repository(&src).unwrap();
            let seed = graph
                .symbols
                .iter()
                .find(|s| s.name == "transform")
                .unwrap();
            let out = root.join(name);
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: name.into(),
                    description: "Reviewed state transition fixture".into(),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: out.clone(),
                },
            )
            .unwrap();
            out
        };
        let py = |fault: bool| {
            format!(
                r#"import json
import sys
import sqlite3
import time
import os
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs
class PeerHandler(BaseHTTPRequestHandler):
    def do_GET(self):
        number=int(parse_qs(urlparse(self.path).query)['n'][0])
        data=json.dumps({{'peer_result':number*7+3}}).encode()
        self.send_response(200)
        self.send_header('Content-Type','application/json')
        self.send_header('Content-Length',str(len(data)))
        self.end_headers()
        self.wfile.write(data)
pg_connection=None
def transform(request):
    global pg_connection
    if 'pg_action' in request:
        import psycopg
        if pg_connection is None:
            pg_connection=psycopg.connect(host=os.environ['COMPOSER_POSTGRES_HOST'],
                user=os.environ['COMPOSER_POSTGRES_USER'],password=os.environ['COMPOSER_POSTGRES_PASSWORD'],
                dbname=os.environ['COMPOSER_POSTGRES_DB'],connect_timeout=5,autocommit=True)
        action=request['pg_action']
        if action=='rollback':
            try:
                with pg_connection.transaction():
                    pg_connection.execute("INSERT INTO public.state VALUES ('value',99)")
                    pg_connection.execute('SELECT 1/0')
            except psycopg.errors.DivisionByZero:
                return {{'result':'rolled_back'}}
            raise RuntimeError('expected transaction error')
        if action=='observe':
            row=pg_connection.execute("SELECT value FROM public.state WHERE key='value'").fetchone()
            return {{'result':row[0] if row else 0}}
        if action=='commit':
            expected=request['before']
            row=pg_connection.execute("SELECT value FROM public.state WHERE key='value'").fetchone()
            if (row[0] if row else 0)!=expected: raise RuntimeError('dependency state mismatch')
            delta=request['delta']
            with pg_connection.transaction():
                pg_connection.execute("INSERT INTO public.state VALUES ('value',%s) ON CONFLICT(key) DO UPDATE SET value=state.value+excluded.value",
                    (delta+(1 if {} else 0),))
            return {{'result':expected+delta}}
        raise RuntimeError('unknown PostgreSQL action')
    if 'state' not in request: return request
    state = request['state']
    delta = request['operation']['delta']
    state['value'] += delta
    with sqlite3.connect('/state/state.sqlite', timeout=10) as db:
        db.execute('CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY, value INTEGER NOT NULL)')
        stored_delta = delta + (1 if {} and request['operation'].get('concurrent') else 0)
        db.execute("INSERT INTO state VALUES ('value',?) ON CONFLICT(key) DO UPDATE SET value=value+excluded.value",(stored_delta,))
        if request['operation'].get('concurrent'):
            db.execute("INSERT INTO state VALUES ('python-ready',1)")
    if request['operation'].get('concurrent'):
        deadline=time.monotonic()+15
        while time.monotonic()<deadline:
            with sqlite3.connect('/state/state.sqlite',timeout=10) as db:
                if db.execute("SELECT value FROM state WHERE key='node-ready'").fetchone()==(1,):
                    return {{'state':state,'result':state['value']}}
            time.sleep(0.05)
        raise RuntimeError('concurrent peer never arrived')
    return {{'state':state,'result':state['value']}}
if __name__ == '__main__':
    request=json.load(sys.stdin)
    if request.get('service_protocol') == 1:
        if os.environ.get('COMPOSER_PRIVATE_NETWORK')=='1':
            server=ThreadingHTTPServer(('0.0.0.0',8080),PeerHandler)
            threading.Thread(target=server.serve_forever,daemon=True).start()
        count=0
        for index in range(1,request['request_count']+1):
            path='/request/request-%d.json'%index
            until=time.monotonic()+20
            while not os.path.isfile(path):
                if time.monotonic()>until: raise RuntimeError('request timeout')
                time.sleep(0.05)
            with open(path) as f: answer=transform(json.load(f))
            count+=1
            answer['session_count']=count
            temp='/case/.response-%d.tmp'%index
            with open(temp,'w') as f: json.dump(answer,f)
            os.replace(temp,'/case/response-%d.json'%index)
        print(json.dumps({{'completed':True}}))
    else:
        print(json.dumps(transform(request)))
"#,
                if fault { "True" } else { "False" },
                if fault { "True" } else { "False" }
            )
        };
        let js = r#"const fs=require('fs');
const {DatabaseSync}=require('node:sqlite');
function transform(request){
  if(!('state' in request))return request;
  const state=request.state;
  const delta=request.operation.delta;
  state.value+=delta;
  const db=new DatabaseSync('/state/state.sqlite');
  db.exec('PRAGMA busy_timeout=10000');
  if(request.operation.require_ready &&
     db.prepare("SELECT count(*) AS count FROM state WHERE key IN ('python-ready','node-ready')").get().count!==2)
      throw Error('dependency markers missing');
  db.exec('CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY, value INTEGER NOT NULL)');
  db.prepare("INSERT INTO state VALUES ('value',?) ON CONFLICT(key) DO UPDATE SET value=value+excluded.value").run(delta);
  if(request.operation.concurrent){
    db.exec("INSERT INTO state VALUES ('node-ready',1)");
    const until=Date.now()+15000;
    let arrived=false;
    while(Date.now()<until){
      if(db.prepare("SELECT value FROM state WHERE key='python-ready'").get()?.value===1){arrived=true;break;}
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)),0,0,50);
    }
    if(!arrived)throw Error('concurrent peer never arrived');
  }
  db.close();
  return {state,result:state.value};
}
const request=JSON.parse(fs.readFileSync(0,'utf8'));
async function runSession(){
if(request.service_protocol===1){
  let count=0;
  for(let index=1;index<=request.request_count;index++){
    const path='/request/request-'+index+'.json';
    const until=Date.now()+20000;
    while(!fs.existsSync(path)){
      if(Date.now()>until)throw Error('request timeout');
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)),0,0,50);
    }
    const answer=transform(JSON.parse(fs.readFileSync(path,'utf8')));
    answer.session_count=++count;
    if(request.service_protocol===1 && process.env.COMPOSER_PRIVATE_NETWORK==='1'){
      const operation=JSON.parse(fs.readFileSync(path,'utf8')).operation;
      if(operation.peer_input!==undefined){
        const response=await fetch('http://worker-1:8080/?n='+encodeURIComponent(operation.peer_input),
          {signal:AbortSignal.timeout(5000)});
        if(!response.ok)throw Error('peer returned unsuccessful status');
        answer.peer_result=(await response.json()).peer_result;
      }
    }
    const tmp='/case/.response-'+index+'.tmp';
    fs.writeFileSync(tmp,JSON.stringify(answer));
    fs.renameSync(tmp,'/case/response-'+index+'.json');
  }
  process.stdout.write(JSON.stringify({completed:true}));
}else{
  process.stdout.write(JSON.stringify(transform(request)));
}
}
runSession().catch(error=>{console.error(error);process.exitCode=1;});
"#;
        let pa = capsule("python-a", "main.py", &py(false));
        let na = capsule("node-a", "main.js", js);
        let pb = capsule("python-b", "main.py", &py(true));
        let fixed = capsule("python-b-fixed", "main.py", &py(false));
        let nb = capsule("node-b", "main.js", js);
        let component =
            |capsule_root: PathBuf, language, entrypoint: &str, image: &str| PolyglotComponent {
                capsule_root,
                language,
                entrypoint: PathBuf::from(entrypoint),
                runtime_image_id: std::env::var(
                    if postgres && language == SourceLanguage::Python {
                        "COMPOSER_POSTGRES_PYTHON_IMAGE_ID"
                    } else {
                        image
                    },
                )
                .unwrap(),
                contract_cases: vec![PolyglotContractCase {
                    input: json!({"value":4}),
                    expected_output: json!({"value":4}),
                }],
            };
        let mut manifest = BindingManifest {
            schema_version: 1,
            rules: vec![],
        };
        for (i, (python, node)) in [(pa, na), (pb, nb)].into_iter().enumerate() {
            let target = root.join(format!("target-{i}"));
            fs::create_dir(&target).unwrap();
            fs::write(target.join("README.md"), "original").unwrap();
            manifest.rules.push(BindingRule {
                selector: crate::BindingSelector {
                    decision_id: Some(ids[i].clone()),
                    subsystem: None,
                    category: None,
                },
                binding: DecisionBinding::VerifyPolyglot {
                    options: PolyglotOptions {
                        components: vec![
                            component(
                                python,
                                SourceLanguage::Python,
                                "main.py",
                                "COMPOSER_PYTHON_IMAGE_ID",
                            ),
                            component(
                                node,
                                SourceLanguage::JavaScript,
                                "main.js",
                                "COMPOSER_NODE_IMAGE_ID",
                            ),
                        ],
                        pipeline_cases: vec![PolyglotPipelineCase {
                            input: json!({"value":4}),
                            expected_output: json!({"value":4}),
                        }],
                        target_root: target,
                        output_root: final_root.join(format!("component-{i}")),
                        license_reviewed: true,
                    },
                },
            });
        }
        let step = |group_index, component_index, delta, expected| ApplicationStateTransition {
            group_index,
            component_index,
            operation: json!({"delta":delta}),
            expected_state: json!({"value":expected}),
            expected_result: json!(expected),
        };
        let mut application = ApplicationPipelineContract {
            distributed_relational: None,
            relational_build: None,
            postgres_schema: None,
            group_decision_ids: ids,
            cases: vec![PolyglotPipelineCase {
                input: json!({"value":4}),
                expected_output: json!({"value":4}),
            }],
            state_traces: vec![ApplicationStateTrace {
                database: Some(composer_integration::ApplicationSqliteContract {
                    python_image_id: std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap(),
                    expected_rows: std::collections::BTreeMap::from([
                        (
                            "value".to_owned(),
                            if waves {
                                19
                            } else if persistent {
                                17
                            } else {
                                13
                            },
                        ),
                        ("python-ready".to_owned(), 1),
                        ("node-ready".to_owned(), 1),
                    ]),
                    concurrent_calls: if persistent {
                        vec![]
                    } else {
                        vec![
                            composer_integration::ApplicationConcurrentCall {
                                group_index: 1,
                                component_index: 0,
                                input: json!({"state":{"value":0},"operation":{"delta":3,"concurrent":true}}),
                                expected_output: json!({"state":{"value":3},"result":3}),
                            },
                            composer_integration::ApplicationConcurrentCall {
                                group_index: 0,
                                component_index: 1,
                                input: json!({"state":{"value":0},"operation":{"delta":3,"concurrent":true}}),
                                expected_output: json!({"state":{"value":3},"result":3}),
                            },
                        ]
                    },
                    service_request_waves: vec![],
                    private_service_network: false,
                    postgres: None,
                    persistent_sessions: if persistent {
                        [(1,0),(0,1)].into_iter().map(|(group_index,component_index)|
                            composer_integration::ApplicationServiceSession {
                                group_index,component_index,requests:vec![
                                    PolyglotContractCase{input:json!({"state":{"value":0},"operation":{"delta":3,"concurrent":true}}),
                                        expected_output:json!({"state":{"value":3},"result":3,"session_count":1})},
                                    PolyglotContractCase{input:json!({"state":{"value":3},"operation":{"delta":2}}),
                                        expected_output:json!({"state":{"value":5},"result":5,"session_count":2})},
                                ]
                            }).collect()
                    } else {
                        vec![]
                    },
                }),
                initial_state: json!({"value":0}),
                transitions: vec![
                    step(0, 0, 2, 2),
                    step(1, 1, 3, 5),
                    step(0, 1, 1, 6),
                    step(1, 0, 3, 9),
                    step(0, 0, -2, 7),
                ],
            }],
        };
        if !waves {
            let image = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
            let formal_model = if persistent {
                crate::application_reference::tests::persistent_fixture_model(&image)
            } else {
                crate::application_reference::tests::concurrent_fixture_model(&image)
            };
            let draft =
                crate::derive_application_contract(&serde_json::to_vec(&formal_model).unwrap())
                    .unwrap();
            assert_eq!(
                serde_json::to_value(&draft.state_traces).unwrap(),
                serde_json::to_value(&application.state_traces).unwrap(),
                "derived contract differs from unchanged oracle"
            );
            assert!(!draft.execution_authorized && !draft.independently_verified);
        }
        if waves {
            use composer_integration::{ApplicationServiceSession, ServiceRequestRef};
            let db = application.state_traces[0].database.as_mut().unwrap();
            db.persistent_sessions.push(ApplicationServiceSession{
                group_index:1,component_index:1,requests:vec![
                    PolyglotContractCase{input:json!({"state":{"value":0},"operation":{"delta":1,"require_ready":true}}),
                        expected_output:json!({"state":{"value":1},"result":1,"session_count":1})},
                    PolyglotContractCase{input:json!({"state":{"value":1},"operation":{"delta":1}}),
                        expected_output:json!({"state":{"value":2},"result":2,"session_count":2})},
                ]
            });
            let r = |session_index, request_index| ServiceRequestRef {
                session_index,
                request_index,
            };
            db.service_request_waves = vec![
                vec![r(0, 0), r(1, 0)],
                vec![r(2, 0)],
                vec![r(0, 1), r(1, 1), r(2, 1)],
            ];
            db.private_service_network = private_network;
            if private_network {
                db.persistent_sessions[1].requests[0].input["operation"]["peer_input"] = json!(23);
                db.persistent_sessions[1].requests[0].expected_output["peer_result"] = json!(164);
            }
            if postgres {
                let call = |input, expected_output| PolyglotContractCase {
                    input,
                    expected_output,
                };
                db.expected_rows = std::collections::BTreeMap::from([("value".to_owned(), 7)]);
                db.postgres = Some(composer_integration::ApplicationPostgresContract {
                    image_id: std::env::var("COMPOSER_POSTGRES_IMAGE_ID").unwrap(),
                    expected_rows: std::collections::BTreeMap::from([("value".to_owned(), 12)]),
                    two_phase: if distributed {
                        Some(composer_integration::ApplicationPostgresTwoPhaseContract {
                            second_image_id: std::env::var("COMPOSER_POSTGRES_IMAGE_ID").unwrap(),
                            first_delta: 3,
                            second_delta: 4,
                            expected_first: 15,
                            expected_second: 4,
                            inject_failure_after_first_prepare: true,
                            inject_interruption_after_first_commit: false,
                        })
                    } else {
                        None
                    },
                });
                db.persistent_sessions = vec![
                    ApplicationServiceSession {
                        group_index: 0,
                        component_index: 0,
                        requests: vec![
                            call(
                                json!({"pg_action":"rollback"}),
                                json!({"result":"rolled_back","session_count":1}),
                            ),
                            call(
                                json!({"pg_action":"commit","before":0,"delta":5}),
                                json!({"result":5,"session_count":2}),
                            ),
                        ],
                    },
                    ApplicationServiceSession {
                        group_index: 1,
                        component_index: 0,
                        requests: vec![
                            call(
                                json!({"pg_action":"observe"}),
                                json!({"result":0,"session_count":1}),
                            ),
                            call(
                                json!({"pg_action":"commit","before":5,"delta":7}),
                                json!({"result":12,"session_count":2}),
                            ),
                        ],
                    },
                ];
                db.service_request_waves =
                    vec![vec![r(0, 0)], vec![r(1, 0)], vec![r(0, 1)], vec![r(1, 1)]];
            }
            let mut invalid = application.clone();
            invalid.state_traces[0]
                .database
                .as_mut()
                .unwrap()
                .service_request_waves
                .swap(0, 2);
            assert!(
                execute_atomic_architecture_with_pipeline(
                    &plan,
                    &manifest,
                    &final_root,
                    &SchedulerOptions::default(),
                    Some(&invalid)
                )
                .is_err()
            );
        }
        let budget = SchedulerOptions::default();
        let mut invalid = application.clone();
        invalid.state_traces[0].transitions[0].component_index = 99;
        assert!(
            execute_atomic_architecture_with_pipeline(
                &plan,
                &manifest,
                &final_root,
                &budget,
                Some(&invalid)
            )
            .is_err()
        );
        let rejected = execute_atomic_architecture_with_pipeline(
            &plan,
            &manifest,
            &final_root,
            &budget,
            Some(&application),
        )
        .unwrap();
        assert!(
            rejected.execution.summary.verification_complete,
            "{:?}",
            rejected.execution.records
        );
        assert!(!rejected.published);
        assert!(
            rejected
                .application_failure
                .as_deref()
                .unwrap()
                .contains(if postgres {
                    "committed PostgreSQL rows differ"
                } else {
                    "persisted database rows differ"
                }),
            "{:?}",
            rejected.application_failure
        );
        assert!(!final_root.exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        if let DecisionBinding::VerifyPolyglot { options } = &mut manifest.rules[1].binding {
            options.components[0].capsule_root = fixed;
        }
        if distributed {
            let rolled = execute_atomic_architecture_with_pipeline(
                &plan,
                &manifest,
                &final_root,
                &budget,
                Some(&application),
            )
            .unwrap();
            assert!(!rolled.published);
            assert!(rolled.application_failure.as_deref().unwrap().contains(
                "injected second-prepare failure; independent checks verified rollback on both databases"),
                "{:?}",rolled.application_failure);
            assert!(!final_root.exists());
            let db = application.state_traces[0].database.as_mut().unwrap();
            db.postgres
                .as_mut()
                .unwrap()
                .two_phase
                .as_mut()
                .unwrap()
                .inject_failure_after_first_prepare = false;
        }
        let passed = execute_atomic_architecture_with_pipeline(
            &plan,
            &manifest,
            &final_root,
            &budget,
            Some(&application),
        )
        .unwrap();
        assert!(passed.published, "{:?}", passed.application_failure);
        let proof = passed.application_verification.unwrap();
        assert_eq!(proof["state_traces_passed"], 1);
        assert_eq!(proof["state_transitions_passed"], 5);
        assert_eq!(proof["database_checks_passed"], 1);
        assert_eq!(
            proof["concurrent_calls_passed"],
            if persistent { 0 } else { 2 }
        );
        assert_eq!(
            proof["concurrent_batches_passed"],
            if persistent { 0 } else { 1 }
        );
        assert_eq!(
            proof["persistent_sessions_passed"],
            if postgres {
                2
            } else if waves {
                3
            } else if persistent {
                2
            } else {
                0
            }
        );
        assert_eq!(
            proof["persistent_requests_passed"],
            if postgres {
                4
            } else if waves {
                6
            } else if persistent {
                4
            } else {
                0
            }
        );
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        assert_eq!(proof["cases_passed"], 1);
        assert_eq!(
            proof["service_waves_passed"],
            if postgres {
                4
            } else if waves {
                3
            } else {
                0
            }
        );
        assert_eq!(
            proof["postgres_checks_passed"],
            if postgres { 1 } else { 0 }
        );
        assert_eq!(
            proof["postgres_pair_checks_passed"],
            if distributed { 1 } else { 0 }
        );
        if distributed {
            assert_eq!(proof["postgres_pair_proofs"][0]["transactions_prepared"], 2);
            assert_eq!(
                proof["postgres_pair_proofs"][0]["transactions_committed"],
                2
            );
            assert_eq!(proof["postgres_pair_proofs"][0]["instances"], 2);
        }
        assert_eq!(
            proof["private_networks_passed"],
            if private_network { 1 } else { 0 }
        );
        assert_eq!(
            proof["network"],
            if private_network {
                "isolated-internal-service-bridge"
            } else {
                "none"
            }
        );
        let ledger: serde_json::Value = serde_json::from_slice(
            &fs::read(final_root.join("composer-architecture-evidence.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(ledger["application_verification"], proof);
        if distributed {
            // A separate freshly staged run enters recovery after committing
            // the first participant. Only the saved coordinator decision is
            // used to complete the second and independently recheck both.
            let mut interrupted = application.clone();
            let pair = interrupted.state_traces[0]
                .database
                .as_mut()
                .unwrap()
                .postgres
                .as_mut()
                .unwrap()
                .two_phase
                .as_mut()
                .unwrap();
            pair.inject_interruption_after_first_commit = true;
            let prior_published = root.join("first-published-application");
            fs::rename(&final_root, &prior_published).unwrap();
            // Reuse the original reviewed component output paths. The new
            // publication target is absent; the first result remains saved.
            let recovered_root = final_root.clone();
            let recovered = execute_atomic_architecture_with_pipeline(
                &plan,
                &manifest,
                &recovered_root,
                &budget,
                Some(&interrupted),
            )
            .unwrap();
            assert!(recovered.published, "{:?}", recovered.application_failure);
            let evidence = recovered.application_verification.unwrap();
            assert_eq!(evidence["postgres_pair_checks_passed"], 1);
            assert_eq!(
                evidence["postgres_pair_proofs"][0]["durable_commit_decision_synced"],
                true
            );
            assert_eq!(
                evidence["postgres_pair_proofs"][0]["recovery_after_first_commit"],
                true
            );
            assert_eq!(
                evidence["postgres_pair_proofs"][0]["recovery"]["participants_verified"],
                2
            );
            assert_eq!(
                evidence["postgres_pair_proofs"][0]["recovery"]["already_committed"],
                1
            );
            assert_eq!(
                evidence["postgres_pair_proofs"][0]["recovery"]["commits_replayed"],
                1
            );
            assert_eq!(
                evidence["postgres_pair_proofs"][0]["idempotent_replay"]["already_committed"],
                2
            );
            assert_eq!(
                evidence["postgres_pair_proofs"][0]["idempotent_replay"]["commits_replayed"],
                0
            );
            assert!(
                recovered_root
                    .join("composer-architecture-evidence.json")
                    .is_file()
            );
        }
        for i in 0..2 {
            assert_eq!(
                fs::read_to_string(root.join(format!("target-{i}/README.md"))).unwrap(),
                "original"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Windows Docker and exact local Rust/Python/Node images"]
    fn live_application_pipeline_rejects_cross_group_only_failure() {
        use composer_core::{DecisionRisk, ExecutionWave};
        use composer_integration::{
            PolyglotComponent, PolyglotContractCase, PolyglotOptions, PolyglotPipelineCase,
        };
        use composer_intelligence::{
            CapsuleOptions, SourceLanguage, analyze_repository, create_feature_capsule,
        };
        use std::{fs, path::PathBuf};
        let root =
            std::env::temp_dir().join(format!("composer-app-pipeline-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let final_root = root.join("application");
        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let ids: Vec<_> = plan
            .decisions
            .iter()
            .take(2)
            .map(|d| d.id.clone())
            .collect();
        plan.decisions.truncate(2);
        plan.risk_register.clear();
        for (i, d) in plan.decisions.iter_mut().enumerate() {
            d.category = DecisionCategory::Verification;
            d.dependencies = if i == 0 { vec![] } else { vec![ids[0].clone()] };
            d.acceptance_criteria = vec!["Reviewed subsystem process contracts pass.".into()];
        }
        plan.execution_waves = ids
            .iter()
            .enumerate()
            .map(|(i, id)| ExecutionWave {
                index: i,
                decision_ids: vec![id.clone()],
            })
            .collect();
        plan.summary.decision_count = 2;
        plan.summary.execution_wave_count = 2;
        plan.summary.high_or_critical_risk_decisions = plan
            .decisions
            .iter()
            .filter(|d| matches!(d.risk, DecisionRisk::High | DecisionRisk::Critical))
            .count();
        plan.validate().unwrap();
        let capsule = |name: &str, file: &str, source: &str, symbol: &str| {
            let src = root.join(format!("{name}-source"));
            fs::create_dir_all(src.join(file).parent().unwrap()).unwrap();
            fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
            fs::write(src.join(file), source).unwrap();
            if name == "rust-triple" {
                fs::write(src.join("Cargo.toml"),"[package]\nname='rust_triple'\nversion='0.1.0'\nedition='2024'\nlicense='MIT'\n").unwrap();
            }
            let graph = analyze_repository(&src).unwrap();
            let seed = graph.symbols.iter().find(|s| s.name == symbol).unwrap();
            let out = root.join(name);
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: name.into(),
                    description: "Reviewed local arithmetic fixture".into(),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: out.clone(),
                },
            )
            .unwrap();
            out
        };
        let rust = capsule(
            "rust-triple",
            "src/main.rs",
            r#"use std::io::Read;
fn triple(value:i64)->i64 {value*3}
fn main(){
 let mut input=String::new();
 std::io::stdin().read_to_string(&mut input).unwrap();
 let value:i64=input.trim().trim_end_matches('}').split_once(':').unwrap().1.trim().parse().unwrap();
 println!("{{\"value\":{}}}",triple(value));
}"#,
            "triple",
        );
        let python = |expression: &str| {
            format!(
                "import json\nimport sys\ndef transform(value):\n    return {expression}\nif __name__ == '__main__':\n    request=json.load(sys.stdin)\n    print(json.dumps({{'value':transform(request['value'])}}))\n"
            )
        };
        let double = capsule(
            "python-double",
            "main.py",
            &python("value * 2"),
            "transform",
        );
        let faulty = capsule(
            "python-fault",
            "main.py",
            &python("value if value >= 0 else value + 1"),
            "transform",
        );
        let identity = capsule("python-identity", "main.py", &python("value"), "transform");
        let node = capsule(
            "node-increment",
            "main.js",
            "const fs=require('fs');\nfunction increment(value){return value+1;}\nconst request=JSON.parse(fs.readFileSync(0,'utf8'));\nprocess.stdout.write(JSON.stringify({value:increment(request.value)}));\n",
            "increment",
        );
        let component = |capsule_root: PathBuf,
                         language,
                         entrypoint: &str,
                         image: &str,
                         input: i64,
                         expected: i64| PolyglotComponent {
            capsule_root,
            language,
            entrypoint: PathBuf::from(entrypoint),
            runtime_image_id: std::env::var(image).unwrap(),
            contract_cases: vec![PolyglotContractCase {
                input: json!({"value":input}),
                expected_output: json!({"value":expected}),
            }],
        };
        let case = |input: i64, expected: i64| PolyglotPipelineCase {
            input: json!({"value":input}),
            expected_output: json!({"value":expected}),
        };
        let target_a = root.join("target-a");
        let target_b = root.join("target-b");
        fs::create_dir(&target_a).unwrap();
        fs::create_dir(&target_b).unwrap();
        fs::write(target_a.join("README.md"), "original A").unwrap();
        fs::write(target_b.join("README.md"), "original B").unwrap();
        let group_a = PolyglotOptions {
            components: vec![
                component(
                    rust,
                    SourceLanguage::Rust,
                    "Cargo.toml",
                    "COMPOSER_RUST_IMAGE_ID",
                    4,
                    12,
                ),
                component(
                    double,
                    SourceLanguage::Python,
                    "main.py",
                    "COMPOSER_PYTHON_IMAGE_ID",
                    12,
                    24,
                ),
            ],
            pipeline_cases: vec![case(4, 24)],
            target_root: target_a.clone(),
            output_root: final_root.join("component-a"),
            license_reviewed: true,
        };
        let mut group_b = PolyglotOptions {
            components: vec![
                component(
                    faulty,
                    SourceLanguage::Python,
                    "main.py",
                    "COMPOSER_PYTHON_IMAGE_ID",
                    24,
                    24,
                ),
                component(
                    node,
                    SourceLanguage::JavaScript,
                    "main.js",
                    "COMPOSER_NODE_IMAGE_ID",
                    24,
                    25,
                ),
            ],
            pipeline_cases: vec![case(24, 25)],
            target_root: target_b.clone(),
            output_root: final_root.join("component-b"),
            license_reviewed: true,
        };
        let rule = |id: String, options| BindingRule {
            selector: crate::BindingSelector {
                decision_id: Some(id),
                subsystem: None,
                category: None,
            },
            binding: DecisionBinding::VerifyPolyglot { options },
        };
        let mut manifest = BindingManifest {
            schema_version: 1,
            rules: vec![
                rule(ids[0].clone(), group_a.clone()),
                rule(ids[1].clone(), group_b.clone()),
            ],
        };
        let application = ApplicationPipelineContract {
            distributed_relational: None,
            relational_build: None,
            postgres_schema: None,
            state_traces: vec![],
            group_decision_ids: ids.clone(),
            cases: vec![case(4, 25), case(-2, -11)],
        };
        let budget = SchedulerOptions::default();
        let mut omitted = application.clone();
        omitted.group_decision_ids.pop();
        assert!(
            execute_atomic_architecture_with_pipeline(
                &plan,
                &manifest,
                &final_root,
                &budget,
                Some(&omitted)
            )
            .is_err()
        );
        let mut reverse = application.clone();
        reverse.group_decision_ids.reverse();
        assert!(
            execute_atomic_architecture_with_pipeline(
                &plan,
                &manifest,
                &final_root,
                &budget,
                Some(&reverse)
            )
            .is_err()
        );
        let rejected = execute_atomic_architecture_with_pipeline(
            &plan,
            &manifest,
            &final_root,
            &budget,
            Some(&application),
        )
        .unwrap();
        assert!(
            rejected.execution.summary.verification_complete,
            "{:?}",
            rejected.execution.records
        );
        assert_eq!(rejected.execution.summary.verified, 2);
        assert!(!rejected.published);
        assert!(rejected.application_verification.is_none());
        assert!(
            rejected
                .application_failure
                .as_deref()
                .unwrap()
                .contains("cross-group output differs"),
            "{:?}",
            rejected.application_failure
        );
        assert!(!final_root.exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        group_b.components[0].capsule_root = identity;
        manifest.rules[1] = rule(ids[1].clone(), group_b.clone());
        let mut application = application;
        application.relational_build = Some(crate::relational_publication::tests::fixture());
        if let Ok(image_id) = std::env::var("COMPOSER_DISTRIBUTED_IMAGE_ID") {
            application.distributed_relational = Some(
                crate::distributed_relational_publication::tests::fixture(&image_id),
            );
        }
        if let Ok(image_id) = std::env::var("COMPOSER_POSTGRES_IMAGE_ID") {
            application.postgres_schema = Some(serde_json::from_value(json!({
                "image_id":image_id,
                "current":{"tables":{}},
                "desired":{"tables":{"items":{"columns":{"id":{"kind":"integer"}},"primary_key":["id"]}}}
            })).unwrap());
        }
        let passed = execute_atomic_architecture_with_pipeline(
            &plan,
            &manifest,
            &final_root,
            &budget,
            Some(&application),
        )
        .unwrap();
        assert!(passed.published, "{:?}", passed.application_failure);
        let proof = passed.application_verification.unwrap();
        assert_eq!(proof["cases_passed"], 2);
        assert_eq!(proof["steps"].as_array().unwrap().len(), 4);
        assert_eq!(proof["runtime_bytes_verified"], true);
        assert_eq!(proof["relational_build"]["runtime"]["http_cases_passed"], 4);
        assert!(
            final_root
                .join("relational-application/composer-relational-evidence.json")
                .is_file()
        );
        if application.postgres_schema.is_some() {
            assert!(final_root.join("composer-schema-initial.sql").is_file());
            assert!(
                fs::read_to_string(final_root.join("composer-schema-migration.sql"))
                    .unwrap()
                    .contains("CREATE TABLE")
            );
            let schema_evidence: serde_json::Value = serde_json::from_slice(
                &fs::read(final_root.join("composer-schema-evidence.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(proof["postgres_schema"], schema_evidence);
        }
        if application.distributed_relational.is_some() {
            assert_eq!(
                proof["distributed_relational"]["runtime"]["participants"],
                3
            );
            assert!(
                final_root
                    .join("distributed-relational/composer-distributed-evidence.json")
                    .is_file()
            );
        }
        let ledger: serde_json::Value = serde_json::from_slice(
            &fs::read(final_root.join("composer-architecture-evidence.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(ledger["application_verification"], proof);
        assert_eq!(
            fs::read_to_string(target_a.join("README.md")).unwrap(),
            "original A"
        );
        assert_eq!(
            fs::read_to_string(target_b.join("README.md")).unwrap(),
            "original B"
        );
        // Directly test that the independent gate detects mutated staged
        // runtime bytes even if the capsule manifest itself is still valid.
        let group_a_root = final_root.join("component-a");
        let group_b_root = final_root.join("component-b");
        let runtime =
            group_b_root.join(".composer/polyglot/components/python-identity/runtime/main.py");
        fs::write(&runtime, "print('tampered')\n").unwrap();
        let error = composer_integration::verify_staged_application_pipeline(
            &[
                (group_a_root, group_a.components),
                (group_b_root, group_b.components),
            ],
            &application.cases,
            &final_root,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("staged runtime differs"),
            "{error}"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Windows Docker, pinned strsim cache and exact Rust/Python/Node image IDs"]
    fn live_atomic_mixed_bundle_rejects_pipeline_failure_then_publishes() {
        use composer_core::{DecisionRisk, ExecutionWave};
        use composer_integration::{
            PolyglotComponent, PolyglotContractCase, PolyglotOptions, PolyglotPipelineCase,
        };
        use composer_intelligence::{
            CapsuleOptions, SourceLanguage, analyze_repository, create_feature_capsule,
        };
        use std::fs;
        use std::path::PathBuf;
        let root =
            std::env::temp_dir().join(format!("composer-mixed-atomic-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let final_root = root.join("application");
        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let ids: Vec<_> = plan
            .decisions
            .iter()
            .take(2)
            .map(|d| d.id.clone())
            .collect();
        plan.decisions.truncate(2);
        plan.risk_register.clear();
        for (i, d) in plan.decisions.iter_mut().enumerate() {
            d.category = DecisionCategory::Verification;
            d.dependencies = if i == 0 { vec![] } else { vec![ids[0].clone()] };
            d.acceptance_criteria = vec![
                if i == 0 {
                    "Reviewed string similarity contract passes."
                } else {
                    "Independent Rust to Python to JavaScript pipeline contracts pass."
                }
                .into(),
            ];
        }
        plan.execution_waves = ids
            .iter()
            .enumerate()
            .map(|(i, id)| ExecutionWave {
                index: i,
                decision_ids: vec![id.clone()],
            })
            .collect();
        plan.summary.decision_count = 2;
        plan.summary.execution_wave_count = 2;
        plan.summary.high_or_critical_risk_decisions = plan
            .decisions
            .iter()
            .filter(|d| matches!(d.risk, DecisionRisk::High | DecisionRisk::Critical))
            .count();
        plan.validate().unwrap();

        let sub = root.join("rust-library");
        let target = sub.join("target");
        fs::create_dir_all(target.join("src")).unwrap();
        fs::create_dir_all(target.join("tests")).unwrap();
        fs::write(
            target.join("Cargo.toml"),
            b"[package]\nname='repair_fixture'\nversion='0.1.0'\nedition='2024'\n",
        )
        .unwrap();
        fs::write(target.join("src/lib.rs"), "").unwrap();
        let contract=b"use repair_fixture::ported_similarity;\n#[test] fn oracle(){assert_eq!(ported_similarity(\"abc\",\"abc\"),1.0);assert!(ported_similarity(\"MARTHA\",\"MARHTA\")>0.96);assert!(ported_similarity(\"MARTHA\",\"MARHTA\")<0.962);}\n";
        fs::write(target.join("tests/contract.rs"), contract).unwrap();
        let mut library = upstream(&sub, "jaro_winkler");
        if let DecisionBinding::RecoverUpstreamRust { output_root, .. } = &mut library {
            *output_root = final_root.join("component-library");
        }

        let capsule = |name: &str, file: &str, source: &str, symbol: &str| {
            let src = root.join(format!("{name}-source"));
            fs::create_dir_all(src.join(file).parent().unwrap()).unwrap();
            fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
            fs::write(src.join(file), source).unwrap();
            if name == "rust-triple" {
                fs::write(src.join("Cargo.toml"),"[package]\nname='rust_triple'\nversion='0.1.0'\nedition='2024'\nlicense='MIT'\n").unwrap();
            }
            let graph = analyze_repository(&src).unwrap();
            let seed = graph.symbols.iter().find(|s| s.name == symbol).unwrap();
            let out = root.join(name);
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: name.into(),
                    description: "Reviewed local arithmetic fixture".into(),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: out.clone(),
                },
            )
            .unwrap();
            out
        };
        let rust = capsule(
            "rust-triple",
            "src/main.rs",
            r#"use std::io::Read;
fn triple(value:i64)->i64 { value*3 }
fn main() {
 let mut input=String::new();
 std::io::stdin().read_to_string(&mut input).unwrap();
 let value:i64=input.trim().trim_end_matches('}').split_once(':').unwrap().1.trim().parse().unwrap();
 println!("{{\"value\":{}}}",triple(value));
}"#,
            "triple",
        );
        let python = capsule(
            "python-double",
            "main.py",
            "import json\nimport sys\ndef double(value):\n    return value * 2\nif __name__ == '__main__':\n    request = json.load(sys.stdin)\n    print(json.dumps({'value': double(request['value'])}))\n",
            "double",
        );
        let node = capsule(
            "node-increment",
            "main.js",
            "const fs = require('fs');\nfunction increment(value) { return value + 1; }\nconst request=JSON.parse(fs.readFileSync(0,'utf8'));\nprocess.stdout.write(JSON.stringify({value:increment(request.value)}));\n",
            "increment",
        );
        let component = |capsule_root: PathBuf,
                         language,
                         entrypoint: &str,
                         image: &str,
                         input: i64,
                         expected: i64| PolyglotComponent {
            capsule_root,
            language,
            entrypoint: PathBuf::from(entrypoint),
            runtime_image_id: std::env::var(image).unwrap(),
            contract_cases: vec![PolyglotContractCase {
                input: json!({"value":input}),
                expected_output: json!({"value":expected}),
            }],
        };
        let pipeline_target = root.join("pipeline-target");
        fs::create_dir(&pipeline_target).unwrap();
        fs::write(
            pipeline_target.join("README.md"),
            "original pipeline target",
        )
        .unwrap();
        let mut pipeline = PolyglotOptions {
            components: vec![
                component(
                    rust,
                    SourceLanguage::Rust,
                    "Cargo.toml",
                    "COMPOSER_RUST_IMAGE_ID",
                    4,
                    12,
                ),
                component(
                    python,
                    SourceLanguage::Python,
                    "main.py",
                    "COMPOSER_PYTHON_IMAGE_ID",
                    12,
                    24,
                ),
                component(
                    node,
                    SourceLanguage::JavaScript,
                    "main.js",
                    "COMPOSER_NODE_IMAGE_ID",
                    24,
                    25,
                ),
            ],
            pipeline_cases: vec![
                PolyglotPipelineCase {
                    input: json!({"value":4}),
                    expected_output: json!({"value":25}),
                },
                PolyglotPipelineCase {
                    input: json!({"value":-2}),
                    expected_output: json!({"value":-11}),
                },
            ],
            target_root: pipeline_target.clone(),
            output_root: final_root.join("component-pipeline"),
            license_reviewed: true,
        };
        let rule = |id: String, binding| BindingRule {
            selector: crate::BindingSelector {
                decision_id: Some(id),
                subsystem: None,
                category: None,
            },
            binding,
        };
        // Keep reviewed expectations identical; deliberately use a reviewed
        // wrong implementation that passes the individual example but fails
        // the second cross-language case.
        let good_python = pipeline.components[1].capsule_root.clone();
        pipeline.components[1].capsule_root = capsule(
            "python-fault",
            "main.py",
            "import json\nimport sys\ndef double(value):\n    return value * 2 if value >= 0 else value\nif __name__ == '__main__':\n    request=json.load(sys.stdin)\n    print(json.dumps({'value':double(request['value'])}))\n",
            "double",
        );
        let manifest = BindingManifest {
            schema_version: 1,
            rules: vec![
                rule(ids[0].clone(), library),
                rule(
                    ids[1].clone(),
                    DecisionBinding::VerifyPolyglot {
                        options: pipeline.clone(),
                    },
                ),
            ],
        };
        let budget = SchedulerOptions::default();
        let rejected = execute_atomic_architecture(&plan, &manifest, &final_root, &budget).unwrap();
        assert!(!rejected.published);
        assert_eq!(
            rejected.execution.summary.verified, 1,
            "{:?}",
            rejected.execution.records
        );
        let failed = rejected
            .execution
            .records
            .iter()
            .find(|r| r.decision_id == ids[1])
            .unwrap();
        assert_eq!(failed.status, DecisionExecutionStatus::Failed);
        assert!(
            failed
                .failure
                .as_deref()
                .unwrap()
                .contains("polyglot behavioral mismatch"),
            "{failed:?}"
        );
        assert!(!final_root.exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        pipeline.components[1].capsule_root = good_python;
        let mut fixed = manifest;
        fixed.rules[1].binding = DecisionBinding::VerifyPolyglot { options: pipeline };
        let result = execute_atomic_architecture(&plan, &fixed, &final_root, &budget).unwrap();
        assert!(result.published, "{:?}", result.execution.records);
        assert!(result.execution.summary.verification_complete);
        assert_eq!(result.execution.summary.verified, 2);
        let evidence: serde_json::Value = serde_json::from_slice(
            &fs::read(final_root.join("composer-architecture-evidence.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(evidence["polyglot_pipeline_cases_passed"][&ids[1]], 2);
        assert!(
            final_root
                .join("component-library/composer-upstream-crate-evidence.json")
                .is_file()
        );
        assert!(final_root.join("component-pipeline/.composer/polyglot/components/rust-triple/capsule/manifest.json").is_file());
        assert!(final_root.join("component-pipeline/.composer/polyglot/components/python-double/capsule/manifest.json").is_file());
        assert!(final_root.join("component-pipeline/.composer/polyglot/components/node-increment/capsule/manifest.json").is_file());
        assert_eq!(
            fs::read(target.join("tests/contract.rs")).unwrap(),
            contract
        );
        assert_eq!(
            fs::read_to_string(pipeline_target.join("README.md")).unwrap(),
            "original pipeline target"
        );
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Windows Docker and pinned strsim cache"]
    fn live_atomic_bundle_rolls_back_late_failure_and_publishes_all() {
        use composer_core::{DecisionRisk, ExecutionWave};
        use std::fs;
        let root = std::env::temp_dir().join(format!(
            "composer-atomic-bundle-test-{}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let final_root = root.join("application");
        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let ids: Vec<_> = plan
            .decisions
            .iter()
            .take(2)
            .map(|d| d.id.clone())
            .collect();
        plan.decisions.truncate(2);
        plan.risk_register.clear();
        for (i, d) in plan.decisions.iter_mut().enumerate() {
            d.category = DecisionCategory::Verification;
            d.dependencies = if i == 0 { vec![] } else { vec![ids[0].clone()] };
            d.acceptance_criteria = vec!["Independent string similarity contract passes.".into()];
        }
        plan.execution_waves = ids
            .iter()
            .enumerate()
            .map(|(i, id)| ExecutionWave {
                index: i,
                decision_ids: vec![id.clone()],
            })
            .collect();
        plan.summary.decision_count = 2;
        plan.summary.execution_wave_count = 2;
        plan.summary.high_or_critical_risk_decisions = plan
            .decisions
            .iter()
            .filter(|d| matches!(d.risk, DecisionRisk::High | DecisionRisk::Critical))
            .count();
        plan.validate().unwrap();
        let contract=b"use repair_fixture::ported_similarity;\n#[test] fn oracle(){assert_eq!(ported_similarity(\"abc\",\"abc\"),1.0);assert!(ported_similarity(\"MARTHA\",\"MARHTA\")>0.96);assert!(ported_similarity(\"MARTHA\",\"MARHTA\")<0.962);}\n";
        let mut manifest = BindingManifest {
            schema_version: 1,
            rules: vec![],
        };
        for (i, id) in ids.iter().enumerate() {
            let sub = root.join(format!("case-{i}"));
            let target = sub.join("target");
            fs::create_dir_all(target.join("src")).unwrap();
            fs::create_dir_all(target.join("tests")).unwrap();
            fs::write(
                target.join("Cargo.toml"),
                b"[package]\nname='repair_fixture'\nversion='0.1.0'\nedition='2024'\n",
            )
            .unwrap();
            fs::write(target.join("src/lib.rs"), "").unwrap();
            fs::write(target.join("tests/contract.rs"), contract).unwrap();
            let mut binding = upstream(&sub, if i == 0 { "jaro_winkler" } else { "jaro" });
            if let DecisionBinding::RecoverUpstreamRust { output_root, .. } = &mut binding {
                *output_root = final_root.join(format!("component-{i}"));
            }
            manifest.rules.push(BindingRule {
                selector: crate::BindingSelector {
                    decision_id: Some(id.clone()),
                    subsystem: None,
                    category: None,
                },
                binding,
            });
        }
        let options = SchedulerOptions::default();
        let mut incomplete = manifest.clone();
        incomplete.rules.pop();
        assert!(execute_atomic_architecture(&plan, &incomplete, &final_root, &options).is_err());
        let mut wrong_output = manifest.clone();
        if let DecisionBinding::RecoverUpstreamRust { output_root, .. } =
            &mut wrong_output.rules[1].binding
        {
            *output_root = root.join("outside");
        }
        assert!(execute_atomic_architecture(&plan, &wrong_output, &final_root, &options).is_err());
        assert!(!root.join("outside").exists());
        assert!(!final_root.exists());
        // An execution budget failure after the first verified component
        // must also discard the entire unpublished transaction.
        let bounded = SchedulerOptions {
            auto_repair: false,
            max_engine_executions: 1,
        };
        assert!(matches!(
            execute_atomic_architecture(&plan, &manifest, &final_root, &bounded),
            Err(OrchestrationError::ExecutionLimitExceeded)
        ));
        assert!(!final_root.exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        let failed = execute_atomic_architecture(&plan, &manifest, &final_root, &options).unwrap();
        assert!(!failed.published);
        assert_eq!(failed.execution.summary.verified, 1);
        assert_eq!(failed.execution.summary.failed, 1);
        assert!(!final_root.exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        let mut good = manifest.clone();
        if let DecisionBinding::RecoverUpstreamRust { candidates, .. } = &mut good.rules[1].binding
        {
            candidates[0].public_symbol = "jaro_winkler".into();
        }
        let result = execute_atomic_architecture(&plan, &good, &final_root, &options).unwrap();
        assert!(result.published);
        assert!(result.execution.summary.verification_complete);
        assert_eq!(result.execution.summary.verified, 2);
        assert_eq!(result.components.len(), 2);
        for i in 0..2 {
            assert!(
                final_root
                    .join(format!(
                        "component-{i}/composer-upstream-crate-evidence.json"
                    ))
                    .is_file()
            );
            assert_eq!(
                fs::read(root.join(format!("case-{i}/target/tests/contract.rs"))).unwrap(),
                contract
            );
        }
        assert!(
            final_root
                .join("composer-architecture-evidence.json")
                .is_file()
        );
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".composer-atomic-")
        }));
        let before = fs::read(final_root.join("composer-architecture-evidence.json")).unwrap();
        assert!(execute_atomic_architecture(&plan, &good, &final_root, &options).is_err());
        assert_eq!(
            fs::read(final_root.join("composer-architecture-evidence.json")).unwrap(),
            before
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Docker and pinned strsim archive/source cache"]
    fn live_regeneration_replaces_multiple_failed_subsystems() {
        use std::fs;
        let root = std::env::temp_dir().join(format!(
            "composer-multi-regeneration-{}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let parent = "product-contract-boundary".to_owned();
        let ids: Vec<_> = plan
            .decisions
            .iter()
            .filter(|d| d.dependencies == vec![parent.clone()])
            .take(2)
            .map(|d| d.id.clone())
            .collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(
            plan.decisions
                .iter()
                .find(|d| d.id == ids[0])
                .unwrap()
                .subsystem,
            plan.decisions
                .iter()
                .find(|d| d.id == ids[1])
                .unwrap()
                .subsystem
        );
        let rule = |id: String, binding| BindingRule {
            selector: crate::BindingSelector {
                decision_id: Some(id),
                subsystem: None,
                category: None,
            },
            binding,
        };
        let mut manifest = BindingManifest {
            schema_version: 1,
            rules: vec![rule(
                parent.clone(),
                DecisionBinding::AnalyzeRepository {
                    repository: root.clone(),
                },
            )],
        };
        let mut alternatives = BTreeMap::new();
        let contract = b"use repair_fixture::ported_similarity;\n#[test] fn oracle(){assert_eq!(ported_similarity(\"abc\",\"abc\"),1.0);assert!(ported_similarity(\"MARTHA\",\"MARHTA\")>0.96);assert!(ported_similarity(\"MARTHA\",\"MARHTA\")<0.962);}\n";
        for (i, id) in ids.iter().enumerate() {
            let sub = root.join(format!("case-{i}"));
            let target = sub.join("target");
            fs::create_dir_all(target.join("src")).unwrap();
            fs::create_dir_all(target.join("tests")).unwrap();
            fs::write(
                target.join("Cargo.toml"),
                b"[package]\nname='repair_fixture'\nversion='0.1.0'\nedition='2024'\n",
            )
            .unwrap();
            fs::write(target.join("src/lib.rs"), "").unwrap();
            fs::write(target.join("tests/contract.rs"), contract).unwrap();
            plan.decisions
                .iter_mut()
                .find(|d| &d.id == id)
                .unwrap()
                .category = DecisionCategory::Verification;
            manifest
                .rules
                .push(rule(id.clone(), upstream(&sub, "jaro")));
            alternatives.insert(id.clone(), vec![upstream(&sub, "jaro_winkler")]);
        }
        struct Model;
        impl crate::CompositionModel for Model {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                let corrections:Vec<_>=input["input"]["failures"].as_array().unwrap().iter().map(|f|
                    json!({"failed_decision_id":f["decision_id"],"title":"Repair similarity adapter",
                    "rationale":"Replace the failed implementation while retaining the contract.","additional_prerequisites":[]})
                ).collect();
                assert_eq!(corrections.len(), 2);
                Ok(json!({"corrections":corrections}).to_string())
            }
        }
        let real_model = std::env::var("COMPOSER_REGENERATION_MODEL")
            .ok()
            .map(|model| crate::HttpCompositionModel {
                provider: crate::ModelProvider::Ollama,
                model,
            });
        let model: &dyn crate::CompositionModel = real_model
            .as_ref()
            .map(|m| m as &dyn crate::CompositionModel)
            .unwrap_or(&Model);
        let result = execute_architecture_with_regeneration(
            model,
            &plan,
            &manifest,
            &alternatives,
            &SchedulerOptions::default(),
        )
        .unwrap();
        assert_eq!(result.initial.summary.failed, 2, "{}", result.limitation);
        assert!(result.advisory.is_some(), "{}", result.limitation);
        let advisory = result.advisory.unwrap();
        let replay = result.replay.unwrap();
        assert_eq!(advisory.actions.len(), 2);
        assert_eq!(replay.summary.failed, 0);
        assert_eq!(replay.source_plan_revision, plan.revision + 1);
        assert_eq!(replay.summary.engine_executions, 3);
        for (i, id) in ids.iter().enumerate() {
            let action = advisory
                .actions
                .iter()
                .find(|a| &a.failed_decision_id == id)
                .unwrap();
            let old = replay
                .records
                .iter()
                .find(|r| &r.decision_id == id)
                .unwrap();
            let new = replay
                .records
                .iter()
                .find(|r| r.decision_id == action.verification_decision_id)
                .unwrap();
            assert_eq!(old.status, DecisionExecutionStatus::Superseded);
            assert_eq!(new.status, DecisionExecutionStatus::Verified);
            assert!(!new.reused_evidence);
            assert_eq!(
                fs::read(root.join(format!("case-{i}/target/tests/contract.rs"))).unwrap(),
                contract
            );
        }
        assert!(!replay.summary.verification_complete);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires Docker and pinned strsim archive/source cache"]
    fn live_regenerated_architecture_executes_reviewed_verifier() {
        use std::fs;
        let root = std::env::temp_dir().join(format!(
            "composer-regeneration-execution-{}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let target = root.join("target");
        fs::create_dir_all(target.join("src")).unwrap();
        fs::create_dir_all(target.join("tests")).unwrap();
        let manifest_bytes = b"[package]\nname='repair_fixture'\nversion='0.1.0'\nedition='2024'\n";
        let contract=b"use repair_fixture::ported_similarity;\n#[test] fn oracle() { assert_eq!(ported_similarity(\"abc\",\"xyz\"),0.0); assert_eq!(ported_similarity(\"abc\",\"abc\"),1.0); assert!(ported_similarity(\"MARTHA\",\"MARHTA\") > 0.96); assert!(ported_similarity(\"MARTHA\",\"MARHTA\") < 0.962); }\n";
        fs::write(target.join("Cargo.toml"), manifest_bytes).unwrap();
        fs::write(target.join("src/lib.rs"), "").unwrap();
        fs::write(target.join("tests/contract.rs"), contract).unwrap();
        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let id = "product-contract-boundary".to_owned();
        plan.decisions
            .iter_mut()
            .find(|d| d.id == id)
            .unwrap()
            .category = DecisionCategory::Verification;
        let downstream = plan
            .decisions
            .iter()
            .find(|d| {
                d.dependencies == vec![id.clone()]
                    && crate::EngineKind::AnalyzeRepository.supports_category(d.category)
            })
            .unwrap()
            .id
            .clone();
        let rule = |id: String, binding| BindingRule {
            selector: crate::BindingSelector {
                decision_id: Some(id),
                subsystem: None,
                category: None,
            },
            binding,
        };
        let manifest = BindingManifest {
            schema_version: 1,
            rules: vec![
                rule(id.clone(), upstream(&root, "jaro")),
                rule(
                    downstream.clone(),
                    DecisionBinding::AnalyzeRepository {
                        repository: root.join("output"),
                    },
                ),
            ],
        };
        let alternatives = BTreeMap::from([(id.clone(), vec![upstream(&root, "jaro_winkler")])]);
        // A scripted model is used to test admission and graph execution
        // deterministically. The actual upstream builds/tests use Docker.
        struct Model {
            calls: std::cell::Cell<usize>,
        }
        impl crate::CompositionModel for Model {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                assert_eq!(
                    input["input"]["failures"][0]["decision_id"],
                    "product-contract-boundary"
                );
                let attempt = self.calls.get();
                self.calls.set(attempt + 1);
                let deps = if attempt == 0 {
                    vec!["invented-prerequisite"]
                } else {
                    vec![]
                };
                Ok(json!({"corrections":[{
                    "failed_decision_id":"product-contract-boundary",
                    "title":"Replace incompatible similarity implementation",
                    "rationale":"The observed similarity contract requires the reviewed alternative.",
                    "additional_prerequisites":deps
                }]}).to_string())
            }
        }
        let model = Model {
            calls: std::cell::Cell::new(0),
        };
        let result = execute_architecture_with_regeneration(
            &model,
            &plan,
            &manifest,
            &alternatives,
            &SchedulerOptions::default(),
        )
        .unwrap();
        assert_eq!(model.calls.get(), 2);
        assert_eq!(result.initial.summary.failed, 1);
        assert_eq!(result.initial.summary.engine_executions, 1);
        assert_eq!(
            result
                .initial
                .records
                .iter()
                .find(|r| r.decision_id == id)
                .unwrap()
                .status,
            DecisionExecutionStatus::Failed
        );
        let advice = result.advisory.unwrap();
        let replacement = &advice.actions[0].verification_decision_id;
        let replay = result.replay.unwrap();
        assert_eq!(replay.source_plan_revision, plan.revision + 1);
        assert_eq!(replay.summary.engine_executions, 2);
        assert_eq!(
            replay
                .records
                .iter()
                .find(|r| r.decision_id == id)
                .unwrap()
                .status,
            DecisionExecutionStatus::Superseded
        );
        let verified = replay
            .records
            .iter()
            .find(|r| &r.decision_id == replacement)
            .unwrap();
        assert_eq!(verified.status, DecisionExecutionStatus::Verified);
        assert!(!verified.reused_evidence);
        assert!(replay.evidence.iter().any(|e| Some(&e.payload_sha256)
            == verified.evidence_sha256.as_ref()
            && e.assurance == EvidenceAssurance::IndependentVerification));
        assert_eq!(
            replay
                .records
                .iter()
                .find(|r| r.decision_id == downstream)
                .unwrap()
                .status,
            DecisionExecutionStatus::Executed
        );
        let node = replay
            .executed_plan
            .decisions
            .iter()
            .find(|d| d.id == downstream)
            .unwrap();
        assert!(node.dependencies.contains(replacement));
        assert!(!node.dependencies.contains(&id));
        assert!(!replay.summary.verification_complete);
        assert_eq!(fs::read(target.join("Cargo.toml")).unwrap(), manifest_bytes);
        assert_eq!(
            fs::read(target.join("tests/contract.rs")).unwrap(),
            contract
        );
        let proof: serde_json::Value = serde_json::from_slice(
            &fs::read(root.join("output/composer-upstream-crate-evidence.json")).unwrap(),
        )
        .unwrap();
        assert!(!proof["strict_registry_closure"].is_null());
        assert_eq!(proof["reviewed_archive_verified"], true);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod polyglot_repair_tests {
    use super::*;
    use composer_integration::{
        PolyglotComponent, PolyglotContractCase, PolyglotOptions, PolyglotPipelineCase,
    };
    use composer_intelligence::SourceLanguage;
    use serde_json::json;
    use std::path::{Path, PathBuf};

    fn options(root: &Path) -> PolyglotOptions {
        let component =
            |name: &str, language, entrypoint: &str, input: i32, expected: i32| PolyglotComponent {
                capsule_root: root.join(name),
                language,
                entrypoint: PathBuf::from(entrypoint),
                runtime_image_id: format!("sha256:{}", "a".repeat(64)),
                contract_cases: vec![PolyglotContractCase {
                    input: json!({"value":input}),
                    expected_output: json!({"value":expected}),
                }],
            };
        PolyglotOptions {
            components: vec![
                component("bad", SourceLanguage::Python, "main.py", 4, 8),
                component("node", SourceLanguage::JavaScript, "main.js", 8, 9),
            ],
            pipeline_cases: vec![PolyglotPipelineCase {
                input: json!({"value":4}),
                expected_output: json!({"value":9}),
            }],
            target_root: root.join("target"),
            output_root: root.join("output"),
            license_reviewed: true,
        }
    }

    #[test]
    fn reviewed_polyglot_repair_preserves_every_contract_and_boundary() {
        let a = options(Path::new("fixture"));
        let primary = DecisionBinding::VerifyPolyglot { options: a.clone() };
        let mut good = a.clone();
        good.components[0].capsule_root = PathBuf::from("reviewed-alternative");
        let replacement = DecisionBinding::VerifyPolyglot {
            options: good.clone(),
        };
        assert!(polyglot_repair_compatible(&primary, &replacement).unwrap());
        assert!(!polyglot_repair_compatible(&primary, &primary).unwrap());
        for changed in 0..7 {
            let mut b = good.clone();
            match changed {
                0 => b.pipeline_cases[0].expected_output = json!({"value":10}),
                1 => b.components[0].contract_cases.clear(),
                2 => b.components[0].runtime_image_id = "unreviewed".into(),
                3 => b.output_root.push("different"),
                4 => b.target_root.push("different"),
                5 => b.license_reviewed = false,
                _ => b.components.reverse(),
            }
            assert!(
                !polyglot_repair_compatible(
                    &primary,
                    &DecisionBinding::VerifyPolyglot { options: b }
                )
                .unwrap()
            );
        }
        assert!(retryable_repair_failure(
            &primary,
            &EngineFailure {
                class: composer_core::FailureClass::Contract,
                message: "polyglot behavioral mismatch: independent output differed".into(),
            }
        ));
        for message in [
            "Docker unavailable",
            "capsule hash mismatch",
            "contract JSON exceeds 1 MiB",
            "sandboxed component exceeded 60 seconds",
        ] {
            assert!(!retryable_repair_failure(
                &primary,
                &EngineFailure {
                    class: composer_core::FailureClass::Contract,
                    message: message.into(),
                }
            ));
        }
    }

    #[test]
    #[ignore = "requires Docker plus immutable local Python and Node image IDs"]
    fn live_reviewed_polyglot_repair_replays_dependent_decision() {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        use std::fs;
        let root =
            std::env::temp_dir().join(format!("composer-polyglot-repair-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut primary = options(&root);
        fs::create_dir(&primary.target_root).unwrap();
        fs::write(primary.target_root.join("README.md"), "original target").unwrap();

        let capsule = |name: &str, file: &str, source: &str, symbol: &str, capability: &str| {
            let src = root.join(format!("{name}-source"));
            fs::create_dir(&src).unwrap();
            fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
            fs::write(src.join(file), source).unwrap();
            let graph = analyze_repository(&src).unwrap();
            let seed = graph.symbols.iter().find(|s| s.name == symbol).unwrap();
            let out = root.join(name);
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: capability.into(),
                    description: "Reviewed local test implementation".into(),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: out.clone(),
                },
            )
            .unwrap();
            out
        };
        let python = |multiplier: i32| {
            format!(
                "import json\nimport sys\n\ndef double(value):\n    return value * {multiplier}\n\nif __name__ == '__main__':\n    request = json.load(sys.stdin)\n    print(json.dumps({{'value': double(request['value'])}}))\n"
            )
        };
        primary.components[0].capsule_root =
            capsule("bad", "main.py", &python(3), "double", "python-double");
        primary.components[1].capsule_root = capsule(
            "node",
            "main.js",
            "const fs = require('fs');\nfunction increment(value) { return value + 1; }\nconst request = JSON.parse(fs.readFileSync(0, 'utf8'));\nprocess.stdout.write(JSON.stringify({value: increment(request.value)}));\n",
            "increment",
            "node-increment",
        );
        primary.components[0].runtime_image_id = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        primary.components[1].runtime_image_id = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        let mut fixed = primary.clone();
        fixed.components[0].capsule_root =
            capsule("good", "main.py", &python(2), "double", "python-double");

        let mut plan = composer_core::compile_architecture("build a local task app").unwrap();
        let decision = plan
            .decisions
            .iter_mut()
            .find(|d| d.id == "product-contract-boundary")
            .unwrap();
        decision.category = DecisionCategory::Verification;
        let id = decision.id.clone();
        let downstream = plan
            .decisions
            .iter()
            .find(|d| {
                d.dependencies == vec![id.clone()]
                    && crate::EngineKind::AnalyzeRepository.supports_category(d.category)
            })
            .unwrap()
            .id
            .clone();
        let rule = |id: String, binding| BindingRule {
            selector: crate::BindingSelector {
                decision_id: Some(id),
                subsystem: None,
                category: None,
            },
            binding,
        };
        let manifest = BindingManifest {
            schema_version: 1,
            rules: vec![
                rule(
                    id.clone(),
                    DecisionBinding::VerifyPolyglot {
                        options: primary.clone(),
                    },
                ),
                rule(
                    downstream.clone(),
                    DecisionBinding::AnalyzeRepository {
                        repository: primary.output_root.clone(),
                    },
                ),
            ],
        };
        let alternative = DecisionBinding::VerifyPolyglot { options: fixed };
        let alternatives = BTreeMap::from([(id.clone(), vec![alternative.clone()])]);
        let catalog = vec![crate::BindingCandidate {
            id: "reviewed-capsule".into(),
            decision_id: id.clone(),
            description: "reviewed replacement".into(),
            binding: alternative,
        }];
        assert_eq!(
            crate::assisted::approved_repairs(&manifest, &catalog).unwrap()[&id].len(),
            1
        );
        let result = execute_architecture_with_repair(
            &plan,
            &manifest,
            &alternatives,
            &SchedulerOptions::default(),
        )
        .unwrap();
        assert_eq!(result.repair_attempts.len(), 1);
        assert_eq!(result.summary.engine_executions, 3);
        assert_eq!(
            result
                .records
                .iter()
                .find(|r| r.decision_id == id)
                .unwrap()
                .status,
            DecisionExecutionStatus::Verified
        );
        assert_eq!(
            result
                .records
                .iter()
                .find(|r| r.decision_id == downstream)
                .unwrap()
                .status,
            DecisionExecutionStatus::Executed
        );
        assert!(!result.summary.verification_complete);
        assert_eq!(
            fs::read_to_string(primary.target_root.join("README.md")).unwrap(),
            "original target"
        );
        assert!(primary.output_root.join(".composer/polyglot").is_dir());
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod source_repair_tests {
    use super::*;
    fn binding(query: &str, excluded: Vec<String>) -> DecisionBinding {
        DecisionBinding::DiscoverPublicGit {
            query: query.into(),
            limit: 3,
            exclude_owners: excluded,
            registry_absent_only: false,
        }
    }
    fn fixture() -> (ArchitecturePlan, BindingManifest, String) {
        let plan = composer_core::compile_architecture("build a local task app").unwrap();
        let id = "product-contract-boundary".to_owned();
        let manifest = BindingManifest {
            schema_version: 1,
            rules: vec![BindingRule {
                selector: crate::BindingSelector {
                    decision_id: Some(id.clone()),
                    subsystem: None,
                    category: None,
                },
                binding: binding("composer nonexistent zq8f9k2", vec![]),
            }],
        };
        (plan, manifest, id)
    }
    #[test]
    fn reviewed_source_repair_preserves_scope_and_only_retries_empty_search() {
        let (plan, manifest, id) = fixture();
        let valid = BTreeMap::from([(id.clone(), vec![binding("strsim", vec![])])]);
        assert!(validate_repair_alternatives(&plan, &manifest, &valid).is_ok());
        for bad in [
            binding("strsim", vec!["changed".into()]),
            binding("is:private", vec![]),
            binding("composer nonexistent zq8f9k2", vec![]),
        ] {
            assert!(
                validate_repair_alternatives(
                    &plan,
                    &manifest,
                    &BTreeMap::from([(id.clone(), vec![bad])])
                )
                .is_err()
            );
        }
        let primary = &manifest.rules[0].binding;
        assert!(retryable_repair_failure(
            primary,
            &EngineFailure {
                class: composer_core::FailureClass::Dependency,
                message: "public Git discovery returned zero candidates".into()
            }
        ));
        assert!(!retryable_repair_failure(
            primary,
            &EngineFailure {
                class: composer_core::FailureClass::Dependency,
                message: "authentication failed".into()
            }
        ));
        let catalog = vec![
            crate::BindingCandidate {
                id: "good".into(),
                decision_id: id.clone(),
                description: "reviewed".into(),
                binding: binding("strsim", vec![]),
            },
            crate::BindingCandidate {
                id: "bad".into(),
                decision_id: id.clone(),
                description: "not same scope".into(),
                binding: binding("strsim", vec!["changed".into()]),
            },
        ];
        let approved = crate::assisted::approved_repairs(&manifest, &catalog).unwrap();
        assert_eq!(approved[&id].len(), 1);
    }
    #[test]
    fn derived_discovery_repairs_preserve_scope_and_reviewed_priority() {
        let (plan, mut manifest, id) = fixture();
        manifest.rules[0].binding = DecisionBinding::DiscoverPublicGit {
            query: "strsim nonexistent qualifier".into(),
            limit: 2,
            exclude_owners: vec!["excluded".into()],
            registry_absent_only: true,
        };
        let generated = derive_discovery_repairs(&plan, &manifest, &BTreeMap::new()).unwrap();
        assert_eq!(generated[&id].len(), 3);
        for candidate in &generated[&id] {
            let DecisionBinding::DiscoverPublicGit {
                query,
                limit,
                exclude_owners,
                registry_absent_only,
            } = candidate
            else {
                panic!("wrong engine")
            };
            assert!(
                ["strsim nonexistent", "strsim", "nonexistent qualifier"].contains(&query.as_str())
            );
            assert_eq!(*limit, 2);
            assert_eq!(exclude_owners, &["excluded"]);
            assert!(*registry_absent_only);
        }
        let explicit = BTreeMap::from([(
            id.clone(),
            vec![DecisionBinding::DiscoverPublicGit {
                query: "similarity".into(),
                limit: 2,
                exclude_owners: vec!["excluded".into()],
                registry_absent_only: true,
            }],
        )]);
        let kept = derive_discovery_repairs(&plan, &manifest, &explicit).unwrap();
        assert_eq!(
            serde_json::to_value(kept).unwrap(),
            serde_json::to_value(explicit).unwrap()
        );
    }
    #[test]
    #[ignore = "requires authenticated GitHub CLI and network"]
    fn live_generated_source_repair() {
        let (plan, mut manifest, id) = fixture();
        manifest.rules[0].binding = binding("strsim zq8f9k2nonexistent", vec![]);
        let alternatives = derive_discovery_repairs(&plan, &manifest, &BTreeMap::new()).unwrap();
        let outcome = execute_architecture_with_repair(
            &plan,
            &manifest,
            &alternatives,
            &SchedulerOptions::default(),
        )
        .unwrap();
        let record = outcome
            .records
            .iter()
            .find(|r| r.decision_id == id)
            .unwrap();
        assert_eq!(
            record.status,
            DecisionExecutionStatus::Executed,
            "{:?}",
            record.failure
        );
        assert_eq!(outcome.repair_attempts.len(), 1);
        assert!(!outcome.summary.verification_complete);
        println!("generated discovery fallback succeeded; no implementation verification claimed");
    }
    #[test]
    #[ignore = "requires authenticated GitHub CLI and network"]
    fn live_empty_public_search_recovers_to_reviewed_query() {
        let (plan, manifest, id) = fixture();
        let alternative = BTreeMap::from([(id.clone(), vec![binding("strsim", vec![])])]);
        let result = execute_architecture_with_repair(
            &plan,
            &manifest,
            &alternative,
            &SchedulerOptions::default(),
        )
        .unwrap();
        let record = result.records.iter().find(|r| r.decision_id == id).unwrap();
        assert_eq!(
            record.status,
            DecisionExecutionStatus::Executed,
            "{:?}",
            record.failure
        );
        assert_eq!(result.repair_attempts.len(), 1);
        assert!(!result.summary.verification_complete);
        println!(
            "live source repair produced evidence after {} engine executions",
            result.summary.engine_executions
        );
    }
}

pub fn binding_requests(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
) -> Result<Vec<BindingRequest>, OrchestrationError> {
    plan.validate()
        .map_err(|error| OrchestrationError::Architecture(error.to_string()))?;
    validate_manifest(plan, manifest)?;

    let mut requests = Vec::new();
    for decision in &plan.decisions {
        if resolve_binding(decision, manifest)?.is_none()
            && !matches!(
                decision.status,
                DecisionStatus::Failed | DecisionStatus::Superseded
            )
        {
            requests.push(BindingRequest {
                decision_id: decision.id.clone(),
                subsystem: decision.subsystem.clone(),
                category: decision.category,
                required_family: route_family(decision.category),
                available_engines: crate::EngineKind::ALL
                    .into_iter()
                    .filter(|engine| {
                        engine.family() == route_family(decision.category)
                            && engine.supports_category(decision.category)
                    })
                    .collect(),
                acceptance_criteria: decision.acceptance_criteria.clone(),
            });
        }
    }
    Ok(requests)
}

#[derive(Debug, Clone, Serialize)]
pub struct BindingRequest {
    pub decision_id: String,
    pub subsystem: String,
    pub category: DecisionCategory,
    pub required_family: EngineFamily,
    pub available_engines: Vec<crate::EngineKind>,
    pub acceptance_criteria: Vec<String>,
}

fn validate_manifest(
    plan: &ArchitecturePlan,
    manifest: &BindingManifest,
) -> Result<(), OrchestrationError> {
    if manifest.schema_version != 1 {
        return Err(OrchestrationError::BindingSchema);
    }
    if manifest.rules.len() > MAX_BINDING_RULES {
        return Err(OrchestrationError::TooManyBindingRules);
    }

    for (index, rule) in manifest.rules.iter().enumerate() {
        if rule.selector.specificity() == 0 {
            return Err(OrchestrationError::EmptySelector { index });
        }
        if rule.binding.family() == EngineFamily::Verifier && rule.selector.decision_id.is_none() {
            return Err(OrchestrationError::VerifierBindingMustBeExact { index });
        }
        let matches = plan
            .decisions
            .iter()
            .filter(|decision| selector_matches(rule, decision))
            .collect::<Vec<_>>();
        if matches.is_empty() {
            return Err(OrchestrationError::SelectorMatchesNothing { index });
        }

        for decision in matches {
            let expected = route_family(decision.category);
            let actual = rule.binding.family();
            if expected != actual {
                return Err(OrchestrationError::WrongEngineFamily {
                    index,
                    decision_id: decision.id.clone(),
                    expected,
                    actual,
                });
            }
            if !rule.binding.supports_category(decision.category) {
                return Err(OrchestrationError::UnsupportedDecisionCategory {
                    index,
                    decision_id: decision.id.clone(),
                    engine: rule.binding.engine_kind(),
                    category: decision.category,
                });
            }
        }
    }

    for decision in &plan.decisions {
        if let Some(DecisionBinding::ContractDrivenRust {
            semantic_compiler_filter: true,
            semantic_model,
            strict_closure,
            license_reviewed,
            discovery_decision_id,
            ..
        }) = resolve_binding(decision, manifest)?
            && (semantic_model.is_none()
                || !strict_closure
                || !license_reviewed
                || discovery_decision_id.is_some())
        {
            return Err(OrchestrationError::InvalidDiscoveryLink(
                decision.id.clone(),
            ));
        }
        if let Some(DecisionBinding::ContractBatchRust {
            discovery_decision_ids,
            registry_cache,
            ..
        }) = resolve_binding(decision, manifest)?
            && !discovery_decision_ids.is_empty()
        {
            let mut unique = std::collections::HashSet::new();
            if !(2..=5).contains(&discovery_decision_ids.len()) {
                return Err(OrchestrationError::InvalidDiscoveryLink(
                    decision.id.clone(),
                ));
            }
            for id in discovery_decision_ids {
                let source = plan.decisions.iter().find(|d| &d.id == id);
                let matching = if let Some(source) = source {
                    matches!(resolve_binding(source, manifest)?, Some(DecisionBinding::DiscoverExternalRust { registry_cache: cache, .. }) if cache == registry_cache)
                } else {
                    false
                };
                if !unique.insert(id) || !matching || !is_ancestor(plan, decision, id) {
                    return Err(OrchestrationError::InvalidDiscoveryLink(
                        decision.id.clone(),
                    ));
                }
            }
        }
        if let Some(DecisionBinding::ContractDrivenRust {
            discovery_decision_id: Some(id),
            query,
            api_kind,
            registry_cache,
            strict_closure,
            semantic_model,
            semantic_reranker,
            semantic_source_context,
            semantic_compiler_filter,
            ..
        }) = resolve_binding(decision, manifest)?
        {
            let source = plan.decisions.iter().find(|d| &d.id == id);
            let matching = if let Some(source) = source {
                matches!(resolve_binding(source, manifest)?,
                    Some(DecisionBinding::DiscoverExternalRust {query: q, api_kind: k, registry_cache: cache, ..})
                    if q == query && k == api_kind && cache == registry_cache)
            } else {
                false
            };
            // A linked source can only be a predecessor in the plan, never an
            // unrelated or future decision. The existing DAG enforces readiness.
            if !matching
                || !is_ancestor(plan, decision, id)
                || !strict_closure
                || semantic_model.is_some()
                || semantic_reranker.is_some()
                || *semantic_source_context
                || *semantic_compiler_filter
            {
                return Err(OrchestrationError::InvalidDiscoveryLink(
                    decision.id.clone(),
                ));
            }
        }
    }
    Ok(())
}

fn is_ancestor(plan: &ArchitecturePlan, decision: &ArchitectureDecision, id: &str) -> bool {
    let by_id = plan
        .decisions
        .iter()
        .map(|d| (d.id.as_str(), d))
        .collect::<HashMap<_, _>>();
    let mut pending = decision
        .dependencies
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let mut visited = std::collections::HashSet::new();
    while let Some(next) = pending.pop() {
        if next == id {
            return true;
        }
        if visited.insert(next)
            && let Some(parent) = by_id.get(next)
        {
            pending.extend(parent.dependencies.iter().map(String::as_str));
        }
    }
    false
}

fn resolve_binding<'a>(
    decision: &ArchitectureDecision,
    manifest: &'a BindingManifest,
) -> Result<Option<&'a DecisionBinding>, OrchestrationError> {
    let mut matches = manifest
        .rules
        .iter()
        .filter(|rule| selector_matches(rule, decision))
        .map(|rule| (rule.selector.specificity(), &rule.binding))
        .collect::<Vec<_>>();
    if matches.is_empty() {
        return Ok(None);
    }
    matches.sort_by_key(|(specificity, _)| std::cmp::Reverse(*specificity));
    let best = matches[0].0;
    let top = matches
        .iter()
        .filter(|(specificity, _)| *specificity == best)
        .collect::<Vec<_>>();
    if top.len() > 1 {
        return Err(OrchestrationError::AmbiguousBinding(decision.id.clone()));
    }
    Ok(Some(top[0].1))
}

fn selector_matches(rule: &BindingRule, decision: &ArchitectureDecision) -> bool {
    rule.selector
        .decision_id
        .as_ref()
        .is_none_or(|value| value == &decision.id)
        && rule
            .selector
            .subsystem
            .as_ref()
            .is_none_or(|value| value == &decision.subsystem)
        && rule
            .selector
            .category
            .is_none_or(|value| value == decision.category)
}

fn initial_records(plan: &ArchitecturePlan) -> Vec<DecisionExecutionRecord> {
    plan.decisions
        .iter()
        .map(|decision| {
            let status = match decision.status {
                DecisionStatus::Failed => DecisionExecutionStatus::Failed,
                DecisionStatus::Superseded => DecisionExecutionStatus::Superseded,
                DecisionStatus::Planned | DecisionStatus::Blocked | DecisionStatus::Verified => {
                    DecisionExecutionStatus::Pending
                }
            };
            DecisionExecutionRecord {
                decision_id: decision.id.clone(),
                subsystem: decision.subsystem.clone(),
                category: decision.category,
                routed_family: route_family(decision.category),
                engine: None,
                status,
                reused_evidence: false,
                evidence_sha256: None,
                failure_class: None,
                failure: None,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DependencyState {
    Waiting,
    Satisfied,
    Failed,
}

fn dependency_state(
    decision: &ArchitectureDecision,
    records: &[DecisionExecutionRecord],
    index_by_id: &HashMap<String, usize>,
) -> DependencyState {
    let mut waiting = false;
    for dependency in &decision.dependencies {
        let record = &records[*index_by_id
            .get(dependency)
            .expect("validated dependency exists")];
        match record.status {
            DecisionExecutionStatus::Executed | DecisionExecutionStatus::Verified => {}
            DecisionExecutionStatus::Failed | DecisionExecutionStatus::Superseded => {
                return DependencyState::Failed;
            }
            DecisionExecutionStatus::Pending
            | DecisionExecutionStatus::AwaitingBinding
            | DecisionExecutionStatus::Blocked => waiting = true,
        }
    }
    if waiting {
        DependencyState::Waiting
    } else {
        DependencyState::Satisfied
    }
}

fn settle_blocked(
    plan: &ArchitecturePlan,
    records: &mut [DecisionExecutionRecord],
    index_by_id: &HashMap<String, usize>,
) {
    let mut changed = true;
    while changed {
        changed = false;
        for decision in &plan.decisions {
            let index = *index_by_id
                .get(&decision.id)
                .expect("validated decision index exists");
            if records[index].status != DecisionExecutionStatus::Pending {
                continue;
            }
            let state = dependency_state(decision, records, index_by_id);
            if state != DependencyState::Satisfied {
                records[index].status = DecisionExecutionStatus::Blocked;
                changed = true;
            }
        }
    }
}

fn apply_execution_statuses(plan: &mut ArchitecturePlan, records: &[DecisionExecutionRecord]) {
    let by_id = records
        .iter()
        .map(|record| (record.decision_id.as_str(), record.status))
        .collect::<HashMap<_, _>>();
    for decision in &mut plan.decisions {
        decision.status = match by_id[decision.id.as_str()] {
            DecisionExecutionStatus::Verified => DecisionStatus::Verified,
            DecisionExecutionStatus::Failed => DecisionStatus::Failed,
            DecisionExecutionStatus::Blocked | DecisionExecutionStatus::AwaitingBinding => {
                DecisionStatus::Blocked
            }
            DecisionExecutionStatus::Superseded => DecisionStatus::Superseded,
            DecisionExecutionStatus::Pending | DecisionExecutionStatus::Executed => {
                DecisionStatus::Planned
            }
        };
    }
}

fn status_for_evidence(evidence: &EngineEvidence) -> DecisionExecutionStatus {
    match evidence.assurance {
        EvidenceAssurance::Execution => DecisionExecutionStatus::Executed,
        EvidenceAssurance::IndependentVerification => DecisionExecutionStatus::Verified,
    }
}

fn summarize(
    records: &[DecisionExecutionRecord],
    engine_executions: usize,
    cached_evidence_reuses: usize,
    budget_exhausted: bool,
) -> ExecutionSummary {
    let count = |status| {
        records
            .iter()
            .filter(|record| record.status == status)
            .count()
    };
    let executed = count(DecisionExecutionStatus::Executed);
    let verified = count(DecisionExecutionStatus::Verified);
    let failed = count(DecisionExecutionStatus::Failed);
    let awaiting_binding = count(DecisionExecutionStatus::AwaitingBinding);
    let blocked = count(DecisionExecutionStatus::Blocked);
    let superseded = count(DecisionExecutionStatus::Superseded);
    let pending = count(DecisionExecutionStatus::Pending);

    let dispatch_complete = failed == 0 && awaiting_binding == 0 && blocked == 0 && pending == 0;
    let verification_complete = dispatch_complete
        && records.iter().all(|record| {
            record.routed_family != EngineFamily::Verifier
                || matches!(
                    record.status,
                    DecisionExecutionStatus::Verified | DecisionExecutionStatus::Superseded
                )
        });

    ExecutionSummary {
        decisions_total: records.len(),
        executed,
        verified,
        failed,
        awaiting_binding,
        blocked,
        superseded,
        pending,
        budget_exhausted,
        engine_executions,
        cached_evidence_reuses,
        dispatch_complete,
        verification_complete,
    }
}

fn digest_json(value: &impl Serialize) -> Result<String, serde_json::Error> {
    let bytes = serde_json::to_vec(value)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use composer_core::compile_architecture;

    use super::*;
    use crate::{BindingSelector, DecisionBinding};

    fn manifest(rules: Vec<BindingRule>) -> BindingManifest {
        BindingManifest {
            schema_version: 1,
            rules,
        }
    }

    fn analyze_rule(decision_id: &str, repository: std::path::PathBuf) -> BindingRule {
        BindingRule {
            selector: BindingSelector {
                decision_id: Some(decision_id.into()),
                subsystem: None,
                category: None,
            },
            binding: DecisionBinding::AnalyzeRepository { repository },
        }
    }

    #[test]
    fn routes_categories_into_source_integration_and_verifier_families() {
        assert_eq!(
            route_family(DecisionCategory::Boundary),
            EngineFamily::Source
        );
        assert_eq!(route_family(DecisionCategory::State), EngineFamily::Source);
        assert_eq!(
            route_family(DecisionCategory::Interface),
            EngineFamily::Integration
        );
        for category in [
            DecisionCategory::FailureRecovery,
            DecisionCategory::Security,
            DecisionCategory::Observability,
            DecisionCategory::Performance,
            DecisionCategory::Verification,
            DecisionCategory::Repair,
        ] {
            assert_eq!(route_family(category), EngineFamily::Verifier);
        }
    }

    #[test]
    fn linked_discovery_requires_a_real_predecessor_and_matching_binding() {
        let plan = compile_architecture("build a local task app").unwrap();
        let source = plan
            .decisions
            .iter()
            .find(|d| d.id == "product-contract-boundary")
            .unwrap();
        let verifier = plan
            .decisions
            .iter()
            .find(|d| {
                crate::EngineKind::ContractDrivenRust.supports_category(d.category)
                    && is_ancestor(&plan, d, &source.id)
            })
            .unwrap();
        let root = std::env::temp_dir();
        let mut rules = vec![BindingRule {
            selector: BindingSelector { decision_id: Some(source.id.clone()), subsystem: None, category: None },
            binding: DecisionBinding::DiscoverExternalRust { query: "jaro".into(), function_name: Some("jaro".into()), api_kind: "scalar".into(), registry_cache: root.clone(), exclude_owners: vec![], max_candidates: 5 },
        }, BindingRule {
            selector: BindingSelector { decision_id: Some(verifier.id.clone()), subsystem: None, category: None },
            binding: serde_json::from_value(serde_json::json!({
                "engine":"contract_driven_rust","discovery_decision_id":source.id,"query":"jaro",
                "inventory":root.join("inventory.json"),"target":root,"output":root.join("new-output"),
                "target_alias":"ported_jaro","contract_test":"tests/contract.rs",
                "registry_cache":root,"license_reviewed":true,"strict_closure":true
            })).unwrap(),
        }];
        assert!(binding_requests(&plan, &manifest(rules.clone())).is_ok());
        assert!(matches!(
            binding_requests(&plan, &manifest(vec![rules[1].clone()])),
            Err(OrchestrationError::InvalidDiscoveryLink(_))
        ));
        if let DecisionBinding::DiscoverExternalRust { query, .. } = &mut rules[0].binding {
            *query = "crc32".into();
        }
        assert!(matches!(
            binding_requests(&plan, &manifest(rules.clone())),
            Err(OrchestrationError::InvalidDiscoveryLink(_))
        ));
        if let DecisionBinding::DiscoverExternalRust { query, .. } = &mut rules[0].binding {
            *query = "jaro".into();
        }
        if let DecisionBinding::ContractDrivenRust { strict_closure, .. } = &mut rules[1].binding {
            *strict_closure = false;
        }
        assert!(matches!(
            binding_requests(&plan, &manifest(rules)),
            Err(OrchestrationError::InvalidDiscoveryLink(_))
        ));
    }

    #[test]
    fn compiler_admission_binding_requires_reviewed_semantic_mode() {
        let plan = compile_architecture("build a local task app").unwrap();
        let verifier = plan
            .decisions
            .iter()
            .find(|d| crate::EngineKind::ContractDrivenRust.supports_category(d.category))
            .unwrap();
        let mut binding = serde_json::json!({
            "engine":"contract_driven_rust","query":"string comparison",
            "inventory":"inventory.json","target":"target","output":"output",
            "target_alias":"ported","contract_test":"tests/contract.rs",
            "registry_cache":"cache","license_reviewed":true,"strict_closure":true,
            "semantic_compiler_filter":true
        });
        let check = |b: serde_json::Value| {
            binding_requests(
                &plan,
                &manifest(vec![BindingRule {
                    selector: BindingSelector {
                        decision_id: Some(verifier.id.clone()),
                        subsystem: None,
                        category: None,
                    },
                    binding: serde_json::from_value(b).unwrap(),
                }]),
            )
        };
        assert!(check(binding.clone()).is_err());
        binding["semantic_model"] = serde_json::json!("local-model");
        assert!(check(binding.clone()).is_ok());
        binding["strict_closure"] = serde_json::json!(false);
        assert!(check(binding.clone()).is_err());
        binding["strict_closure"] = serde_json::json!(true);
        binding["license_reviewed"] = serde_json::json!(false);
        assert!(check(binding).is_err());
    }

    #[test]
    fn scheduled_glue_failure_is_not_verification_and_blocks_dependents() {
        // Isolate a root decision in an otherwise real architecture graph.
        let mut plan = compile_architecture("build a local task app").unwrap();
        let root = plan
            .decisions
            .iter_mut()
            .find(|d| d.id == "product-contract-boundary")
            .unwrap();
        assert!(root.dependencies.is_empty());
        root.category = DecisionCategory::Verification;
        let id = root.id.clone();
        let output =
            std::env::temp_dir().join(format!("composer-unpublished-glue-{}", std::process::id()));
        assert!(!output.exists());
        let binding: DecisionBinding = serde_json::from_value(serde_json::json!({
            "engine": "compose_glue_search",
            "max_attempts": 1,
            "options": {
                "target": std::env::temp_dir(),
                "output": output,
                "registry_cache": std::env::temp_dir(),
                "contract_test": "tests/contract.rs",
                "archive_pins": {},
                "license_reviewed": false,
                "contract": {
                    "function": "combined", "args": ["u64"], "returns": "u64",
                    "apis": [{"name":"identity","args":["u64"],"returns":"u64"}]
                }
            }
        }))
        .unwrap();
        assert_eq!(binding.engine_kind(), crate::EngineKind::ComposeGlueSearch);
        let roundtrip: DecisionBinding =
            serde_json::from_str(&serde_json::to_string(&binding).unwrap()).unwrap();
        let rules = vec![BindingRule {
            selector: BindingSelector {
                decision_id: Some(id.clone()),
                subsystem: None,
                category: None,
            },
            binding: roundtrip,
        }];
        let outcome =
            execute_architecture(&plan, &manifest(rules), &SchedulerOptions::default()).unwrap();
        let record = outcome
            .records
            .iter()
            .find(|r| r.decision_id == id)
            .unwrap();
        assert_eq!(record.engine, Some(crate::EngineKind::ComposeGlueSearch));
        assert_eq!(record.status, DecisionExecutionStatus::Failed);
        assert!(
            record
                .failure
                .as_ref()
                .unwrap()
                .contains("missing license review")
        );
        assert_eq!(outcome.summary.engine_executions, 1);
        assert_eq!(outcome.summary.verified, 0);
        assert!(outcome.summary.blocked > 0);
        assert!(!outcome.summary.verification_complete);
        assert!(outcome.evidence.is_empty());
        assert!(outcome.repair.is_some());
        assert!(!output.exists());
    }

    #[test]
    fn missing_bindings_are_reported_without_fake_success() {
        let plan = compile_architecture("build a local task app").unwrap();
        let outcome =
            execute_architecture(&plan, &manifest(Vec::new()), &SchedulerOptions::default())
                .unwrap();
        assert_eq!(outcome.summary.engine_executions, 0);
        assert!(outcome.summary.awaiting_binding > 0);
        assert!(outcome.summary.blocked > 0);
        assert!(!outcome.summary.dispatch_complete);
        assert!(!outcome.summary.verification_complete);
        assert_eq!(outcome.summary.failed, 0);
    }

    #[test]
    fn rejects_wrong_family_and_ambiguous_bindings() {
        let plan = compile_architecture("build a local task app").unwrap();
        let decision = plan
            .decisions
            .iter()
            .find(|decision| decision.category == DecisionCategory::Interface)
            .unwrap();
        let wrong = manifest(vec![BindingRule {
            selector: BindingSelector {
                decision_id: Some(decision.id.clone()),
                subsystem: None,
                category: None,
            },
            binding: DecisionBinding::AnalyzeRepository {
                repository: std::env::temp_dir(),
            },
        }]);
        assert!(matches!(
            execute_architecture(&plan, &wrong, &SchedulerOptions::default()),
            Err(OrchestrationError::WrongEngineFamily { .. })
        ));

        let source = plan
            .decisions
            .iter()
            .find(|decision| decision.category == DecisionCategory::Boundary)
            .unwrap();
        let ambiguous = manifest(vec![
            analyze_rule(&source.id, std::env::temp_dir()),
            analyze_rule(&source.id, std::env::temp_dir()),
        ]);
        assert!(matches!(
            execute_architecture(&plan, &ambiguous, &SchedulerOptions::default()),
            Err(OrchestrationError::AmbiguousBinding(_))
        ));

        let security = plan
            .decisions
            .iter()
            .find(|decision| decision.category == DecisionCategory::Security)
            .unwrap();
        let fake_security = manifest(vec![BindingRule {
            selector: BindingSelector {
                decision_id: Some(security.id.clone()),
                subsystem: None,
                category: None,
            },
            binding: DecisionBinding::VerifyCapsule {
                capsule_root: std::env::temp_dir(),
            },
        }]);
        assert!(matches!(
            execute_architecture(&plan, &fake_security, &SchedulerOptions::default()),
            Err(OrchestrationError::UnsupportedDecisionCategory { .. })
        ));

        let broad_verifier = manifest(vec![BindingRule {
            selector: BindingSelector {
                decision_id: None,
                subsystem: Some("product-contract".into()),
                category: Some(DecisionCategory::Verification),
            },
            binding: DecisionBinding::VerifyCapsule {
                capsule_root: std::env::temp_dir(),
            },
        }]);
        assert!(matches!(
            execute_architecture(&plan, &broad_verifier, &SchedulerOptions::default()),
            Err(OrchestrationError::VerifierBindingMustBeExact { .. })
        ));
    }

    #[test]
    fn a_real_source_engine_executes_and_cached_evidence_is_reused() {
        let root = std::env::temp_dir().join(format!(
            "composer-orchestration-source-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("main.py"), "def value():\n    return 1\n").unwrap();

        let plan = compile_architecture("build a local task app").unwrap();
        let first = plan
            .decisions
            .iter()
            .find(|decision| decision.id == "product-contract-boundary")
            .unwrap();
        let second = plan
            .decisions
            .iter()
            .find(|decision| decision.id == "architecture-boundaries-boundary")
            .unwrap();

        let rules = vec![
            analyze_rule(&first.id, root.clone()),
            analyze_rule(&second.id, root.clone()),
        ];
        let outcome =
            execute_architecture(&plan, &manifest(rules), &SchedulerOptions::default()).unwrap();

        assert_eq!(outcome.summary.engine_executions, 1);
        assert_eq!(outcome.summary.cached_evidence_reuses, 1);
        let first_record = outcome
            .records
            .iter()
            .find(|record| record.decision_id == first.id)
            .unwrap();
        assert_eq!(first_record.status, DecisionExecutionStatus::Executed);
        let second_record = outcome
            .records
            .iter()
            .find(|record| record.decision_id == second.id)
            .unwrap();
        assert_eq!(second_record.status, DecisionExecutionStatus::Executed);
        assert!(second_record.reused_evidence);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn budget_exhaustion_retains_real_evidence_and_pending_decisions() {
        let root = std::env::temp_dir().join(format!(
            "composer-orchestration-budget-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let first_root = root.join("first");
        let second_root = root.join("second");
        fs::create_dir_all(&first_root).unwrap();
        fs::create_dir_all(&second_root).unwrap();
        fs::write(first_root.join("main.py"), "def value():\n    return 1\n").unwrap();
        fs::write(second_root.join("main.py"), "def value():\n    return 2\n").unwrap();
        let plan = compile_architecture("build a local task app").unwrap();
        let rules = vec![
            analyze_rule("product-contract-boundary", first_root),
            analyze_rule("architecture-boundaries-boundary", second_root),
        ];
        let outcome = execute_architecture(
            &plan,
            &manifest(rules),
            &SchedulerOptions {
                max_engine_executions: 1,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.summary.engine_executions, 1);
        assert_eq!(outcome.summary.executed, 1);
        assert_eq!(outcome.evidence.len(), 1);
        assert!(outcome.summary.budget_exhausted);
        assert!(outcome.summary.pending > 0);
        assert!(!outcome.summary.dispatch_complete);
        assert!(!outcome.summary.verification_complete);
        assert_eq!(outcome.summary.failed, 0);
        assert!(outcome.repair.is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn engine_failure_generates_dependency_aware_repair_without_guessing() {
        let plan = compile_architecture("build a local task app").unwrap();
        let rule = analyze_rule(
            "product-contract-boundary",
            std::env::temp_dir().join("composer-definitely-missing-source-root"),
        );
        let outcome =
            execute_architecture(&plan, &manifest(vec![rule]), &SchedulerOptions::default())
                .unwrap();

        assert_eq!(outcome.summary.failed, 1);
        assert!(outcome.summary.blocked > 0);
        let repair = outcome.repair.expect("auto repair must be generated");
        assert_eq!(repair.actions.len(), 1);
        assert_eq!(
            repair.actions[0].failed_decision_id,
            "product-contract-boundary"
        );
        assert!(!repair.actions[0].impacted_decision_ids.is_empty());
    }

    #[test]
    fn browser_plan_exposes_missing_binding_requests_for_all_unbound_decisions() {
        let plan = compile_architecture("build a browser with an autonomous agent").unwrap();
        let requests = binding_requests(&plan, &manifest(Vec::new())).unwrap();
        assert_eq!(requests.len(), plan.decisions.len());
        assert!(requests.iter().any(|request| {
            request.decision_id == "browser-engine-boundary"
                && request.required_family == EngineFamily::Source
        }));
        assert!(requests.iter().any(|request| {
            request.decision_id == "agent-planner-contract"
                && request.required_family == EngineFamily::Integration
        }));
        assert!(requests.iter().any(|request| {
            request.decision_id == "agent-acceptance-acceptance"
                && request.required_family == EngineFamily::Verifier
                && !request.available_engines.is_empty()
        }));
        assert!(requests.iter().any(|request| {
            request.decision_id == "prompt-injection-defense-security"
                && request.required_family == EngineFamily::Verifier
                && request.available_engines.is_empty()
        }));
    }
}
