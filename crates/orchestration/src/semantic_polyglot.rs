//! Insert deterministic generated adapters into the existing verified pipeline.
use crate::{DecisionBinding, EngineEvidence, executor::execute_binding};
use composer_integration::{
    PolyglotComponent, PolyglotContractCase, PolyglotOptions, SemanticField, compile_json_adapter,
    derive_semantic_mapping,
};
use composer_intelligence::{
    CapsuleOptions, SourceLanguage, analyze_repository, create_feature_capsule,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticAdapterEdge {
    pub after_component: usize,
    pub source: Vec<SemanticField>,
    pub target: Vec<SemanticField>,
    pub contract_cases: Vec<PolyglotContractCase>,
}

/// Caller-reviewed boundaries and independent adapter contracts. Descriptions
/// are advisory; actual examples never enter the model request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InferredSemanticAdapterEdge {
    pub after_component: usize,
    pub source: Vec<crate::DescribedField>,
    pub target: Vec<crate::DescribedField>,
    pub contract_cases: Vec<PolyglotContractCase>,
}

pub fn compose_inferred_semantic_polyglot(
    model: &dyn crate::CompositionModel,
    options: &PolyglotOptions,
    edges: &[InferredSemanticAdapterEdge],
    python_image: &str,
) -> Result<EngineEvidence, String> {
    validate_pipeline(options, edges.len(), python_image)?;
    let mut seen = std::collections::BTreeSet::new();
    for e in edges {
        if e.after_component >= options.components.len() - 1
            || e.contract_cases.is_empty()
            || e.contract_cases.len() > 32
            || !seen.insert(e.after_component)
        {
            return Err("invalid or duplicate inferred adapter edge".into());
        }
    }
    let mut resolved = Vec::new();
    for e in edges {
        let draft = crate::infer_semantic_fields(model, &e.source, &e.target)?;
        // Map advisory pairs into fresh per-edge identifiers. The reviewed
        // components and independently supplied contract cases are unchanged.
        let mut source = Vec::new();
        let mut target = Vec::new();
        for (i, field) in draft.fields.into_iter().enumerate() {
            let meaning = format!("inferred.edge.{}.{}", e.after_component, i);
            source.push(SemanticField {
                name: field.source,
                meaning: meaning.clone(),
                kind: field.kind,
            });
            target.push(SemanticField {
                name: field.target,
                meaning,
                kind: field.kind,
            });
        }
        resolved.push(SemanticAdapterEdge {
            after_component: e.after_component,
            source,
            target,
            contract_cases: e.contract_cases.clone(),
        });
    }
    // Model inference has no publication authority. The deterministic adapter
    // generator and the existing independent verifier alone admit the output.
    compose_semantic_polyglot(options, &resolved, python_image)
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn validate_pipeline(
    options: &PolyglotOptions,
    edges: usize,
    python_image: &str,
) -> Result<(), String> {
    if !options.license_reviewed
        || !(1..=3).contains(&edges)
        || !(2..=5).contains(&options.components.len())
        || options.components.len() + edges > 5
        || options.pipeline_cases.is_empty()
        || options.output_root.exists()
        || python_image.len() != 71
        || !python_image.starts_with("sha256:")
        || !python_image[7..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("invalid reviewed semantic pipeline".into());
    }
    Ok(())
}

/// Explicit reviewed boundaries only. Independent cases are never used to
/// derive mappings. Publish through the existing polyglot engine, not here.
pub fn compose_semantic_polyglot(
    options: &PolyglotOptions,
    edges: &[SemanticAdapterEdge],
    python_image: &str,
) -> Result<EngineEvidence, String> {
    validate_pipeline(options, edges.len(), python_image)?;
    let mut plans = std::collections::BTreeMap::new();
    for e in edges {
        if e.after_component >= options.components.len() - 1
            || e.contract_cases.is_empty()
            || e.contract_cases.len() > 32
            || plans.contains_key(&e.after_component)
        {
            return Err("invalid or duplicate adapter edge".into());
        }
        let mapping = derive_semantic_mapping(&e.source, &e.target)?;
        plans.insert(
            e.after_component,
            (compile_json_adapter(&mapping)?, e.contract_cases.clone()),
        );
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("composer-semantic-{}-{nonce}", std::process::id()));
    fs::create_dir(&path).map_err(|e| e.to_string())?;
    let scratch = Scratch(path);
    let mut generated = options.clone();
    generated.components.clear();
    for (i, component) in options.components.iter().enumerate() {
        generated.components.push(component.clone());
        if let Some((source, cases)) = plans.remove(&i) {
            let dir = scratch.0.join(format!("source-{i}"));
            let capsule = scratch.0.join(format!("capsule-{i}"));
            fs::create_dir(&dir).map_err(|e| e.to_string())?;
            fs::write(dir.join("main.py"), source).map_err(|e| e.to_string())?;
            fs::write(
                dir.join("LICENSE-MIT"),
                include_str!("../../../LICENSE-MIT"),
            )
            .map_err(|e| e.to_string())?;
            let graph = analyze_repository(&dir).map_err(|e| e.to_string())?;
            let main = graph
                .symbols
                .iter()
                .find(|s| s.name == "main")
                .ok_or("generated adapter missing entrypoint")?;
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: format!("generated-semantic-edge-{i}"),
                    description: "Generated typed JSON boundary".into(),
                    seed_symbol_ids: vec![main.id.clone()],
                    output_dir: capsule.clone(),
                },
            )
            .map_err(|e| e.to_string())?;
            generated.components.push(PolyglotComponent {
                capsule_root: capsule,
                language: SourceLanguage::Python,
                entrypoint: "main.py".into(),
                runtime_image_id: python_image.into(),
                contract_cases: cases,
            });
        }
    }
    execute_binding(&DecisionBinding::VerifyPolyglot { options: generated }, &[])
        .map_err(|e| e.message)
}

#[cfg(test)]
#[path = "semantic_polyglot_tests.rs"]
mod tests;
