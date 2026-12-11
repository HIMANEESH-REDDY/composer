//! Exact source review handoff; metadata discovery alone cannot authorize execution.
use crate::{DecisionBinding, EngineEvidence, IntentProposal, executor::execute_binding};
use composer_integration::{
    PolyglotComponent, PolyglotContractCase, PolyglotDependencyRequest, PolyglotOptions,
    PolyglotPipelineCase, PublicComponentMetadata, verify_capsule,
};
use composer_intelligence::{
    CapsuleOptions, SourceLanguage, SymbolKind, analyze_repository, create_feature_capsule,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoveredSourceReview {
    pub repository: String,
    pub commit: String,
    pub tree: String,
    pub entrypoint: PathBuf,
    pub runtime_image_id: String,
    pub source_reviewed: bool,
    pub license_reviewed: bool,
    pub contract_cases: Vec<PolyglotContractCase>,
    #[serde(default)]
    pub dependency: Option<PolyglotDependencyRequest>,
    #[serde(default)]
    pub library: Option<crate::LibraryProcessInterface>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoveredPipelineRequest {
    pub discovery: Value,
    pub reviews: BTreeMap<String, DiscoveredSourceReview>,
    pub workspace: PathBuf,
    pub target_root: PathBuf,
    pub output_root: PathBuf,
    pub pipeline_cases: Vec<PolyglotPipelineCase>,
}
#[derive(Debug)]
struct Stage {
    id: String,
    description: String,
    review: DiscoveredSourceReview,
    language: SourceLanguage,
    selected_api: Option<composer_integration::PublicUnaryApi>,
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn language(s: &str) -> Result<SourceLanguage, String> {
    match s {
        "Rust" => Ok(SourceLanguage::Rust),
        "Python" => Ok(SourceLanguage::Python),
        "TypeScript" => Ok(SourceLanguage::TypeScript),
        "Go" => Ok(SourceLanguage::Go),
        "C" => Ok(SourceLanguage::C),
        "C++" => Ok(SourceLanguage::Cpp),
        _ => Err("unsupported selected language".into()),
    }
}
fn safe_entrypoint(path: &Path, lang: SourceLanguage) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|c| matches!(c, Component::Normal(_)))
        && if lang == SourceLanguage::Rust {
            path == Path::new("Cargo.toml")
        } else {
            SourceLanguage::from_path(path) == Some(lang)
        }
}
fn stages(r: &DiscoveredPipelineRequest) -> Result<Vec<Stage>, String> {
    let d = &r.discovery;
    if d["component_catalog_supplied"] != false
        || d["execution_authorized"] != false
        || d["application_verified"] != false
    {
        return Err("expected unexecuted discovery report".into());
    }
    let intent: IntentProposal =
        serde_json::from_value(d["intent"].clone()).map_err(|e| e.to_string())?;
    let requirement = d["requirement"]
        .as_str()
        .ok_or("missing original requirement")?;
    let explicit =
        crate::explicit_languages::bind_explicit_languages(requirement, &intent.capabilities)?;
    let waves = intent.waves()?;
    if !(2..=5).contains(&waves.len()) || waves.iter().any(|w| w.len() != 1) {
        return Err("only linear two-to-five component applications are supported".into());
    }
    if r.reviews.len() != intent.capabilities.len()
        || r.pipeline_cases.is_empty()
        || r.pipeline_cases.len() > 32
    {
        return Err("complete independent component and pipeline reviews required".into());
    }
    let selections = d["selections"].as_array().ok_or("missing selections")?;
    if selections.len() != intent.capabilities.len() {
        return Err("incomplete selection report".into());
    }
    let mut result: Vec<Stage> = Vec::new();
    for (index, id) in waves.iter().flatten().enumerate() {
        let cap = intent
            .capabilities
            .iter()
            .find(|c| &c.id == id)
            .ok_or("unknown capability")?;
        if index == 0 && !cap.depends_on.is_empty()
            || index > 0 && cap.depends_on.as_slice() != [result[index - 1].id.clone()]
        {
            return Err("nonlinear dependency graph cannot use sequential runner".into());
        }
        let matches = selections
            .iter()
            .filter(|s| s["capability_id"].as_str() == Some(id.as_str()))
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err("duplicate or missing discovery selection".into());
        }
        let selection = matches[0];
        let selected = &selection["selected"];
        let metadata: PublicComponentMetadata =
            serde_json::from_value(selected["metadata"].clone())
                .map_err(|_| "no selected upstream metadata")?;
        if !selection["candidates"]
            .as_array()
            .is_some_and(|a| a.contains(&selected["metadata"]))
            || selection["language"] != metadata.language
            || explicit.get(id).is_some_and(|l| l != &metadata.language)
        {
            return Err(
                "selected candidate does not match discovery and language constraints".into(),
            );
        }
        let review = r.reviews.get(id).ok_or("missing source review")?;
        let lang = language(&metadata.language)?;
        let canonical = composer_repository::GitHubRepository::parse(&metadata.repository)
            .map_err(|e| e.to_string())?;
        if canonical.clone_url != metadata.repository
            || review.repository != metadata.repository
            || selected["commit"] != review.commit
            || !hex(&review.commit, 40)
            || !hex(&review.tree, 40)
            || !review.source_reviewed
            || !review.license_reviewed
            || !(if review.library.is_some() {
                match lang {
                    SourceLanguage::Python => safe_entrypoint(&review.entrypoint, lang),
                    SourceLanguage::Rust => review.entrypoint == Path::new("src/lib.rs"),
                    _ => false,
                }
            } else {
                safe_entrypoint(&review.entrypoint, lang)
            })
            || review.contract_cases.is_empty()
            || review.contract_cases.len() > 32
            || !review.runtime_image_id.starts_with("sha256:")
            || !hex(&review.runtime_image_id[7..], 64)
            || review
                .dependency
                .as_ref()
                .is_some_and(|dep| dep.component_index != index || !dep.reviewed_local_cache)
        {
            return Err(
                "review does not authorize exact selected source, runtime and independent contract"
                    .into(),
            );
        }
        let selected_api = if let Some(value) = selection.get("selected_api") {
            let api: composer_integration::PublicUnaryApi =
                serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            let interface = review
                .library
                .as_ref()
                .ok_or("API-bound discovery requires reviewed library interface")?;
            let entry = review
                .entrypoint
                .to_str()
                .ok_or("invalid API entrypoint")?
                .replace('\\', "/");
            if entry != api.path
                || !selection["observed_apis"]
                    .as_array()
                    .is_some_and(|a| a.contains(value))
                || !crate::unary_library_process::api_matches_interface(&api, lang, interface)
            {
                return Err(
                    "API-bound discovery differs from reviewed entrypoint or interface".into(),
                );
            }
            Some(api)
        } else {
            if selection.get("api_selection_scope").is_some() && review.library.is_some() {
                return Err("API-aware discovery lacks a bound callable".into());
            }
            None
        };
        result.push(Stage {
            selected_api,
            id: id.clone(),
            description: cap.description.clone(),
            review: review.clone(),
            language: lang,
        });
    }
    Ok(result)
}

/// Existing JSON process interface required. Review and independent contracts
/// are external inputs; this is not autonomous library adapter synthesis.
pub fn construct_discovered_pipeline(
    r: &DiscoveredPipelineRequest,
) -> Result<EngineEvidence, String> {
    construct_discovered_pipeline_inner(r, None)
}
pub fn construct_discovered_pipeline_with_model(
    model: &dyn crate::CompositionModel,
    r: &DiscoveredPipelineRequest,
) -> Result<EngineEvidence, String> {
    construct_discovered_pipeline_inner(r, Some(model))
}
fn construct_discovered_pipeline_inner(
    r: &DiscoveredPipelineRequest,
    model: Option<&dyn crate::CompositionModel>,
) -> Result<EngineEvidence, String> {
    let stages = stages(r)?;
    if model.is_none() && stages.iter().any(|s| s.review.library.is_some()) {
        return Err("library synthesis requires explicitly configured model".into());
    }
    if !r.workspace.is_absolute()
        || r.workspace.exists()
        || !r.output_root.is_absolute()
        || r.output_root.exists()
        || !r.target_root.is_dir()
    {
        return Err("new absolute workspace/output and existing target required".into());
    }
    let parent = r
        .workspace
        .parent()
        .ok_or("workspace parent missing")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let workspace = parent.join(r.workspace.file_name().ok_or("workspace name missing")?);
    let target = r.target_root.canonicalize().map_err(|e| e.to_string())?;
    let output_parent = r
        .output_root
        .parent()
        .ok_or("output parent missing")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let output = output_parent.join(r.output_root.file_name().ok_or("output name missing")?);
    if workspace.starts_with(&target)
        || target.starts_with(&workspace)
        || workspace.starts_with(&output)
        || output.starts_with(&workspace)
    {
        return Err("workspace, target and output must not overlap".into());
    }
    fs::create_dir(&workspace).map_err(|e| e.to_string())?;
    let mut components = Vec::new();
    let mut dependencies = Vec::new();
    for (index, stage) in stages.iter().enumerate() {
        let review = &stage.review;
        let acquired = composer_repository::acquire_and_inspect_revision(
            &review.repository,
            &r.workspace,
            Some(&review.commit),
        )
        .map_err(|e| e.to_string())?;
        if acquired.commit_sha != review.commit
            || acquired.tree_sha != review.tree
            || acquired.inventory_truncated
        {
            return Err(
                "pinned acquired source differs from review or inventory is incomplete".into(),
            );
        }
        let graph = analyze_repository(&acquired.checkout_path).map_err(|e| e.to_string())?;
        let entry = if stage.language == SourceLanguage::Rust && review.library.is_none() {
            PathBuf::from("src/main.rs")
        } else {
            review.entrypoint.clone()
        };
        let seeds = graph
            .symbols
            .iter()
            .filter(|s| {
                s.file_path == entry
                    && s.parent_symbol_id.is_none()
                    && s.kind == SymbolKind::Function
                    && if review.library.is_some() {
                        !s.name.starts_with('_') && s.name != "main"
                    } else {
                        s.name == "main"
                    }
            })
            .map(|s| s.id.clone())
            .collect::<Vec<_>>();
        if (if review.library.is_some() {
            seeds.is_empty() || seeds.len() > 16
        } else {
            seeds.len() != 1
        }) || !graph
            .files
            .iter()
            .any(|f| f.path == entry && f.language == stage.language && !f.has_syntax_errors)
        {
            return Err(
                "selected upstream lacks a unique analyzable reviewed main function".into(),
            );
        }
        let capsule = r.workspace.join(format!("capsule-{index}"));
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: stage.id.clone(),
                description: stage.description.clone(),
                seed_symbol_ids: seeds,
                output_dir: capsule.clone(),
            },
        )
        .map_err(|e| e.to_string())?;
        let m = verify_capsule(&capsule)
            .map_err(|e| e.to_string())?
            .manifest;
        if m.source_repository_url.as_deref() != Some(review.repository.as_str())
            || m.source_commit_sha.as_deref() != Some(review.commit.as_str())
            || m.source_tree_sha.as_deref() != Some(review.tree.as_str())
            || m.license_evidence_files.is_empty()
        {
            return Err(
                "capsule source identity or license evidence differs from reviewed source".into(),
            );
        }
        if let Some(interface) = &review.library {
            let mut symbols = Vec::new();
            let source = fs::read_to_string(acquired.checkout_path.join(&entry))
                .map_err(|e| e.to_string())?;
            if let Some(api) = &stage.selected_api {
                let lang = if stage.language == SourceLanguage::Rust {
                    "Rust"
                } else {
                    "Python"
                };
                if !composer_integration::inspect_unary_source(lang, &api.path, &source)
                    .contains(api)
                {
                    return Err(
                        "selected callable evidence changed after exact source acquisition".into(),
                    );
                }
            }
            for sym in graph.symbols.iter().filter(|s| {
                s.file_path == entry
                    && s.parent_symbol_id.is_none()
                    && s.kind == SymbolKind::Function
            }) {
                if sym.name.starts_with('_') || sym.name == "main" {
                    continue;
                }
                // Source coordinates from the pinned graph; only public Rust free functions.
                if stage.language == SourceLanguage::Rust
                    && !source
                        .get(sym.start_byte..sym.end_byte)
                        .is_some_and(|s| s.trim_start().starts_with("pub fn "))
                {
                    continue;
                }
                symbols.push(sym.name.clone());
            }
            components.push(crate::unary_library_process::prepare_library_process(
                model.ok_or("missing adapter model")?,
                crate::unary_library_process::UnaryLibraryRequest {
                    original: &capsule,
                    derived: &r.workspace.join(format!("derived-{index}")),
                    entry: &entry,
                    language: stage.language,
                    symbols: &symbols,
                    selected_api: stage.selected_api.as_ref(),
                    interface,
                    purpose: &stage.description,
                    image: &review.runtime_image_id,
                    cases: &review.contract_cases,
                    dependency: review.dependency.as_ref(),
                },
            )?);
        } else {
            components.push(PolyglotComponent {
                capsule_root: capsule,
                language: stage.language,
                entrypoint: review.entrypoint.clone(),
                runtime_image_id: review.runtime_image_id.clone(),
                contract_cases: review.contract_cases.clone(),
            });
        }
        if let Some(dep) = &review.dependency {
            dependencies.push(dep.clone());
        }
    }
    let options = PolyglotOptions {
        components,
        pipeline_cases: r.pipeline_cases.clone(),
        target_root: r.target_root.clone(),
        output_root: r.output_root.clone(),
        license_reviewed: true,
    };
    let binding = if dependencies.is_empty() {
        DecisionBinding::VerifyPolyglot { options }
    } else {
        DecisionBinding::VerifyPolyglotWithDependencies {
            options,
            dependency_requests: dependencies,
        }
    };
    execute_binding(&binding, &[]).map_err(|e| e.message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn request() -> DiscoveredPipelineRequest {
        let review = |repo: &str, entry: &str| DiscoveredSourceReview {
            repository: repo.into(),
            commit: "a".repeat(40),
            tree: "b".repeat(40),
            entrypoint: entry.into(),
            runtime_image_id: format!("sha256:{}", "c".repeat(64)),
            source_reviewed: true,
            license_reviewed: true,
            contract_cases: vec![PolyglotContractCase {
                input: json!(1),
                expected_output: json!(2),
            }],
            dependency: None,
            library: None,
        };
        let a = review("https://github.com/example/one.git", "main.py");
        let b = review("https://github.com/example/two.git", "main.go");
        let selection = |id: &str, r: &DiscoveredSourceReview, l: &str| {
            let m = json!({"repository":r.repository,"language":l,"description":"test","declared_license":"MIT"});
            json!({"capability_id":id,"language":l,"candidates":[m],"selected":{"metadata":m,"commit":r.commit}})
        };
        DiscoveredPipelineRequest {
            discovery: json!({"requirement":"Build a two component pipeline.","component_catalog_supplied":false,"execution_authorized":false,"application_verified":false,"intent":{"capabilities":[{"id":"first","description":"first stage","search_queries":["first"],"depends_on":[]},{"id":"second","description":"second stage","search_queries":["second"],"depends_on":["first"]}],"glue":"JSON"},"selections":[selection("first",&a,"Python"),selection("second",&b,"Go")]}),
            reviews: BTreeMap::from([("first".into(), a), ("second".into(), b)]),
            workspace: "unused".into(),
            target_root: "unused".into(),
            output_root: "unused".into(),
            pipeline_cases: vec![PolyglotPipelineCase {
                input: json!(1),
                expected_output: json!(3),
            }],
        }
    }
    #[test]
    fn only_exact_reviewed_selections_can_enter_verifier() {
        let mut r = request();
        assert_eq!(stages(&r).unwrap().len(), 2);
        r.reviews.get_mut("first").unwrap().source_reviewed = false;
        assert!(construct_discovered_pipeline(&r).is_err());
        let mut r = request();
        r.reviews.get_mut("first").unwrap().commit = "d".repeat(40);
        assert!(stages(&r).is_err());
        let mut r = request();
        r.reviews.get_mut("first").unwrap().entrypoint = "../main.py".into();
        assert!(stages(&r).is_err());
        let mut r = request();
        r.discovery["selections"][0]["candidates"] = json!([]);
        assert!(stages(&r).is_err());
    }
    #[test]
    fn api_bound_selection_must_match_reviewed_path_and_type() {
        let mut r = request();
        r.reviews.get_mut("first").unwrap().library = Some(crate::LibraryProcessInterface {
            input: crate::LibraryScalar::Text,
            output: crate::LibraryScalar::Text,
        });
        let api = json!({"path":"main.py","symbol":"normalize","input":"text","output":"text","documentation":"","implementation_terms":["strip"]});
        r.discovery["selections"][0]["selected_api"] = api.clone();
        r.discovery["selections"][0]["observed_apis"] = json!([api.clone()]);
        assert!(stages(&r).is_ok());
        r.reviews.get_mut("first").unwrap().entrypoint = "different.py".into();
        assert!(stages(&r).is_err());
        r.reviews.get_mut("first").unwrap().entrypoint = "main.py".into();
        r.reviews
            .get_mut("first")
            .unwrap()
            .library
            .as_mut()
            .unwrap()
            .output = crate::LibraryScalar::Integer;
        assert!(stages(&r).is_err());
    }
}
