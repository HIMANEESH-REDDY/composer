//! Advisory import of the Python Composer Core discovery blueprint.
//! All repository recommendations are untrusted data, never engine bindings.
use crate::{BindingManifest, BindingRequest, IntentCapability, IntentProposal, binding_requests};
use composer_core::{ArchitecturePlan, compile_architecture};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CoreCapability {
    id: String,
    name: String,
    description: String,
    priority: String,
    search_queries: Vec<String>,
    preferred_strategy: String,
    depends_on: Vec<String>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CoreConstraints {
    target_runtime: String,
    allowed_licenses: Vec<String>,
    prefer_existing_repos: bool,
    max_repos_per_capability: usize,
    require_pinned_revisions: bool,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CoreSpec {
    name: String,
    summary: String,
    original_prompt: String,
    archetype: String,
    capabilities: Vec<CoreCapability>,
    constraints: CoreConstraints,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CoreBlueprint {
    spec: CoreSpec,
    recommendations: Vec<Value>,
}

#[derive(Debug, Serialize)]
pub struct CorePlanImport {
    pub schema_version: u32,
    pub source_sha256: String,
    pub advisory_only: bool,
    pub execution_authorized: bool,
    pub verification_complete: bool,
    pub source_blueprint: Value,
    pub intent: IntentProposal,
    pub capability_waves: Vec<Vec<String>>,
    pub architecture: ArchitecturePlan,
    pub unresolved_bindings: Vec<BindingRequest>,
}

fn bounded(s: &str, n: usize) -> bool {
    !s.trim().is_empty() && s.len() <= n
}

/// Import data only; do not clone, run Python, trust repository pins, or grant license review.
/// The native architecture is compiled from the original requirement. Imported capability
/// waves are advisory; they do not replace the native architecture decision dependencies.
pub fn import_core_plan(bytes: &[u8]) -> Result<CorePlanImport, String> {
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return Err("core blueprint must be 1 byte to 8 MiB".into());
    }
    let blueprint: CoreBlueprint =
        serde_json::from_slice(bytes).map_err(|e| format!("invalid core blueprint: {e}"))?;
    let spec = &blueprint.spec;
    if !bounded(&spec.name, 160)
        || !bounded(&spec.summary, 8000)
        || !bounded(&spec.original_prompt, 16000)
        || !bounded(&spec.archetype, 80)
        || !matches!(
            spec.constraints.target_runtime.as_str(),
            "python" | "node" | "rust" | "polyglot"
        )
        || spec.constraints.allowed_licenses.len() > 128
        || spec
            .constraints
            .allowed_licenses
            .iter()
            .any(|s| !bounded(s, 160))
        || !(1..=128).contains(&spec.constraints.max_repos_per_capability)
        || blueprint.recommendations.len() > 128
        || spec.capabilities.len() > 128
    {
        return Err("invalid core project metadata or constraints".into());
    }
    let mut capabilities = Vec::new();
    for c in &spec.capabilities {
        if !bounded(&c.name, 160)
            || !matches!(
                c.priority.as_str(),
                "must_have" | "should_have" | "nice_to_have"
            )
            || !matches!(
                c.preferred_strategy.as_str(),
                "package_reuse" | "module_reuse" | "service_isolation" | "code_transplantation"
            )
        {
            return Err("invalid core capability metadata".into());
        }
        capabilities.push(IntentCapability {
            id: c.id.replace('_', "-"),
            description: c.description.clone(),
            search_queries: c.search_queries.clone(),
            depends_on: c.depends_on.iter().map(|id| id.replace('_', "-")).collect(),
        });
    }
    let intent = IntentProposal {
        capabilities,
        glue: "Imported capability dependency graph; integration glue is not supplied.".into(),
    };
    // Same validation used for model-generated intents: duplicates, missing edges, cycles,
    // identifier bounds and dependency ordering. Normalization collisions fail closed.
    let capability_waves = intent.waves()?;
    let architecture = compile_architecture(&spec.original_prompt).map_err(|e| e.to_string())?;
    let unresolved_bindings = binding_requests(
        &architecture,
        &BindingManifest {
            schema_version: 1,
            rules: vec![],
        },
    )
    .map_err(|e| e.to_string())?;
    let source_blueprint = serde_json::to_value(blueprint).map_err(|e| e.to_string())?;
    Ok(CorePlanImport {
        schema_version: 1,
        source_sha256: format!("{:x}", Sha256::digest(bytes)),
        advisory_only: true,
        execution_authorized: false,
        verification_complete: false,
        source_blueprint,
        intent,
        capability_waves,
        architecture,
        unresolved_bindings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({
            "spec": {
                "name": "local-task-app",
                "summary": "Store tasks and display them.",
                "original_prompt": "build a local task app",
                "archetype": "cli_tool",
                "capabilities": [
                    {"id":"data_storage","name":"Storage","description":"store tasks","priority":"must_have","search_queries":["database"],"preferred_strategy":"package_reuse","depends_on":[]},
                    {"id":"task_view","name":"View","description":"display tasks","priority":"must_have","search_queries":["cli"],"preferred_strategy":"module_reuse","depends_on":["data_storage"]}
                ],
                "constraints":{"target_runtime":"python","allowed_licenses":["MIT"],"prefer_existing_repos":true,"max_repos_per_capability":3,"require_pinned_revisions":true}
            },
            "recommendations":[{"capability_id":"data_storage","selected_repo":{"pinned_revision":"latest-release","license_spdx":"MIT","url":"https://github.com/example/example"}}]
        })
    }
    fn parse(v: &Value) -> Result<CorePlanImport, String> {
        import_core_plan(&serde_json::to_vec(v).unwrap())
    }
    #[test]
    fn imports_archive_shape_without_authorizing_any_execution() {
        let v = fixture();
        let result = parse(&v).unwrap();
        assert_eq!(
            result.capability_waves,
            vec![vec!["data-storage"], vec!["task-view"]]
        );
        assert_eq!(result.source_blueprint, v);
        assert_eq!(result.source_sha256.len(), 64);
        assert!(result.advisory_only);
        assert!(!result.execution_authorized);
        assert!(!result.verification_complete);
        assert!(!result.unresolved_bindings.is_empty());
        result.architecture.validate().unwrap();
    }
    #[test]
    fn rejects_cycles_unknown_edges_and_normalization_collisions() {
        let mut v = fixture();
        v["spec"]["capabilities"][0]["depends_on"] = json!(["task_view"]);
        assert!(parse(&v).is_err());
        v["spec"]["capabilities"][0]["depends_on"] = json!(["missing"]);
        assert!(parse(&v).is_err());
        v["spec"]["capabilities"][0]["depends_on"] = json!([]);
        v["spec"]["capabilities"][1]["id"] = json!("data-storage");
        assert!(parse(&v).is_err());
    }
    #[test]
    fn rejects_malformed_and_unrecognized_metadata() {
        let mut v = fixture();
        v["spec"]["constraints"]["target_runtime"] = json!("unknown");
        assert!(parse(&v).is_err());
        let mut v = fixture();
        v["execute"] = json!(true);
        assert!(parse(&v).is_err());
        assert!(import_core_plan(b"{}").is_err());
        assert!(import_core_plan(&vec![b' '; 8 * 1024 * 1024 + 1]).is_err());
    }
}
