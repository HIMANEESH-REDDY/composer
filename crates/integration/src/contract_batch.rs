//! Transactional publication of a bounded batch of reviewed external APIs.
//! Intermediate outputs are private disposable copies. The final stage runs
//! all original tests and all accumulated target-owned contracts.
use crate::{
    ContractDrivenOptions, ExternalDiscoveryResult, VerifiedRustError, compose_contract_driven,
    compose_contract_from_discovery,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContractBatchStep {
    pub query: String,
    pub target_alias: String,
    pub target_signature: Option<String>,
    pub contract_test: PathBuf,
    pub api_kind: String,
    #[serde(default)]
    pub disable_default_features: bool,
}
#[derive(Debug, Clone)]
pub struct ContractBatchOptions {
    pub target: PathBuf,
    pub output: PathBuf,
    pub plan: PathBuf,
    pub inventory: PathBuf,
    pub registry_cache: PathBuf,
    pub excluded_owners: Vec<String>,
    pub license_reviewed: bool,
    pub target_member: Option<String>,
    pub git_cache: Option<PathBuf>,
    pub semantic_model: Option<PathBuf>,
    pub semantic_reranker: Option<PathBuf>,
    pub semantic_source_context: bool,
    pub reviewed_stage_candidates:
        std::collections::BTreeMap<String, Vec<crate::UpstreamRecoveryCandidate>>,
}
fn reject(message: impl Into<String>) -> VerifiedRustError {
    VerifiedRustError::Unsafe(message.into())
}
fn read_plan(path: &Path) -> Result<Vec<ContractBatchStep>, VerifiedRustError> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 32 * 1024 {
        return Err(reject(
            "batch plan must be a regular JSON file under 32 KiB",
        ));
    }
    let steps: Vec<ContractBatchStep> = serde_json::from_slice(&fs::read(path)?)?;
    if !(2..=5).contains(&steps.len()) {
        return Err(reject("batch requires 2-5 independent contracts"));
    }
    let mut aliases = BTreeSet::new();
    let mut tests = BTreeSet::new();
    for step in &steps {
        if !aliases.insert(step.target_alias.to_ascii_lowercase())
            || !tests.insert(step.contract_test.to_string_lossy().to_ascii_lowercase())
        {
            return Err(reject("duplicate batch alias or contract"));
        }
    }
    Ok(steps)
}
pub fn compose_contract_batch(
    options: &ContractBatchOptions,
) -> Result<serde_json::Value, VerifiedRustError> {
    // Windows' default main-thread stack is small. This bounded worker
    // accommodates the existing nested compiler/recovery and JSON paths.
    // It does not increase candidate, dependency, or recursion bounds.
    compose_batch_worker(options, None)
}

/// Consume one current-run discovery result per ordered batch stage.
pub fn compose_contract_batch_linked(
    options: &ContractBatchOptions,
    discoveries: Vec<ExternalDiscoveryResult>,
) -> Result<serde_json::Value, VerifiedRustError> {
    compose_batch_worker(options, Some(discoveries))
}

fn compose_batch_worker(
    options: &ContractBatchOptions,
    discoveries: Option<Vec<ExternalDiscoveryResult>>,
) -> Result<serde_json::Value, VerifiedRustError> {
    let owned = options.clone();
    std::thread::Builder::new()
        .name("composer-contract-batch".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || compose_contract_batch_inner(&owned, discoveries.as_deref()))?
        .join()
        .map_err(|_| reject("batch verification worker panicked"))?
}

fn validate_selection_mode(
    options: &ContractBatchOptions,
    linked: bool,
) -> Result<(), VerifiedRustError> {
    if options.semantic_model.is_none()
        && (options.semantic_reranker.is_some() || options.semantic_source_context)
    {
        return Err(reject(
            "batch semantic reranking and source context require an encoder",
        ));
    }
    if linked && (options.semantic_model.is_some() || !options.reviewed_stage_candidates.is_empty())
    {
        return Err(reject(
            "linked batch cannot replace discovery evidence with independent semantic ranking",
        ));
    }
    Ok(())
}

fn compose_contract_batch_inner(
    options: &ContractBatchOptions,
    discoveries: Option<&[ExternalDiscoveryResult]>,
) -> Result<serde_json::Value, VerifiedRustError> {
    if !options.license_reviewed {
        return Err(VerifiedRustError::ReviewRequired);
    }
    validate_selection_mode(options, discoveries.is_some())?;
    let steps = read_plan(&options.plan)?;
    if options.reviewed_stage_candidates.iter().any(|(i, pool)| {
        !((1..=steps.len()).any(|n| n.to_string() == *i)) || !(1..=5).contains(&pool.len())
    }) {
        return Err(reject("invalid explicit stage pool bounds"));
    }
    if let Some(results) = discoveries
        && (results.len() != steps.len()
            || steps.iter().zip(results).any(|(step, result)| {
                step.query != result.query
                    || step.api_kind != result.api_kind
                    || result.candidates.is_empty()
                    || result.candidates.len() > 5
            }))
    {
        return Err(reject(
            "batch discovery evidence does not match ordered stages",
        ));
    }
    let source = options.target.canonicalize()?;
    if !matches!(
        options.output.components().next_back(),
        Some(Component::Normal(_))
    ) {
        return Err(reject("invalid batch output name"));
    }
    let parent = options
        .output
        .parent()
        .ok_or_else(|| reject("batch output parent required"))?
        .canonicalize()?;
    let output = parent.join(
        options
            .output
            .file_name()
            .ok_or_else(|| reject("batch output name required"))?,
    );
    if output.exists() {
        return Err(VerifiedRustError::OutputExists(output));
    }
    if output.starts_with(&source) || source.starts_with(&output) {
        return Err(reject("batch output overlaps target"));
    }
    let layout =
        crate::strict_workspace::StrictWorkspace::load(&source, options.target_member.as_deref())?;
    let manifest: toml::Value =
        toml::from_str(&fs::read_to_string(layout.target_dir.join("Cargo.toml"))?)
            .map_err(|e| VerifiedRustError::Toml(e.to_string()))?;
    // Do not temporarily suppress explicitly registered test targets. This
    // batch mode supports standalone packages with automatic test discovery.
    if manifest.get("test").is_some()
        || manifest
            .get("package")
            .and_then(|p| p.get("autotests"))
            .and_then(toml::Value::as_bool)
            == Some(false)
    {
        return Err(reject(
            "batch requires auto-discovered integration tests in selected package",
        ));
    }
    let mut contracts = Vec::new();
    for step in &steps {
        crate::reviewed::validate_contract_test_kind(
            &layout.target_dir,
            &step.contract_test,
            &step.target_alias,
            step.api_kind == "macro",
        )?;
        contracts.push(fs::read(layout.target_dir.join(&step.contract_test))?);
    }
    let scratch = parent.join(format!(".composer-contract-batch-{}.tmp", Uuid::new_v4()));
    fs::create_dir(&scratch)?;
    let outcome = (|| {
        let mut current = scratch.join("initial");
        fs::create_dir(&current)?;
        layout.copy(&source, &current)?;
        // Later contracts reference not-yet-integrated exports. Hold their
        // exact reviewed bytes aside in memory, restore each before its stage,
        // and check every byte again before the only publication.
        for step in &steps {
            fs::remove_file(current.join(&layout.relative_dir).join(&step.contract_test))?;
        }
        let mut records = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            fs::write(
                current.join(&layout.relative_dir).join(&step.contract_test),
                &contracts[index],
            )?;
            let next = scratch.join(format!("step-{}", index + 1));
            let stage_options = ContractDrivenOptions {
                query: step.query.clone(),
                inventory: options.inventory.clone(),
                target: current.clone(),
                output: next.clone(),
                target_alias: step.target_alias.clone(),
                target_signature: step.target_signature.clone(),
                contract_test: step.contract_test.clone(),
                registry_cache: options.registry_cache.clone(),
                excluded_owners: options.excluded_owners.clone(),
                api_kind: step.api_kind.clone(),
                disable_default_features: step.disable_default_features,
                license_reviewed: true,
                strict_closure: true,
                compiler_pool: true,
                semantic_model: options.semantic_model.clone(),
                semantic_reranker: options.semantic_reranker.clone(),
                semantic_source_context: options.semantic_source_context,
                semantic_compiler_filter: false,
                target_member: options.target_member.clone(),
                strict_git_cache: options.git_cache.clone(),
            };
            let report = if let Some(pool) = options
                .reviewed_stage_candidates
                .get(&(index + 1).to_string())
            {
                crate::contract_driven::compose_contract_from_reviewed_pool(&stage_options, pool)
            } else {
                match discoveries {
                    Some(results) => {
                        compose_contract_from_discovery(&stage_options, &results[index])
                    }
                    None => compose_contract_driven(&stage_options),
                }
            }?;
            if !report.completed {
                if report
                    .integration
                    .as_ref()
                    .is_some_and(|r| r.behavioral_pool_exhausted())
                    || (report.integration.is_none() && report.reviewed_candidates.is_empty())
                {
                    return Err(VerifiedRustError::ReviewedBatchExhausted {
                        step: index + 1,
                        details: serde_json::to_string(&report.integration)?,
                    });
                }
                return Err(reject(format!(
                    "batch step {} failed; nothing published: {}",
                    index + 1,
                    serde_json::to_string(&report.integration)?
                )));
            }
            let proof: serde_json::Value = serde_json::from_slice(&fs::read(
                next.join("composer-upstream-crate-evidence.json"),
            )?)?;
            if proof["strict_registry_closure"].is_null() {
                return Err(reject("missing strict closure proof"));
            }
            for (prior, bytes) in steps.iter().zip(&contracts).take(index + 1) {
                if fs::read(next.join(&layout.relative_dir).join(&prior.contract_test))? != *bytes {
                    return Err(reject("batch contract bytes changed"));
                }
            }
            records.push(serde_json::json!({"step":index+1,"alias":step.target_alias,"report":report,"verification":proof}));
            current = next;
        }
        let proof = serde_json::json!({"schema_version":1,"completed":true,"integrations_verified":records.len(),
            "publication":"single final rename after all stages","strict_registry_closure":true,"workspace_all_targets":layout.is_workspace,"target_member":options.target_member,"steps":records,
            "limitations":"Reviewed bounded API pool; explicit typed facade where specified; all contracts restored in final stage. Registry pins are not publisher signatures."});
        fs::write(
            current.join("composer-contract-batch-evidence.json"),
            serde_json::to_vec_pretty(&proof)?,
        )?;
        if output.exists() {
            return Err(VerifiedRustError::OutputExists(output.clone()));
        }
        fs::rename(&current, &output)?;
        Ok(proof)
    })();
    // Remove only the unique scratch tree owned by this invocation.
    let cleanup = fs::remove_dir_all(&scratch);
    match (outcome, cleanup) {
        (Ok(mut proof), Err(e)) => {
            proof["cleanup_warning"] = e.to_string().into();
            Ok(proof)
        }
        (Err(VerifiedRustError::ReviewedBatchExhausted { .. }), Err(e)) => Err(e.into()),
        (result, _) => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn semantic_batch_requires_encoder_and_cannot_override_linked_evidence() {
        let mut options = ContractBatchOptions {
            target: PathBuf::new(),
            output: PathBuf::new(),
            plan: PathBuf::new(),
            inventory: PathBuf::new(),
            registry_cache: PathBuf::new(),
            excluded_owners: vec![],
            license_reviewed: true,
            target_member: None,
            git_cache: None,
            semantic_model: None,
            semantic_reranker: None,
            semantic_source_context: false,
            reviewed_stage_candidates: Default::default(),
        };
        assert!(validate_selection_mode(&options, true).is_ok());
        options.semantic_source_context = true;
        assert!(validate_selection_mode(&options, false).is_err());
        options.semantic_model = Some("local-model".into());
        assert!(validate_selection_mode(&options, false).is_ok());
        assert!(validate_selection_mode(&options, true).is_err());
    }
}
