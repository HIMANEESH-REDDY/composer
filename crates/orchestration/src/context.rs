//! Derive typed engine candidates from explicit, trusted composition inputs.
//! Discovery never grants permission to execute newly discovered code.
use crate::{
    BindingCandidate, BindingManifest, DecisionBinding, EngineKind, MAX_BINDING_RULES,
    binding_requests,
};
use composer_core::ArchitecturePlan;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingContext {
    pub schema_version: u32,
    #[serde(default)]
    pub sources: Vec<SourceContext>,
    #[serde(default)]
    pub contracts: Vec<ContractContext>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceContext {
    pub decision_id: String,
    pub query: String,
    #[serde(default)]
    pub function_name: Option<String>,
    pub registry_cache: PathBuf,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractContext {
    pub decision_id: String,
    #[serde(default)]
    pub discovery_decision_id: Option<String>,
    pub query: String,
    pub inventory: PathBuf,
    pub target: PathBuf,
    pub output: PathBuf,
    pub target_alias: String,
    pub target_signature: Option<String>,
    pub contract_test: PathBuf,
    pub registry_cache: PathBuf,
    pub license_reviewed: bool,
    #[serde(default)]
    pub semantic_model: Option<PathBuf>,
    #[serde(default)]
    pub semantic_reranker: Option<PathBuf>,
    #[serde(default)]
    pub semantic_compiler_filter: bool,
    #[serde(default)]
    pub target_member: Option<String>,
    #[serde(default)]
    pub strict_git_cache: Option<PathBuf>,
}

fn real_path(path: &Path, directory: bool) -> Result<PathBuf, String> {
    let md = fs::symlink_metadata(path).map_err(|_| "trusted input path missing")?;
    if md.file_type().is_symlink() || (directory && !md.is_dir()) || (!directory && !md.is_file()) {
        return Err("trusted input has unexpected file type".into());
    }
    fs::canonicalize(path).map_err(|_| "could not canonicalize trusted input".into())
}
fn query_valid(query: &str) -> bool {
    query.trim().len() >= 2
        && query.len() <= 64
        && query
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' '))
}
fn overlaps(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        let a = a.to_string_lossy().to_lowercase();
        let b = b.to_string_lossy().to_lowercase();
        let (a, b) = (Path::new(&a), Path::new(&b));
        a.starts_with(b) || b.starts_with(a)
    }
    #[cfg(not(windows))]
    {
        a.starts_with(b) || b.starts_with(a)
    }
}
fn new_output(path: &Path, target: &Path) -> Result<PathBuf, String> {
    let name = path.file_name().ok_or("invalid output name")?;
    let parent = real_path(path.parent().ok_or("missing output parent")?, true)?;
    let out = parent.join(name);
    let absent =
        matches!(fs::symlink_metadata(&out), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    if !absent || overlaps(&out, target) {
        return Err("output must be a new path outside target".into());
    }
    Ok(out)
}
pub fn derive_candidates(
    plan: &ArchitecturePlan,
    context: &BindingContext,
) -> Result<Vec<BindingCandidate>, String> {
    if context.schema_version != 1
        || context
            .sources
            .len()
            .saturating_add(context.contracts.len())
            > MAX_BINDING_RULES
    {
        return Err("invalid binding context schema or size".into());
    }
    let requests = binding_requests(
        plan,
        &BindingManifest {
            schema_version: 1,
            rules: vec![],
        },
    )
    .map_err(|e| e.to_string())?;
    let permits = |id: &str, engine: EngineKind| {
        requests
            .iter()
            .any(|r| r.decision_id == id && r.available_engines.contains(&engine))
    };
    let mut result = Vec::new();
    let mut outputs = BTreeSet::new();
    for s in &context.sources {
        if !query_valid(&s.query)
            || s.function_name.as_ref().is_some_and(|name| {
                name.is_empty()
                    || name.len() > 80
                    || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
            || !permits(&s.decision_id, EngineKind::DiscoverExternalRust)
        {
            return Err("invalid source discovery context".into());
        }
        result.push(BindingCandidate {
            id: format!("auto-source-{}", result.len() + 1),
            decision_id: s.decision_id.clone(),
            description: format!("Discover existing Rust APIs for: {}", s.query),
            binding: DecisionBinding::DiscoverExternalRust {
                query: s.query.clone(),
                function_name: s.function_name.clone(),
                api_kind: "scalar".into(),
                registry_cache: real_path(&s.registry_cache, true)?,
                exclude_owners: vec![],
                max_candidates: 5,
            },
        });
    }
    for c in &context.contracts {
        if !query_valid(&c.query)
            || !c.license_reviewed
            || (c.semantic_reranker.is_some() && c.semantic_model.is_none())
            || (c.semantic_compiler_filter
                && (c.semantic_model.is_none() || c.discovery_decision_id.is_some()))
            || !permits(&c.decision_id, EngineKind::ContractDrivenRust)
        {
            return Err("invalid contract context or missing license review".into());
        }
        let target = real_path(&c.target, true)?;
        let output = new_output(&c.output, &target)?;
        if outputs.iter().any(|p: &PathBuf| overlaps(p, &output)) {
            return Err("overlapping contract output paths".into());
        }
        outputs.insert(output.clone());
        if c.contract_test.is_absolute()
            || c.contract_test
                .components()
                .any(|p| !matches!(p, std::path::Component::Normal(_)))
        {
            return Err("contract test must be a relative target path".into());
        }
        let test = real_path(&target.join(&c.contract_test), false)?;
        if !test.starts_with(&target) {
            return Err("contract test escapes target".into());
        }
        result.push(BindingCandidate {
            id: format!("auto-contract-{}", result.len() + 1),
            decision_id: c.decision_id.clone(),
            description: format!(
                "Select and integrate reviewed upstream API for: {}; require independent contract",
                c.query
            ),
            binding: DecisionBinding::ContractDrivenRust {
                discovery_decision_id: c.discovery_decision_id.clone(),
                query: c.query.clone(),
                inventory: real_path(&c.inventory, false)?,
                target,
                output,
                target_alias: c.target_alias.clone(),
                target_signature: c.target_signature.clone(),
                contract_test: c.contract_test.clone(),
                registry_cache: real_path(&c.registry_cache, true)?,
                excluded_owners: vec![],
                api_kind: "scalar".into(),
                disable_default_features: false,
                license_reviewed: true,
                strict_closure: true,
                compiler_pool: true,
                semantic_model: c
                    .semantic_model
                    .as_ref()
                    .map(|p| real_path(p, true))
                    .transpose()?,
                semantic_reranker: c
                    .semantic_reranker
                    .as_ref()
                    .map(|p| real_path(p, true))
                    .transpose()?,
                semantic_source_context: c.semantic_model.is_some(),
                semantic_compiler_filter: c.semantic_compiler_filter,
                target_member: c.target_member.clone(),
                strict_git_cache: c
                    .strict_git_cache
                    .as_ref()
                    .map(|p| real_path(p, true))
                    .transpose()?,
            },
        });
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    use composer_core::compile_architecture;
    #[test]
    fn derives_discovery_only_for_eligible_decision() {
        let plan = compile_architecture("build a local task app").unwrap();
        let mut context = BindingContext {
            schema_version: 1,
            sources: vec![SourceContext {
                decision_id: "product-contract-boundary".into(),
                query: "sqlite".into(),
                function_name: Some("open".into()),
                registry_cache: std::env::temp_dir(),
            }],
            contracts: vec![],
        };
        let candidates = derive_candidates(&plan, &context).unwrap();
        assert_eq!(candidates.len(), 1);
        assert!(
            matches!(&candidates[0].binding,DecisionBinding::DiscoverExternalRust{query,..} if query=="sqlite")
        );
        context.sources[0].decision_id = "invented".into();
        assert!(derive_candidates(&plan, &context).is_err());
    }
    #[test]
    fn contract_context_requires_review_and_preserves_strict_defaults() {
        let plan = compile_architecture("build a local task app").unwrap();
        let id = binding_requests(
            &plan,
            &BindingManifest {
                schema_version: 1,
                rules: vec![],
            },
        )
        .unwrap()
        .into_iter()
        .find(|r| {
            r.available_engines
                .contains(&EngineKind::ContractDrivenRust)
        })
        .unwrap()
        .decision_id;
        let root =
            std::env::temp_dir().join(format!("composer-context-contract-{}", std::process::id()));
        let target = root.join("target");
        fs::create_dir_all(target.join("tests")).unwrap();
        fs::write(
            target.join("tests/contract.rs"),
            "#[test] fn behavior() { assert_eq!(1, 1); }",
        )
        .unwrap();
        fs::write(root.join("inventory.json"), "{}").unwrap();
        let mut context = BindingContext {
            schema_version: 1,
            sources: vec![],
            contracts: vec![ContractContext {
                decision_id: id,
                discovery_decision_id: None,
                query: "checksum".into(),
                inventory: root.join("inventory.json"),
                target,
                output: root.join("verified"),
                target_alias: "checksum".into(),
                target_signature: None,
                contract_test: "tests/contract.rs".into(),
                registry_cache: root.clone(),
                license_reviewed: false,
                semantic_model: None,
                semantic_reranker: None,
                semantic_compiler_filter: false,
                target_member: None,
                strict_git_cache: None,
            }],
        };
        assert!(derive_candidates(&plan, &context).is_err());
        context.contracts[0].license_reviewed = true;
        let candidates = derive_candidates(&plan, &context).unwrap();
        assert!(matches!(
            candidates[0].binding,
            DecisionBinding::ContractDrivenRust {
                strict_closure: true,
                compiler_pool: true,
                semantic_source_context: false,
                license_reviewed: true,
                ..
            }
        ));
        context.contracts[0].semantic_compiler_filter = true;
        assert!(derive_candidates(&plan, &context).is_err());
        context.contracts[0].semantic_model = Some(root.clone());
        assert!(matches!(
            derive_candidates(&plan, &context).unwrap()[0].binding,
            DecisionBinding::ContractDrivenRust {
                semantic_compiler_filter: true,
                strict_closure: true,
                ..
            }
        ));
        context.contracts[0].discovery_decision_id = Some("incompatible-source".into());
        assert!(derive_candidates(&plan, &context).is_err());
        context.contracts[0].discovery_decision_id = None;
        context.contracts[0].contract_test = "../inventory.json".into();
        assert!(derive_candidates(&plan, &context).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_existing_and_overlapping_outputs() {
        let target = fs::canonicalize(std::env::temp_dir()).unwrap();
        assert!(new_output(&target, &target).is_err());
        assert!(new_output(&target.join("new-output"), &target).is_err());
    }
}
