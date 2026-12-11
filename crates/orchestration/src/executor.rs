use composer_core::FailureClass;
use composer_integration::{
    ContractBatchOptions, ContractDrivenOptions, ExternalDiscoveryOptions, IntegrationOptions,
    RustWiringOptions, UpstreamRecoveryOptions, VerifiedRustOptions, apply_integration,
    compose_contract_batch, compose_contract_batch_linked, compose_contract_driven,
    compose_contract_from_discovery, compose_verified_polyglot, compose_verified_rust,
    discover_external_rust, discover_public_git, plan_integration, recover_upstream_crate,
    verify_capsule, wire_rust_module,
};
use composer_intelligence::{
    CapsuleOptions, analyze_repository, create_feature_capsule, recommend_feature_seeds,
};
use sha2::{Digest, Sha256};

use crate::{DecisionBinding, EngineEvidence, EngineFamily, EngineKind, EvidenceAssurance};

const MAX_FAILURE_CHARS: usize = 4_000;

#[derive(Debug)]
pub(crate) struct EngineFailure {
    pub class: FailureClass,
    pub message: String,
}

impl EngineFailure {
    fn new(class: FailureClass, error: impl std::fmt::Display) -> Self {
        Self {
            class,
            message: bounded_message(&error.to_string()),
        }
    }
}

pub(crate) fn execute_binding(
    binding: &DecisionBinding,
    discoveries: &[&EngineEvidence],
) -> Result<EngineEvidence, EngineFailure> {
    execute_binding_with_model(binding, discoveries, None)
}

pub(crate) fn execute_binding_with_model(
    binding: &DecisionBinding,
    discoveries: &[&EngineEvidence],
    model: Option<(&dyn crate::CompositionModel, &str)>,
) -> Result<EngineEvidence, EngineFailure> {
    let discovery = discoveries.first().copied();
    let kind = binding.engine_kind();
    let family = binding.family();
    let assurance = binding.assurance();

    let (summary, payload) = match binding {
        DecisionBinding::InspectRepository {
            repository_url,
            workspace,
            revision,
        } => {
            let result = composer_repository::acquire_and_inspect_revision(
                repository_url,
                workspace,
                revision.as_deref(),
            )
            .map_err(|error| EngineFailure::new(FailureClass::Dependency, error))?;
            (
                format!(
                    "inspected {} at commit {}",
                    result.repository_url, result.commit_sha
                ),
                to_value(result, FailureClass::Integration)?,
            )
        }
        DecisionBinding::AnalyzeRepository { repository } => {
            let graph = analyze_repository(repository)
                .map_err(|error| EngineFailure::new(FailureClass::Build, error))?;
            let payload = serde_json::json!({
                "repository_root": graph.repository_root,
                "summary": graph.summary,
                "file_count": graph.files.len(),
                "symbol_count": graph.symbols.len(),
                "import_count": graph.imports.len(),
            });
            (
                format!(
                    "analyzed {} files and {} symbols",
                    payload["file_count"], payload["symbol_count"]
                ),
                payload,
            )
        }
        DecisionBinding::RecommendFeature {
            repository,
            capability_id,
            description,
            limit,
        } => {
            if !(1..=100).contains(limit) {
                return Err(EngineFailure::new(
                    FailureClass::Integration,
                    "recommendation limit must be 1-100",
                ));
            }
            let graph = analyze_repository(repository)
                .map_err(|error| EngineFailure::new(FailureClass::Build, error))?;
            let candidates = recommend_feature_seeds(&graph, capability_id, description, *limit);
            require_candidates(candidates.len(), "feature recommendation")?;
            (
                format!("ranked {} feature seed candidates", candidates.len()),
                to_value(candidates, FailureClass::Integration)?,
            )
        }
        DecisionBinding::BuildCapsule {
            repository,
            capability_id,
            description,
            seed_symbol_ids,
            output_dir,
        } => {
            if seed_symbol_ids.is_empty() || seed_symbol_ids.len() > 64 {
                return Err(EngineFailure::new(
                    FailureClass::Integration,
                    "capsule build requires 1-64 seed symbols",
                ));
            }
            let graph = analyze_repository(repository)
                .map_err(|error| EngineFailure::new(FailureClass::Build, error))?;
            let result = create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: capability_id.clone(),
                    description: description.clone(),
                    seed_symbol_ids: seed_symbol_ids.clone(),
                    output_dir: output_dir.clone(),
                },
            )
            .map_err(|error| EngineFailure::new(FailureClass::Integration, error))?;
            (
                format!(
                    "created verified-input capsule {}",
                    result.manifest.capsule_id
                ),
                to_value(result, FailureClass::Integration)?,
            )
        }
        DecisionBinding::DiscoverExternalRust {
            query,
            function_name,
            api_kind,
            registry_cache,
            exclude_owners,
            max_candidates,
        } => {
            let result = discover_external_rust(&ExternalDiscoveryOptions {
                query: query.clone(),
                function_name: function_name.clone(),
                api_kind: api_kind.clone(),
                exclude_owners: exclude_owners.clone(),
                registry_cache: registry_cache.clone(),
                max_candidates: *max_candidates,
            })
            .map_err(|error| EngineFailure::new(FailureClass::Dependency, error))?;
            require_candidates(result.candidates.len(), "external Rust discovery")?;
            (
                format!(
                    "discovered {} external Rust candidates",
                    result.candidates.len()
                ),
                to_value(result, FailureClass::Dependency)?,
            )
        }
        DecisionBinding::DiscoverPublicGit {
            query,
            limit,
            exclude_owners,
            registry_absent_only,
        } => {
            let result = discover_public_git(query, *limit, exclude_owners, *registry_absent_only)
                .map_err(|error| EngineFailure::new(FailureClass::Dependency, error))?;
            require_candidates(result.candidates.len(), "public Git discovery")?;
            (
                format!(
                    "discovered {} public Git candidates",
                    result.candidates.len()
                ),
                to_value(result, FailureClass::Dependency)?,
            )
        }
        DecisionBinding::VerifyCapsule { capsule_root } => {
            let result = verify_capsule(capsule_root)
                .map_err(|error| EngineFailure::new(FailureClass::Contract, error))?;
            (
                format!(
                    "verified capsule {} with {} files",
                    result.verification.capsule_id, result.verification.verified_files
                ),
                to_value(result.verification, FailureClass::Contract)?,
            )
        }
        DecisionBinding::PlanCompatibility {
            capsule_root,
            target_root,
        } => {
            let result = plan_integration(capsule_root, target_root)
                .map_err(|error| EngineFailure::new(FailureClass::Contract, error))?;
            (
                format!(
                    "planned {:?} compatibility using {:?}",
                    result.level, result.strategy
                ),
                to_value(result, FailureClass::Contract)?,
            )
        }
        DecisionBinding::ResolveNativeDependencies {
            ecosystem,
            requirements,
            cache,
            reviewed_local_cache,
        } => {
            let report = composer_integration::resolve_native_dependencies(
                ecosystem,
                requirements,
                cache,
                *reviewed_local_cache,
            )
            .map_err(|error| EngineFailure::new(FailureClass::Dependency, error))?;
            (
                format!(
                    "resolved native {} dependency metadata (not behavioral verification)",
                    ecosystem
                ),
                report,
            )
        }
        DecisionBinding::StageIntegration {
            capsule_root,
            target_root,
            destination,
        } => {
            let result = apply_integration(&IntegrationOptions {
                capsule_root: capsule_root.clone(),
                target_root: target_root.clone(),
                destination: destination.clone(),
            })
            .map_err(|error| EngineFailure::new(FailureClass::Integration, error))?;
            (
                format!(
                    "staged {} capsule files at {}",
                    result.copied_capsule_files,
                    result.destination.display()
                ),
                to_value(result, FailureClass::Integration)?,
            )
        }
        DecisionBinding::WireRust {
            capsule_root,
            target_root,
            license_reviewed,
        } => {
            let result = wire_rust_module(&RustWiringOptions {
                capsule_root: capsule_root.clone(),
                target_root: target_root.clone(),
                license_reviewed: *license_reviewed,
            })
            .map_err(|error| EngineFailure::new(FailureClass::Integration, error))?;
            (
                format!("wired Rust module {}", result.module_name),
                to_value(result, FailureClass::Integration)?,
            )
        }
        DecisionBinding::VerifyRust {
            capsule_root,
            target_root,
            output_root,
            license_reviewed,
            registry_cache,
            api_aliases,
            api_signatures,
            reviewed_api_rule,
            contract_test,
        } => {
            let result = compose_verified_rust(&VerifiedRustOptions {
                capsule_root: capsule_root.clone(),
                target_root: target_root.clone(),
                output_root: output_root.clone(),
                license_reviewed: *license_reviewed,
                registry_cache: registry_cache.clone(),
                api_aliases: api_aliases.clone(),
                api_signatures: api_signatures.clone(),
                reviewed_api_rule: reviewed_api_rule.clone(),
                contract_test: contract_test.clone(),
            })
            .map_err(|error| EngineFailure::new(FailureClass::Test, error))?;
            if !result.isolated_tests_passed || !result.offline_lockfile_resolved {
                return Err(EngineFailure::new(
                    FailureClass::Test,
                    "verified Rust engine returned success without test/lockfile proof",
                ));
            }
            (
                format!(
                    "verified Rust output {} with isolated tests",
                    result.output_root.display()
                ),
                to_value(result, FailureClass::Test)?,
            )
        }
        DecisionBinding::ComposeGlueSearch {
            options,
            max_attempts,
        } => {
            let result = match model {
                Some((model, requirement)) => {
                    crate::glue::compose_glue_bounded(model, requirement, options, *max_attempts)
                }
                None => crate::compose_glue_search(options, *max_attempts),
            }
            .map_err(|error| EngineFailure::new(FailureClass::Contract, error))?;
            if result["completed"] != true || result["verification"]["completed"] != true {
                return Err(EngineFailure::new(
                    FailureClass::Contract,
                    "typed glue search returned no independent verification proof",
                ));
            }
            (
                "verified typed glue with the existing isolated contract engine".into(),
                result,
            )
        }
        DecisionBinding::VerifyPolyglotWithDependencies {
            options,
            dependency_requests,
        } => {
            if dependency_requests.is_empty() {
                return Err(EngineFailure::new(
                    FailureClass::Dependency,
                    "dependency-aware verification requires an explicit dependency request",
                ));
            }
            let result = composer_integration::compose_verified_polyglot_with_dependencies(
                options,
                dependency_requests,
            )
            .map_err(|error| {
                let class = if matches!(
                    error,
                    composer_integration::PolyglotError::OutputMismatch { .. }
                ) {
                    FailureClass::Contract
                } else {
                    FailureClass::Dependency
                };
                EngineFailure::new(class, error)
            })?;
            (
                format!(
                    "verified {} dependency-aware cross-language pipeline contracts",
                    result.pipeline_cases_passed
                ),
                to_value(result, FailureClass::Contract)?,
            )
        }
        DecisionBinding::VerifyPolyglot { options } => {
            let result = compose_verified_polyglot(options).map_err(|error| {
                // Only a verifier-observed mismatch permits a reviewed repair.
                if matches!(
                    error,
                    composer_integration::PolyglotError::OutputMismatch { .. }
                ) {
                    EngineFailure::new(
                        FailureClass::Contract,
                        format!("polyglot behavioral mismatch: {error}"),
                    )
                } else {
                    EngineFailure::new(FailureClass::Contract, error)
                }
            })?;
            if result.pipeline_cases_passed == 0 {
                return Err(EngineFailure::new(
                    FailureClass::Contract,
                    "polyglot verifier returned no passing pipeline contracts",
                ));
            }
            (
                format!(
                    "verified {} polyglot components across {} pipeline cases",
                    result.components.len(),
                    result.pipeline_cases_passed
                ),
                to_value(result, FailureClass::Contract)?,
            )
        }
        DecisionBinding::ContractDrivenRust {
            discovery_decision_id,
            query,
            inventory,
            target,
            output,
            target_alias,
            target_signature,
            contract_test,
            registry_cache,
            excluded_owners,
            api_kind,
            disable_default_features,
            license_reviewed,
            strict_closure,
            compiler_pool,
            semantic_model,
            semantic_reranker,
            semantic_source_context,
            semantic_compiler_filter,
            target_member,
            strict_git_cache,
        } => {
            let options = ContractDrivenOptions {
                query: query.clone(),
                inventory: inventory.clone(),
                target: target.clone(),
                output: output.clone(),
                target_alias: target_alias.clone(),
                target_signature: target_signature.clone(),
                contract_test: contract_test.clone(),
                registry_cache: registry_cache.clone(),
                excluded_owners: excluded_owners.clone(),
                api_kind: api_kind.clone(),
                disable_default_features: *disable_default_features,
                license_reviewed: *license_reviewed,
                strict_closure: *strict_closure,
                compiler_pool: *compiler_pool,
                semantic_model: semantic_model.clone(),
                semantic_reranker: semantic_reranker.clone(),
                semantic_source_context: *semantic_source_context,
                semantic_compiler_filter: *semantic_compiler_filter,
                target_member: target_member.clone(),
                strict_git_cache: strict_git_cache.clone(),
            };
            let result = if discovery_decision_id.is_some() {
                let evidence = discovery.ok_or_else(|| {
                    EngineFailure::new(
                        FailureClass::Dependency,
                        "linked discovery evidence missing",
                    )
                })?;
                let prior = serde_json::from_value(evidence.payload.clone())
                    .map_err(|error| EngineFailure::new(FailureClass::Dependency, error))?;
                compose_contract_from_discovery(&options, &prior)
            } else {
                compose_contract_driven(&options)
            }
            .map_err(|error| EngineFailure::new(FailureClass::Contract, error))?;
            if !result.completed
                || !result
                    .integration
                    .as_ref()
                    .is_some_and(|r| r.tests_passed && r.original_target_unchanged)
            {
                return Err(EngineFailure::new(
                    FailureClass::Contract,
                    format!(
                        "no reviewed candidate passed the independent contract: {}",
                        result
                            .integration
                            .as_ref()
                            .map(|r| serde_json::to_string(&r.attempts).unwrap_or_default())
                            .unwrap_or_default()
                    ),
                ));
            }
            let mut payload = to_value(result, FailureClass::Contract)?;
            if let (Some(id), Some(source)) = (discovery_decision_id, discovery) {
                payload["linked_discovery"] = serde_json::json!({
                    "decision_id": id,
                    "payload_sha256": source.payload_sha256,
                });
            }
            ("contract-driven Rust integration completed".into(), payload)
        }
        DecisionBinding::ContractBatchRust {
            discovery_decision_ids,
            target,
            output,
            plan,
            inventory,
            registry_cache,
            excluded_owners,
            license_reviewed,
            target_member,
            git_cache,
            semantic_model,
            semantic_reranker,
            semantic_source_context,
            reviewed_stage_candidates,
        } => {
            let options = ContractBatchOptions {
                target: target.clone(),
                output: output.clone(),
                plan: plan.clone(),
                inventory: inventory.clone(),
                registry_cache: registry_cache.clone(),
                excluded_owners: excluded_owners.clone(),
                license_reviewed: *license_reviewed,
                target_member: target_member.clone(),
                git_cache: git_cache.clone(),
                semantic_model: semantic_model.clone(),
                semantic_reranker: semantic_reranker.clone(),
                semantic_source_context: *semantic_source_context,
                reviewed_stage_candidates: reviewed_stage_candidates.clone(),
            };
            let mut result = if discovery_decision_ids.is_empty() {
                compose_contract_batch(&options)
            } else {
                if discovery_decision_ids.len() != discoveries.len() {
                    return Err(EngineFailure::new(
                        FailureClass::Dependency,
                        "missing linked batch discovery evidence",
                    ));
                }
                let prior = discoveries
                    .iter()
                    .map(|e| serde_json::from_value(e.payload.clone()))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| EngineFailure::new(FailureClass::Dependency, error))?;
                compose_contract_batch_linked(&options, prior)
            }
            .map_err(|error| {
                if matches!(
                    error,
                    composer_integration::VerifiedRustError::ReviewedBatchExhausted { .. }
                ) {
                    EngineFailure::new(
                        FailureClass::Contract,
                        format!("reviewed batch pool exhausted: {error}"),
                    )
                } else {
                    EngineFailure::new(FailureClass::Contract, error)
                }
            })?;
            if result["completed"] != true
                || result["integrations_verified"].as_u64().unwrap_or(0) < 2
            {
                return Err(EngineFailure::new(
                    FailureClass::Contract,
                    "batch missing verification proof",
                ));
            }
            if !discovery_decision_ids.is_empty() {
                result["linked_discoveries"] = serde_json::json!(discovery_decision_ids.iter().zip(discoveries).map(|(id,e)|
                    serde_json::json!({"decision_id":id,"payload_sha256":e.payload_sha256})).collect::<Vec<_>>());
            }
            ("contract batch verified and published".into(), result)
        }
        DecisionBinding::RecoverUpstreamRust {
            target_root,
            output_root,
            target_alias,
            contract_test,
            registry_cache,
            candidates,
            reviewed_archive_pins,
            strict_closure,
            target_member,
            strict_git_cache,
            strict_git_pins,
            disable_default_features,
            macro_contract,
            target_signature,
            license_reviewed,
        } => {
            let result = recover_upstream_crate(&UpstreamRecoveryOptions {
                target_root: target_root.clone(),
                output_root: output_root.clone(),
                target_alias: target_alias.clone(),
                contract_test: contract_test.clone(),
                registry_cache: registry_cache.clone(),
                candidates: candidates.clone(),
                reviewed_archive_pins: reviewed_archive_pins.clone(),
                strict_closure: *strict_closure,
                target_member: target_member.clone(),
                strict_git_cache: strict_git_cache.clone(),
                strict_git_pins: strict_git_pins.clone(),
                disable_default_features: *disable_default_features,
                macro_contract: *macro_contract,
                target_signature: target_signature.clone(),
                license_reviewed: *license_reviewed,
            })
            .map_err(|error| EngineFailure::new(FailureClass::Integration, error))?;
            if result.behavioral_pool_exhausted() {
                return Err(EngineFailure::new(
                    FailureClass::Contract,
                    "reviewed upstream behavioral pool exhausted",
                ));
            }
            if !result.completed || !result.tests_passed || !result.original_target_unchanged {
                return Err(EngineFailure::new(
                    FailureClass::Integration,
                    "upstream recovery did not produce independently verified unchanged-target success",
                ));
            }
            (
                format!(
                    "recovered using {} {}",
                    result.selected_package.as_deref().unwrap_or("unknown"),
                    result.selected_version.as_deref().unwrap_or("unknown")
                ),
                to_value(result, FailureClass::Integration)?,
            )
        }
    };

    evidence(kind, family, assurance, summary, payload)
}

fn evidence(
    engine: EngineKind,
    family: EngineFamily,
    assurance: EvidenceAssurance,
    summary: String,
    payload: serde_json::Value,
) -> Result<EngineEvidence, EngineFailure> {
    let bytes = serde_json::to_vec(&payload)
        .map_err(|error| EngineFailure::new(FailureClass::Integration, error))?;
    let payload_sha256 = format!("{:x}", Sha256::digest(&bytes));
    Ok(EngineEvidence {
        engine,
        family,
        assurance,
        summary,
        payload_sha256,
        payload,
    })
}

fn to_value(
    value: impl serde::Serialize,
    class: FailureClass,
) -> Result<serde_json::Value, EngineFailure> {
    serde_json::to_value(value).map_err(|error| EngineFailure::new(class, error))
}

fn bounded_message(value: &str) -> String {
    value.chars().take(MAX_FAILURE_CHARS).collect()
}

fn require_candidates(count: usize, operation: &str) -> Result<(), EngineFailure> {
    if count == 0 {
        return Err(EngineFailure::new(
            FailureClass::Dependency,
            format!("{operation} returned zero candidates"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod candidate_tests {
    use super::*;
    #[test]
    fn empty_discovery_is_a_failure_not_completion() {
        let err = require_candidates(0, "external Rust discovery").unwrap_err();
        assert_eq!(err.class, FailureClass::Dependency);
        assert!(err.message.contains("zero candidates"));
        assert!(require_candidates(1, "external Rust discovery").is_ok());
    }
}

#[cfg(test)]
mod native_resolution_binding_tests {
    use super::*;

    #[test]
    fn resolution_binding_is_execution_only_and_rejects_unreviewed_cache() {
        for (ecosystem, constraint) in [("python", "==1.0.0"), ("cargo", "=1.0.0")] {
            let binding: DecisionBinding = serde_json::from_value(serde_json::json!({
                "engine": "resolve_native_dependencies",
                "ecosystem": ecosystem,
                "requirements": {"sample": constraint},
                "cache": "unreviewed",
                "reviewed_local_cache": false
            }))
            .unwrap();
            assert_eq!(binding.engine_kind(), EngineKind::ResolveNativeDependencies);
            assert_eq!(binding.family(), EngineFamily::Integration);
            assert_eq!(binding.assurance(), EvidenceAssurance::Execution);
            assert!(binding.supports_category(composer_core::DecisionCategory::Interface));
            let failure = execute_binding(&binding, &[]).unwrap_err();
            assert!(failure.message.contains("explicit operator review"));
        }
    }
}
