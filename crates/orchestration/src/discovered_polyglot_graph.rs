//! Discover reviewed process components without a prebuilt component catalog.
//! Discovery is read-only; exact source approvals and independent behavioral
//! contracts are required before isolated execution.
use crate::capability_gap::{Evidence as GapEvidence, assess as assess_gap};
use crate::{CompositionModel, ReviewedProcessInterface, inspection_cache::InspectionCache};
use composer_integration::{
    DiscoveryRejections, PolyglotComponent, PolyglotContractCase, PolyglotOptions,
    PolyglotPipelineCase, ProcessGitCandidate, ProcessProtocolHint, VerifiedRustError,
    discover_npm_process_git_with_reviewed_tags, discover_public_process_git_with_rejections,
    discover_pypi_process_git_with_rejections, verify_capsule,
};
use composer_intelligence::{
    CapsuleOptions, SourceLanguage, SymbolKind, analyze_repository, create_feature_capsule,
};
#[cfg(test)]
use composer_repository::acquire_and_inspect_revision;
use composer_repository::{GitHubRepository, acquire_scoped_bundle, acquire_scoped_revision};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoverySlot {
    pub interface: ReviewedProcessInterface,
    #[serde(default)]
    pub required_language: Option<String>,
    pub contract_cases: Vec<PolyglotContractCase>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedSourceApproval {
    pub repository: String,
    pub commit: String,
    pub license_reviewed: bool,
    /// Restrict an approval to a single reviewed callable file when supplied.
    /// Legacy receipts without a path retain their original commit-wide scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoveredGraphRequest {
    pub requirement: String,
    pub slots: Vec<DiscoverySlot>,
    pub graph_cases: Vec<PolyglotPipelineCase>,
    pub target_root: PathBuf,
    pub output_root: PathBuf,
    pub python_image_id: String,
    pub node_image_id: String,
    #[serde(default)]
    pub approved_sources: Vec<ReviewedSourceApproval>,
    /// Explicit caller-reviewed offline inputs; never used as a discovery catalog.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reviewed_bundles: Vec<ReviewedSourceBundle>,
    #[serde(default)]
    pub excluded_owners: Vec<String>,
    /// Explicit opt-in for a verified single-runtime graph, not polyglot evidence.
    #[serde(default)]
    pub allow_single_runtime: bool,
    /// Caller-reviewed offline caches; omission keeps existing pinned runtimes.
    #[serde(default)]
    pub manifest_provisioning: Option<ManifestProvisioning>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedSourceBundle {
    pub repository: String,
    pub commit: String,
    pub tree: String,
    pub entrypoint: String,
    pub sha256: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestProvisioning {
    pub python_cache: PathBuf,
    pub npm_cache: PathBuf,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    candidate_id: Option<String>,
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn normalize_repo(s: &str) -> Result<String, String> {
    Ok(GitHubRepository::parse(s)
        .map_err(|e| e.to_string())?
        .clone_url
        .to_ascii_lowercase())
}
fn valid_pin(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn valid_image(s: &str) -> bool {
    s.len() == 71
        && s.starts_with("sha256:")
        && s[7..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn approved(c: &ProcessGitCandidate, approvals: &[ReviewedSourceApproval]) -> bool {
    let Ok(repo) = normalize_repo(&c.repository) else {
        return false;
    };
    approvals.iter().any(|a| {
        a.license_reviewed
            && valid_pin(&a.commit)
            && a.commit.eq_ignore_ascii_case(&c.commit)
            && normalize_repo(&a.repository).is_ok_and(|r| r == repo)
            && a.entrypoint
                .as_ref()
                .is_none_or(|path| path == &c.entrypoint)
    })
}
/// Advisory route assessment before acquisition or execution. A source
/// approval supplies license review, not proof of source bytes, interface,
/// dependency closure, independent contract review or a local runtime.
fn discovery_adapter_assessment(
    c: &ProcessGitCandidate,
    approvals: &[ReviewedSourceApproval],
) -> Value {
    use composer_integration::{
        AdapterCandidate, AdapterEvidence, AdapterKind, AdapterLanguage, AdapterPolicy,
        select_adapter,
    };
    let source = match c.language.as_str() {
        "Python" => AdapterLanguage::Python,
        "JavaScript" => AdapterLanguage::JavaScript,
        _ => AdapterLanguage::Other,
    };
    // Rust owns the existing JSON orchestration boundary; the downstream
    // component language is not inferred from a candidate in isolation.
    let evidence = AdapterEvidence {
        reviewed_license: approved(c, approvals),
        ..AdapterEvidence::default()
    };
    let candidates = [
        AdapterKind::ProcessBridge,
        AdapterKind::Ffi,
        AdapterKind::NativeImport,
        AdapterKind::WebAssembly,
        AdapterKind::Api,
    ]
    .map(|kind| AdapterCandidate {
        kind,
        source,
        target: AdapterLanguage::Rust,
        evidence,
    });
    let plan = select_adapter(
        &candidates,
        AdapterPolicy {
            offline_only: true,
            allow_in_process: false,
        },
    )
    .expect("five distinct routes for one source/boundary pair");
    json!({"plan":plan,"existing_supported_route": if source==AdapterLanguage::Other {
        Value::Null
    } else {json!("process_bridge")},
        "exact_source_license_approval":evidence.reviewed_license,
        "evidence_scope":"discovery_metadata_only",
        "execution_authorized":false,"integration_verified":false})
}
fn eligible_candidates<'a>(
    pool: &'a [ProcessGitCandidate],
    approvals: &[ReviewedSourceApproval],
    used: &BTreeSet<String>,
    rejected: &BTreeSet<usize>,
) -> Vec<(usize, &'a ProcessGitCandidate)> {
    pool.iter()
        .enumerate()
        .filter(|(j, c)| {
            !rejected.contains(j)
                && approved(c, approvals)
                && normalize_repo(&c.repository).is_ok_and(|k| !used.contains(&k))
        })
        .collect()
}
fn choose_eligible_candidate<'a>(
    provider: &dyn CompositionModel,
    purpose: &str,
    eligible: &[(usize, &'a ProcessGitCandidate)],
    candidates: Vec<Value>,
) -> Result<((usize, &'a ProcessGitCandidate), bool), String> {
    crate::candidate_choice::choose_singleton_or_else(
        eligible,
        || {
            let chosen = crate::assisted::retry_json::<Choice, _>(
                provider,
                crate::unified_construction::SELECT_STAGE,
                json!({"purpose":purpose,"candidates":candidates}),
                |c| match c.candidate_id {
                    None => Ok(None),
                    Some(id) => eligible
                        .iter()
                        .find(|(j, _)| id == format!("candidate-{j}"))
                        .copied()
                        .map(Some)
                        .ok_or("invalid discovered candidate".into()),
                },
            )?;
            if let Some(chosen) = chosen {
                return Ok((chosen, false));
            }
            // An explicit null is advisory abstention, not an admission decision.
            // Rank only the exact already-eligible set; deterministic ties preserve
            // the original discovery index. Caller must still pass materialization
            // and all independent contracts within the existing three-attempt bound.
            eligible
                .iter()
                .copied()
                .max_by_key(|(index, c)| {
                    (
                        discovery_relevance::match_score(
                            purpose,
                            (&c.repository, &c.entrypoint, &c.description),
                        ),
                        std::cmp::Reverse(*index),
                    )
                })
                .map(|chosen| (chosen, true))
                .ok_or("no eligible discovered candidate".into())
        },
        "no eligible discovered candidate".into(),
    )
}

fn validate_reviewed_bundles(
    bundles: &[ReviewedSourceBundle],
    approvals: &[ReviewedSourceApproval],
) -> Result<(), String> {
    if bundles.len() > approvals.len() || bundles.len() > 32 {
        return Err("offline source bundle inventory exceeds approvals".into());
    }
    let mut seen = BTreeSet::new();
    for b in bundles {
        let repo = normalize_repo(&b.repository)?;
        if !valid_pin(&b.commit)
            || !valid_pin(&b.tree)
            || b.sha256.len() != 64
            || !b
                .sha256
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || !b.path.is_absolute()
            || !seen.insert((
                repo.clone(),
                b.commit.to_ascii_lowercase(),
                b.entrypoint.clone(),
            ))
            || !approvals.iter().any(|a| {
                a.license_reviewed
                    && a.commit.eq_ignore_ascii_case(&b.commit)
                    && normalize_repo(&a.repository).is_ok_and(|r| r == repo)
                    && a.entrypoint.as_deref() == Some(b.entrypoint.as_str())
            })
        {
            return Err(
                "offline bundle requires unique exact reviewed source, tree and SHA-256".into(),
            );
        }
    }
    Ok(())
}

fn reviewed_bundle<'a>(
    candidate: &ProcessGitCandidate,
    bundles: &'a [ReviewedSourceBundle],
) -> Option<&'a ReviewedSourceBundle> {
    let repo = normalize_repo(&candidate.repository).ok()?;
    bundles.iter().find(|b| {
        normalize_repo(&b.repository).is_ok_and(|r| r == repo)
            && b.commit.eq_ignore_ascii_case(&candidate.commit)
            && b.entrypoint == candidate.entrypoint
    })
}

fn validate_request(r: &DiscoveredGraphRequest) -> Result<(), String> {
    if !(2..=5).contains(&r.slots.len())
        || r.requirement.trim().is_empty()
        || r.requirement.len() > 8192
        || r.approved_sources.len() > 32
        || r.excluded_owners.len() > 32
    {
        return Err("invalid discovery graph request".into());
    }
    if r.approved_sources.iter().any(|a| {
        normalize_repo(&a.repository).is_err()
            || !valid_pin(&a.commit)
            || !a.license_reviewed
            || a.entrypoint.as_deref().is_some_and(|path| {
                !composer_integration::valid_python_entry(path)
                    && !composer_integration::valid_javascript_entry(path)
                    && !matches!(path, "main.mjs" | "index.mjs")
            })
    }) {
        return Err("invalid source approval; exact commit and license review required".into());
    }
    validate_reviewed_bundles(&r.reviewed_bundles, &r.approved_sources)?;
    if r.slots.iter().any(|s| {
        s.interface.description.trim().is_empty()
            || s.interface.description.len() > 512
            || s.required_language
                .as_deref()
                .is_some_and(|l| !matches!(l, "Python" | "JavaScript"))
    }) {
        return Err("invalid discovery slot description".into());
    }
    Ok(())
}
// Search alternatives remain bounded and derive from the model's original
// capability queries; they never name or authorize a repository themselves.
fn process_search_queries(inferred: &crate::InferredComponentQuery) -> Vec<String> {
    let mut queries = Vec::new();
    for raw in std::iter::once(&inferred.query).chain(inferred.capability.search_queries.iter()) {
        let q = raw.trim().replace('-', " ");
        if !(2..=64).contains(&q.len())
            || !q
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b' ' || b == b'_')
        {
            continue;
        }
        if !queries.iter().any(|s: &String| s.eq_ignore_ascii_case(&q)) {
            queries.push(q);
        }
        if queries.len() == 3 {
            break;
        }
    }
    queries
}
// Search context uses only the reviewed interface, never independent cases,
// source approvals, or runtime identities. Preserve the established unary
// route; multi-field components need more than a generic operation label.
fn contract_search_purpose(interface: &ReviewedProcessInterface, purpose: &str) -> String {
    if interface.input.len() == 1 && interface.output.len() == 1 {
        return purpose.to_owned();
    }
    let bounded = |value: &str, limit: usize| {
        let mut result = String::new();
        for c in value.chars().filter(|c| !c.is_control()) {
            if result.len() + c.len_utf8() > limit {
                break;
            }
            result.push(c);
        }
        result
    };
    let mut context = bounded(purpose, 192);
    for (direction, fields) in [("input", &interface.input), ("output", &interface.output)] {
        context.push_str(if direction == "input" {
            "; inputs: "
        } else {
            "; outputs: "
        });
        // Reserve room for both directions even when one has many fields.
        let mut summary = String::new();
        for field in fields {
            let kind = match field.kind {
                composer_integration::ApiScalar::Text => "text",
                composer_integration::ApiScalar::Integer => "integer",
                composer_integration::ApiScalar::Boolean => "boolean",
            };
            let entry = format!(
                "{} {} {}; ",
                bounded(&field.name, 32),
                kind,
                bounded(&field.description, 48)
            );
            if summary.len() + entry.len() > 140 {
                break;
            }
            summary.push_str(&entry);
        }
        context.push_str(&summary);
    }
    context
}
fn infer_slot_queries(
    provider: &dyn CompositionModel,
    slot: &DiscoverySlot,
    purpose: &str,
) -> Result<Vec<String>, String> {
    let contract_purpose = contract_search_purpose(&slot.interface, purpose);
    let mut queries = if let Some(language) = slot.required_language.as_deref() {
        let language = if language == "Python" {
            "python"
        } else {
            "javascript"
        };
        let mut exact = crate::registry_polyglot::infer_graph_registry_names(
            provider,
            language,
            &contract_purpose,
        )
        .unwrap_or_default();
        // Preserve the existing descriptive discovery route as a fallback.
        // An architecture inference failure must not discard exact names.
        if let Ok(inferred) = crate::infer_reviewed_component_query(provider, &contract_purpose) {
            for q in process_search_queries(&inferred) {
                if !exact
                    .iter()
                    .any(|name| name.replace('-', " ").eq_ignore_ascii_case(&q))
                {
                    exact.push(q);
                }
            }
        }
        exact
    } else {
        let inferred = crate::infer_reviewed_component_query(provider, &contract_purpose)?;
        process_search_queries(&inferred)
    };
    // Predicate phrasing often corresponds to a registry utility name.
    // Derived only from an explicit requirement, never an oracle value.
    if let Some((_, predicate)) = purpose.to_ascii_lowercase().rsplit_once(" is ")
        && (2..=24).contains(&predicate.len())
        && predicate.bytes().all(|b| b.is_ascii_alphabetic())
    {
        let q = format!("is {predicate}");
        if !queries.iter().any(|s| s.eq_ignore_ascii_case(&q)) {
            queries.insert(0, q);
        }
    }
    if let Some(language) = slot.required_language.as_deref() {
        queries = discovery_query_recovery::language_bound_recovery_queries(
            purpose,
            &slot.interface.description,
            language,
            queries,
        );
    } else {
        queries.truncate(7);
    }
    if slot.interface.input.len() != 1 || slot.interface.output.len() != 1 {
        queries = discovery_query_recovery::multifield_grounded_queries(
            &slot.interface.description,
            slot.required_language.as_deref(),
            queries,
        );
    }
    Ok(queries)
}
fn bound_search_purposes(
    plan: &composer_core::ArchitecturePlan,
    assignments: &std::collections::BTreeMap<String, usize>,
    slot_count: usize,
) -> Result<Vec<String>, String> {
    plan.validate().map_err(|e| e.to_string())?;
    let mut purposes = vec![None; slot_count];
    let mut count = 0;
    for node in plan
        .subsystems
        .iter()
        .filter(|n| n.id.starts_with("inferred-"))
    {
        count += 1;
        let i = assignments
            .get(&node.id)
            .ok_or("unbound inferred discovery capability")?;
        let target = purposes
            .get_mut(*i)
            .ok_or("discovery slot outside bounds")?;
        if target.is_some() || node.purpose.trim().is_empty() || node.purpose.len() > 512 {
            return Err("duplicate or invalid inferred discovery purpose".into());
        }
        *target = Some(node.purpose.clone());
    }
    if assignments.len() != count || count != slot_count {
        return Err("incomplete inferred discovery coverage".into());
    }
    purposes
        .into_iter()
        .map(|p| p.ok_or("missing discovery purpose".into()))
        .collect()
}

#[path = "discovery_diversity.rs"]
mod discovery_diversity;

#[path = "discovery_relevance.rs"]
mod discovery_relevance;

#[path = "discovery_query_recovery.rs"]
mod discovery_query_recovery;

fn rank_review_candidates(purpose: &str, pool: &mut Vec<ProcessGitCandidate>) {
    let metadata = pool
        .iter()
        .map(|c| {
            (
                c.repository.as_str(),
                c.entrypoint.as_str(),
                c.description.as_str(),
            )
        })
        .collect::<Vec<_>>();
    let indices = discovery_relevance::ranked_indices(purpose, &metadata);
    *pool = indices.into_iter().map(|i| pool[i].clone()).collect();
}

#[derive(Default)]
struct RegistryRecoveryBudget {
    visited: BTreeSet<String>,
}

// A single per-slot budget is shared across incremental and final recovery.
// Only exact already-discovered repository/entrypoint pairs can be recovered.
fn recover_registry_candidates_scoped(
    purpose: &str,
    pool: &[ProcessGitCandidate],
    approvals: &[ReviewedSourceApproval],
    budget: &mut RegistryRecoveryBudget,
    reviewed_only: bool,
    mut lookup: impl FnMut(&str) -> Vec<ProcessGitCandidate>,
) -> Vec<ProcessGitCandidate> {
    let mut ranked = pool.to_vec();
    rank_review_candidates(purpose, &mut ranked);
    // Prioritize registry probes for repositories already discovered whose
    // distinct release revision was explicitly reviewed. This only orders
    // existing metadata: the release must still match the discovered repo,
    // entrypoint, registry evidence and exact admission pin.
    let reviewed_alternate = |candidate: &ProcessGitCandidate| {
        approvals.iter().any(|approval| {
            approval.license_reviewed
                && valid_pin(&approval.commit)
                && !approval.commit.eq_ignore_ascii_case(&candidate.commit)
                && normalize_repo(&approval.repository)
                    .ok()
                    .zip(normalize_repo(&candidate.repository).ok())
                    .is_some_and(|(reviewed, discovered)| reviewed == discovered)
        })
    };
    ranked.sort_by_key(|candidate| !reviewed_alternate(candidate));
    let mut seen = pool.iter().map(candidate_identity).collect::<BTreeSet<_>>();
    let mut recovered = Vec::new();
    for c in ranked {
        if budget.visited.len() >= 2 {
            break;
        }
        if (reviewed_only && !reviewed_alternate(&c))
            || c.language != "JavaScript"
            || discovery_relevance::match_score(
                purpose,
                (&c.repository, &c.entrypoint, &c.description),
            ) == 0
        {
            continue;
        }
        let Ok(repo) = GitHubRepository::parse(&c.repository) else {
            continue;
        };
        let key = repo.clone_url.to_ascii_lowercase();
        let query = repo.name.replace(['-', '_'], " ");
        if !(2..=64).contains(&query.len())
            || !query
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b' ')
            || !budget.visited.insert(key.clone())
        {
            continue;
        }
        for release in lookup(&query).into_iter().take(3) {
            if release.language == "JavaScript"
                && valid_pin(&release.commit)
                && normalize_repo(&release.repository).ok().as_deref() == Some(key.as_str())
                && pool.iter().any(|original| {
                    original.language == "JavaScript"
                        && normalize_repo(&original.repository).ok().as_deref()
                            == Some(key.as_str())
                        && original.entrypoint == release.entrypoint
                })
                && seen.insert(candidate_identity(&release))
            {
                recovered.push(release);
            }
        }
    }
    recovered
}

#[cfg(test)]
fn recover_registry_candidates(
    purpose: &str,
    pool: &[ProcessGitCandidate],
    approvals: &[ReviewedSourceApproval],
    lookup: impl FnMut(&str) -> Vec<ProcessGitCandidate>,
) -> (Vec<ProcessGitCandidate>, usize) {
    let mut budget = RegistryRecoveryBudget::default();
    let recovered =
        recover_registry_candidates_scoped(purpose, pool, approvals, &mut budget, false, lookup);
    (recovered, budget.visited.len())
}

fn lookup_registry_release(
    query: &str,
    r: &DiscoveredGraphRequest,
    counts: &mut DiscoveryRejections,
    hints: &mut Vec<composer_integration::NpmReleaseTagHint>,
    errors: &mut usize,
) -> Vec<ProcessGitCandidate> {
    discover_npm_process_git_with_reviewed_tags(
        query,
        3,
        &r.excluded_owners,
        counts,
        &|repo, pin| {
            r.approved_sources.iter().any(|a| {
                a.license_reviewed
                    && valid_pin(&a.commit)
                    && a.commit.eq_ignore_ascii_case(pin)
                    && normalize_repo(&a.repository)
                        .ok()
                        .zip(normalize_repo(repo).ok())
                        .is_some_and(|(a, b)| a == b)
            })
        },
        hints,
    )
    .unwrap_or_else(|_| {
        *errors += 1;
        vec![]
    })
}

fn reviewed_context_candidates(
    query: &str,
    r: &DiscoveredGraphRequest,
    counts: &mut DiscoveryRejections,
    hints: &mut Vec<composer_integration::NpmReleaseTagHint>,
) -> Result<Vec<ProcessGitCandidate>, VerifiedRustError> {
    let matches_repo = |a: &ReviewedSourceApproval, repo: &str| {
        a.license_reviewed
            && valid_pin(&a.commit)
            && normalize_repo(&a.repository)
                .ok()
                .zip(normalize_repo(repo).ok())
                .is_some_and(|(left, right)| left == right)
    };
    let rows = composer_integration::discover_reviewed_npm_process_git_context(
        query,
        3,
        &r.excluded_owners,
        counts,
        &|repo, pin| {
            r.approved_sources
                .iter()
                .any(|a| matches_repo(a, repo) && a.commit.eq_ignore_ascii_case(pin))
        },
        hints,
        &|repo| r.approved_sources.iter().any(|a| matches_repo(a, repo)),
    )?;
    Ok(rows
        .into_iter()
        .filter(|c| approved(c, &r.approved_sources))
        .collect())
}

fn callable_observations(
    interface: &ReviewedProcessInterface,
    purpose: &str,
    apis: &[composer_integration::PublicUnaryApi],
) -> Vec<Value> {
    if interface.input.len() != 1 || interface.output.len() != 1 {
        return vec![];
    }
    let kind = |k| match k {
        composer_integration::ApiScalar::Text => "text",
        composer_integration::ApiScalar::Integer => "integer",
        composer_integration::ApiScalar::Boolean => "boolean",
    };
    let mut rows = apis.iter().map(|api| json!({
        "symbol":api.symbol, "observed_input":api.input, "observed_output":api.output,
        "type_evidence": discovery_relevance::unary_type_evidence(
            kind(interface.input[0].kind), kind(interface.output[0].kind), &api.input, &api.output),
        "declared_name":api.declared_name,
        "callable_name_match_score":discovery_relevance::callable_name_score(purpose, &api.symbol)
            .max(api.declared_name.as_deref().map_or(0, |name|
                discovery_relevance::callable_name_score(purpose, name))),
        "behavior_verified":false
    })).collect::<Vec<_>>();
    rows.sort_by_key(|row| {
        std::cmp::Reverse(discovery_relevance::callable_review_priority(
            std::iter::once((
                row["type_evidence"]
                    .as_str()
                    .unwrap_or("contradictory_type"),
                row["callable_name_match_score"].as_u64().unwrap_or(0),
            )),
        ))
    });
    rows.truncate(16);
    rows
}
// Observed parameter counts and names are advisory syntax, not a callable
// binding or proof of output shape. Keep all candidates for review.
fn multi_argument_observations(
    interface: &ReviewedProcessInterface,
    purpose: &str,
    declarations: &[composer_intelligence::MultiArgumentCallable],
) -> Vec<Value> {
    let arity = interface.input.len();
    let mut rows = declarations.iter().map(|decl| {
        json!({
            "symbol":decl.symbol, "parameters":decl.parameters,
            "required_parameters":decl.required_parameters, "line":decl.line,
            "arity_plausible": decl.required_parameters <= arity && arity <= decl.parameters.len(),
            "callable_name_match_score": discovery_relevance::match_score(purpose, ("", &decl.symbol, "")),
            "field_name_matches": interface.input.iter().filter(|f|
                decl.parameters.iter().any(|p| p.eq_ignore_ascii_case(&f.name))).count(),
            "export_verified":false,"behavior_verified":false
        })
    }).collect::<Vec<_>>();
    rows.sort_by_key(|row| std::cmp::Reverse(multi_argument_priority(std::slice::from_ref(row))));
    rows.truncate(16);
    rows
}

fn multi_argument_priority(rows: &[Value]) -> (u64, u64) {
    rows.iter()
        .filter(|row| row["arity_plausible"] == true)
        .map(|row| {
            (
                row["callable_name_match_score"].as_u64().unwrap_or(0),
                row["field_name_matches"].as_u64().unwrap_or(0),
            )
        })
        .max()
        .unwrap_or_default()
}
fn callable_rank(rows: &[Value]) -> u8 {
    if rows.iter().any(|r| {
        r["type_evidence"] == "declared_compatible"
            && r["callable_name_match_score"].as_u64().unwrap_or(0) > 0
    }) {
        3
    } else if rows
        .iter()
        .any(|r| r["type_evidence"] == "declared_compatible")
    {
        2
    } else if rows.iter().any(|r| r["type_evidence"] == "unknown_type") {
        1
    } else {
        0
    }
}
fn candidate_identity(c: &ProcessGitCandidate) -> (String, String, String) {
    (
        c.repository.to_ascii_lowercase(),
        c.commit.to_ascii_lowercase(),
        c.entrypoint.clone(),
    )
}

type ProtocolCache = InspectionCache<ProcessProtocolHint>;

fn inspect_protocol(
    cache: &mut ProtocolCache,
    c: &ProcessGitCandidate,
) -> Result<ProcessProtocolHint, VerifiedRustError> {
    cache.inspect(
        (&c.repository, &c.commit, &c.language, &c.entrypoint),
        || crate::construction_timing::measure("pinned_source_inspection", || c.inspect_protocol()),
    )
}

fn gap_diagnostic(e: GapEvidence) -> Value {
    json!({"decision": assess_gap(e).label(),
        "component_preflight_verified": e.verified, "eligible_remaining": e.eligible_remaining,
        "search_uncertain": e.search_uncertain, "source_review_blocked": e.review_blocked,
        "dependency_blocked": e.dependency_blocked, "execution_uncertain": e.execution_uncertain,
        "bounded_search_complete": e.bounded_search_complete,
        "generation_authorized": false, "global_absence_proven": false})
}

struct DiscoveryResult {
    pools: Vec<Vec<ProcessGitCandidate>>,
    diagnostics: Vec<Value>,
    gap_evidence: Vec<GapEvidence>,
}

// Keep at least half the currently remaining advisory allowance for the
// subsequent GitHub route. Construction runs without a nested deadline.
// Partial results are retained, but exhaustion is explicitly reported.
fn registry_route_budget<T>(advisory: bool, search: impl FnOnce() -> T) -> (T, bool) {
    let nested = if advisory {
        composer_integration::PublicMetadataBudget::remaining()
            .map(|remaining| composer_integration::PublicMetadataBudget::start(remaining / 2))
    } else {
        None
    };
    let result = search();
    let exhausted = nested.is_some() && composer_integration::PublicMetadataBudget::exhausted();
    drop(nested);
    (result, exhausted)
}

fn advisory_report_partial(diagnostics: &[Value], empty_pool: bool) -> bool {
    empty_pool
        || diagnostics.iter().any(|d| {
            d["metadata_budget_exhausted"] == true
                || d["query_inference_failed"] == true
                || d["search_incomplete"] == true
                || d["search_failures"].as_u64().is_some_and(|n| n > 0)
        })
}

fn discover(
    provider: &dyn CompositionModel,
    r: &DiscoveredGraphRequest,
    purposes: Option<&[String]>,
    cache: &mut ProtocolCache,
) -> Result<DiscoveryResult, String> {
    validate_request(r)?;
    let advisory = purposes.is_none();
    // Separate metadata allotment per slot; model inference has its own
    // provider timeout and is deliberately not included in this budget.
    let metadata_ms = if advisory {
        match std::env::var("COMPOSER_DISCOVERY_SLOT_METADATA_MS") {
            Ok(value) => value
                .parse::<u64>()
                .ok()
                .filter(|n| (1..=120_000).contains(n))
                .ok_or("invalid discovery slot metadata budget")?,
            Err(std::env::VarError::NotPresent) => 20_000,
            Err(_) => return Err("invalid discovery slot metadata budget".into()),
        }
    } else {
        0
    };
    let mut pools = vec![];
    let mut diagnostics = vec![];
    let mut gap_evidence = vec![];
    for (i, slot) in r.slots.iter().enumerate() {
        let initial_hits = cache.hits();
        let purpose = purposes
            .and_then(|p| p.get(i))
            .map(String::as_str)
            .unwrap_or(&slot.interface.description);
        provider.construction_scope(&format!("public-process-search:{i}"));
        // Search inference sees only the capability requirement, not the
        // independent cases, licenses, repository pins or expected values.
        let mut pool = vec![];
        let mut errors = 0;
        let mut incomplete_search = false;
        let mut registry_route_exhaustions = 0usize;
        let mut pypi_counts = DiscoveryRejections::new();
        let mut github_counts = DiscoveryRejections::new();
        let mut npm_counts = DiscoveryRejections::new();
        let mut tag_hints = Vec::new();
        let mut protocol_rejected = 0usize;
        let mut registry_budget = RegistryRecoveryBudget::default();
        let mut registry_recovered_candidates = 0usize;
        let mut callable_evidence = std::collections::BTreeMap::new();
        let mut behavior_findings = std::collections::BTreeMap::new();
        let mut semantic_evidence = std::collections::BTreeMap::new();
        let mut multi_argument_evidence = std::collections::BTreeMap::new();
        let advisory_unary = r.approved_sources.is_empty()
            && slot.interface.input.len() == 1
            && slot.interface.output.len() == 1;

        let kind = |k| match k {
            composer_integration::ApiScalar::Text => "text",
            composer_integration::ApiScalar::Integer => "integer",
            composer_integration::ApiScalar::Boolean => "boolean",
        };
        let _entrypoint_intent = (advisory && advisory_unary).then(|| {
            composer_integration::scoped_entrypoint_contract(
                purpose,
                kind(slot.interface.input[0].kind),
                kind(slot.interface.output[0].kind),
                &slot.interface.output[0].name,
                &r.requirement,
            )
        });
        let mut query_count = 0usize;
        let mut attempted_queries = Vec::new();
        let mut seen = BTreeSet::new();
        // A structured unary contract supports cheap, reproducible retrieval.
        // Preserve model inference for underspecified and construction requests.
        let grounded_description = if advisory_unary {
            discovery_query_recovery::description_recovery_query(
                &slot.interface.description,
                &slot.interface.input[0].name,
                &slot.interface.output[0].name,
            )
        } else {
            None
        };
        let acquisition = if advisory && advisory_unary {
            slot.required_language.as_deref().and_then(|lang| {
                discovery_query_recovery::acquisition_plan(
                    purpose,
                    &slot.interface.input[0].name,
                    &slot.interface.output[0].name,
                    lang,
                )
            })
        } else {
            None
        };
        let inferred = if let Some(plan) = &acquisition {
            Ok(plan.registry_queries.clone())
        } else if advisory && grounded_description.is_some() {
            // No generic name inference should consume the grounded route.
            Ok(vec![])
        } else {
            crate::construction_timing::discovery_span("infer_slot_queries", i, 0, || {
                infer_slot_queries(provider, slot, purpose)
            })
        };
        let mut queries = match inferred {
            Ok(queries) => queries,
            Err(error) if !advisory => {
                return Err(format!(
                    "slot {i}: discovery query inference failed; gap_diagnostic={}; {error}",
                    gap_diagnostic(GapEvidence {
                        search_uncertain: true,
                        ..GapEvidence::default()
                    })
                ));
            }
            Err(_) => {
                // Advisory failure must not starve subsequent slots.
                diagnostics.push(json!({"slot":i,"query_inference_failed":true,"metadata_budget_exhausted":false,
                    "eligible_candidates":0,"capability_gap":gap_diagnostic(GapEvidence{search_uncertain:true,..GapEvidence::default()})}));
                pools.push(vec![]);
                gap_evidence.push(GapEvidence {
                    search_uncertain: true,
                    ..GapEvidence::default()
                });
                continue;
            }
        };
        let metadata_start = std::time::Instant::now();
        let _metadata_budget = advisory.then(|| {
            composer_integration::PublicMetadataBudget::start(std::time::Duration::from_millis(
                metadata_ms,
            ))
        });
        let budget_exhausted =
            || advisory && composer_integration::PublicMetadataBudget::exhausted();
        let source_index_candidates = 0usize;
        let mut source_index_attempts = 0usize;
        let source_index_exhausted = false;
        let mut staged_diagnostics = serde_json::Value::Null;
        if let Some(plan) = &acquisition {
            let language = slot
                .required_language
                .as_deref()
                .expect("structured plan has language");
            match composer_integration::discover_staged_process_git(
                &plan.source_symbol,
                &plan.registry_queries,
                language,
                &r.excluded_owners,
                &mut github_counts,
            ) {
                Ok(report) => {
                    incomplete_search |= report.incomplete;
                    source_index_attempts = report.source_queries;
                    errors += report.collection_failures + report.inspection_failures;
                    staged_diagnostics = json!({"references":report.references,"distinct_repositories":report.distinct_repositories,
                        "registry_references":report.registry_references,"source_references":report.source_references,"source_queries":report.source_queries,"registry_queries":report.registry_queries,"repository_queries":report.repository_queries,
                        "inspected_repositories":report.inspected_repositories,"inspection_failures":report.inspection_failures,"inspection_waves":report.inspection_waves,"peak_workers":report.peak_workers,"exact_callable_candidates":report.exact_callable_candidates,"release_pinned_candidates":report.release_pinned_candidates,"uninspected_repositories":report.uninspected_repositories,"closure_observations":report.closure_observations,
                        "collection_failures":report.collection_failures,"collection_routes":report.collection_routes,"collection_peak_workers":report.collection_peak_workers,"collection_elapsed_ms":report.collection_elapsed_ms,"candidates":report.candidates.len(),"incomplete":report.incomplete});
                    for c in report.candidates {
                        if inspect_protocol(cache, &c).is_ok()
                            && seen.insert(candidate_identity(&c))
                        {
                            pool.push(c);
                        } else {
                            protocol_rejected += 1;
                        }
                    }
                }
                Err(_) => {
                    errors += 1;
                    incomplete_search = true;
                }
            }
            attempted_queries.push(json!({"query":plan.source_symbol,"staged_acquisition":true,"description_search":false}));
            query_count += 1;
        }
        // Reserve one of the existing eight recovery attempts for a different
        // search ordering, rather than repeatedly probing broad exact names.
        let description_query = if matches!(
            slot.required_language.as_deref(),
            Some("Python" | "JavaScript")
        ) && slot.interface.input.len() == 1
            && slot.interface.output.len() == 1
        {
            discovery_query_recovery::description_recovery_query(
                &slot.interface.description,
                &slot.interface.input[0].name,
                &slot.interface.output[0].name,
            )
        } else {
            None
        };
        let readme_predicate = if slot.required_language.as_deref() == Some("JavaScript")
            && slot.interface.input.len() == 1
            && slot.interface.output.len() == 1
        {
            discovery_query_recovery::literal_operation_query(&slot.interface.description)
                .filter(|q| q.starts_with("is "))
        } else {
            None
        };
        let context_query = if slot.required_language.as_deref() == Some("JavaScript")
            && !r.approved_sources.is_empty()
        {
            discovery_query_recovery::operation_context_query(&slot.interface.description)
        } else {
            None
        };
        queries.truncate(
            8 - usize::from(description_query.is_some())
                - usize::from(readme_predicate.is_some())
                - usize::from(context_query.is_some())
                - usize::from(acquisition.is_some()),
        );
        let accepts = |language: &str| {
            slot.required_language
                .as_deref()
                .is_none_or(|l| l == language)
        };
        let attempts = description_query
            .into_iter()
            .map(|query| (query, true))
            .chain(queries.into_iter().map(|query| (query, false)));
        let mut attempts = attempts.peekable();
        while let Some((query, description_search)) = attempts.next() {
            if budget_exhausted() {
                break;
            }
            query_count += 1;
            let query = query.replace('-', " ");
            attempted_queries.push(json!({"query":query,"description_search":description_search}));
            if !budget_exhausted() && accepts("Python") && !description_search {
                let (report, route_exhausted) = registry_route_budget(advisory, || {
                    crate::construction_timing::discovery_span(
                        "pypi_search",
                        i,
                        query_count,
                        || {
                            discover_pypi_process_git_with_rejections(
                                &query,
                                3,
                                &r.excluded_owners,
                                &mut pypi_counts,
                            )
                        },
                    )
                });
                registry_route_exhaustions += usize::from(route_exhausted);
                incomplete_search |= route_exhausted;
                match report {
                    Ok(candidates) => {
                        for c in candidates {
                            if seen.insert((
                                c.repository.to_ascii_lowercase(),
                                c.commit.clone(),
                                c.entrypoint.clone(),
                            )) {
                                pool.push(c);
                            }
                        }
                    }
                    Err(_) => errors += 1,
                }
            }
            if !budget_exhausted() && accepts("JavaScript") && !description_search {
                let (report, route_exhausted) = registry_route_budget(advisory, || {
                    crate::construction_timing::discovery_span("npm_search", i, query_count, || {
                        discover_npm_process_git_with_reviewed_tags(
                            &query,
                            3,
                            &r.excluded_owners,
                            &mut npm_counts,
                            &|repo, pin| {
                                r.approved_sources.iter().any(|a| {
                                    a.license_reviewed
                                        && valid_pin(&a.commit)
                                        && a.commit.eq_ignore_ascii_case(pin)
                                        && normalize_repo(&a.repository)
                                            .ok()
                                            .zip(normalize_repo(repo).ok())
                                            .is_some_and(|(a, b)| a == b)
                                })
                            },
                            &mut tag_hints,
                        )
                    })
                });
                registry_route_exhaustions += usize::from(route_exhausted);
                incomplete_search |= route_exhausted;
                match report {
                    Ok(candidates) => {
                        for c in candidates {
                            if seen.insert((
                                c.repository.to_ascii_lowercase(),
                                c.commit.clone(),
                                c.entrypoint.clone(),
                            )) {
                                pool.push(c);
                            }
                        }
                    }
                    Err(_) => errors += 1,
                }
            }
            for lang in ["Python", "JavaScript"] {
                if budget_exhausted() || !accepts(lang) {
                    continue;
                }
                let stage = if lang == "Python" {
                    "github_python_search"
                } else {
                    "github_javascript_search"
                };
                let github_slice = if advisory && pool.is_empty() && attempts.peek().is_some() {
                    composer_integration::PublicMetadataBudget::remaining()
                        .map(|left| composer_integration::PublicMetadataBudget::start(left * 2 / 3))
                } else {
                    None
                };
                let report =
                    crate::construction_timing::discovery_span(stage, i, query_count, || {
                        if description_search && lang == "JavaScript" {
                            composer_integration::discover_compact_javascript_description_git(
                                &query,
                                &r.excluded_owners,
                                &mut github_counts,
                            )
                        } else if description_search {
                            composer_integration::discover_recent_python_description_git(
                                &query,
                                3,
                                &r.excluded_owners,
                                &mut github_counts,
                            )
                        } else {
                            discover_public_process_git_with_rejections(
                                &query,
                                lang,
                                3,
                                &r.excluded_owners,
                                &mut github_counts,
                            )
                        }
                    });
                let github_slice_exhausted = github_slice.is_some()
                    && composer_integration::PublicMetadataBudget::exhausted();
                incomplete_search |= github_slice_exhausted;
                drop(github_slice);
                match report {
                    Ok(report) => {
                        incomplete_search |=
                            report.search_incomplete || report.inspection_failures > 0;
                        for candidate in report.candidates {
                            if seen.insert((
                                candidate.repository.to_ascii_lowercase(),
                                candidate.commit.clone(),
                                candidate.entrypoint.clone(),
                            )) {
                                pool.push(candidate);
                            }
                        }
                    }
                    Err(_) => errors += 1,
                }
            }
            // Filter before deciding whether search has enough candidates.
            let before = pool.len();
            pool.retain(|c| {
                inspect_protocol(cache, c).is_ok_and(|h| {
                    if advisory_unary {
                        behavior_findings.insert(
                            candidate_identity(c),
                            composer_integration::current_contract_findings(&h),
                        );
                        semantic_evidence.insert(
                            candidate_identity(c),
                            composer_integration::current_semantic_compatibility(&h),
                        );
                        callable_evidence.insert(
                            candidate_identity(c),
                            callable_observations(&slot.interface, purpose, &h.unary_apis),
                        );
                    }
                    h.direct_json_process_hint
                        || (h.library_export_marker && !h.stdin_marker && !h.stdout_marker)
                })
            });
            protocol_rejected += before - pool.len();
            if crate::construction_timing::discovery_trace_enabled() {
                crate::construction_timing::discovery_event(
                    json!({"phase":"checkpoint","stage":"protocol_filtered_pool",
                    "slot":i,"query_index":query_count,"partial":true,"execution_authorized":false,"behavior_verified":false,
                    "candidates":pool.iter().take(128).map(|c|json!({"repository":c.repository,"commit":c.commit,"language":c.language,"entrypoint":c.entrypoint})).collect::<Vec<_>>(),
                    "candidate_count":pool.len()}),
                );
            }
            // Once a relevant reviewed repository is observed, probe its exact
            // registry release immediately rather than exhaust unrelated queries.
            // No source is injected from the approval list; all recovery
            // identities and protocol checks remain mandatory.
            if !budget_exhausted()
                && accepts("JavaScript")
                && !r.approved_sources.is_empty()
                && !pool.iter().any(|c| approved(c, &r.approved_sources))
            {
                let recovered = recover_registry_candidates_scoped(
                    purpose,
                    &pool,
                    &r.approved_sources,
                    &mut registry_budget,
                    true,
                    |query| {
                        lookup_registry_release(
                            query,
                            r,
                            &mut npm_counts,
                            &mut tag_hints,
                            &mut errors,
                        )
                    },
                );
                registry_recovered_candidates += recovered.len();
                for c in recovered {
                    if inspect_protocol(cache, &c).is_ok_and(|h| {
                        h.direct_json_process_hint
                            || (h.library_export_marker && !h.stdin_marker && !h.stdout_marker)
                    }) {
                        if seen.insert((
                            c.repository.to_ascii_lowercase(),
                            c.commit.clone(),
                            c.entrypoint.clone(),
                        )) {
                            pool.push(c);
                        }
                    } else {
                        protocol_rejected += 1;
                    }
                }
            }
            // A single hit is not enough to establish a meaningful choice.
            // In the construction phase, search until an approved candidate
            // reappears or the original bounded query inventory is exhausted.
            let sufficient = if r.approved_sources.is_empty() && !advisory_unary {
                // Multi-field signatures are not yet proven by protocol markers.
                // Never let broad metadata matches exhaust the bounded search early.
                false
            } else if r.approved_sources.is_empty() {
                let repositories = pool
                    .iter()
                    .filter(|c| {
                        discovery_relevance::match_score(
                            purpose,
                            (&c.repository, &c.entrypoint, &c.description),
                        ) > 0
                            && (!advisory_unary
                                || behavior_findings
                                    .get(&candidate_identity(c))
                                    .is_some_and(Vec::is_empty))
                            && (!advisory_unary
                                || callable_evidence
                                    .get(&candidate_identity(c))
                                    .is_some_and(|rows| callable_rank(rows) >= 2))
                    })
                    .filter_map(|c| normalize_repo(&c.repository).ok())
                    .collect::<Vec<_>>();
                discovery_diversity::enough_distinct_repositories(
                    repositories.iter().map(String::as_str),
                )
            } else {
                pool.iter().any(|c| approved(c, &r.approved_sources))
            };
            if sufficient {
                break;
            }
        }
        // A named-predicate source slice is reserved independently of
        // compact-candidate diversity. This never admits an unreviewed pin.
        if let Some(query) = readme_predicate
            && !budget_exhausted()
        {
            query_count += 1;
            attempted_queries.push(
                json!({"query":query,"description_search":false,"source_readme_search":true}),
            );
            match crate::construction_timing::discovery_span(
                "github_readme_search",
                i,
                query_count,
                || {
                    composer_integration::discover_javascript_readme_predicate_git(
                        &query,
                        &r.excluded_owners,
                        &mut github_counts,
                    )
                },
            ) {
                Ok(report) => {
                    incomplete_search |= report.search_incomplete || report.inspection_failures > 0;
                    for c in report.candidates {
                        if seen.insert(candidate_identity(&c)) {
                            pool.push(c);
                        }
                    }
                }
                Err(_) => errors += 1,
            }
        }
        // Use the reserved context query only when ordinary discovery did
        // not find an approved candidate. Public results must still pass
        // immutable identity, protocol and exact entrypoint checks.
        if let Some(query) = context_query
            && !budget_exhausted()
            && !pool.iter().any(|c| approved(c, &r.approved_sources))
        {
            query_count += 1;
            attempted_queries.push(
                json!({"query":query,"description_search":false,"reviewed_registry_context":true}),
            );
            match crate::construction_timing::discovery_span(
                "reviewed_registry_context",
                i,
                query_count,
                || reviewed_context_candidates(&query, r, &mut npm_counts, &mut tag_hints),
            ) {
                Ok(rows) => {
                    for candidate in rows {
                        if seen.insert(candidate_identity(&candidate)) {
                            pool.push(candidate);
                        }
                    }
                }
                Err(_) => errors += 1,
            }
        }
        // Two additional same-repository registry probes at most. The
        // original Git identities remain available; no approval is transferred.
        let recovered = if !budget_exhausted() && accepts("JavaScript") {
            recover_registry_candidates_scoped(
                purpose,
                &pool,
                &r.approved_sources,
                &mut registry_budget,
                false,
                |query| {
                    lookup_registry_release(query, r, &mut npm_counts, &mut tag_hints, &mut errors)
                },
            )
        } else {
            vec![]
        };
        let registry_recovery_attempts = registry_budget.visited.len();
        registry_recovered_candidates += recovered.len();
        pool.extend(recovered);
        // Reject obvious script/plugin-shaped candidates unless direct JSON
        // protocol or plausible callable evidence exists. Metadata is advisory.
        let before = pool.len();
        pool.retain(|c| {
            inspect_protocol(cache, c).is_ok_and(|h| {
                if advisory_unary {
                    behavior_findings.insert(
                        candidate_identity(c),
                        composer_integration::current_contract_findings(&h),
                    );
                    semantic_evidence.insert(
                        candidate_identity(c),
                        composer_integration::current_semantic_compatibility(&h),
                    );
                    callable_evidence.insert(
                        candidate_identity(c),
                        callable_observations(&slot.interface, purpose, &h.unary_apis),
                    );
                }
                h.direct_json_process_hint
                    || (h.library_export_marker && !h.stdin_marker && !h.stdout_marker)
            })
        });
        protocol_rejected += before - pool.len();
        if r.approved_sources.is_empty() && !advisory_unary {
            for c in &pool {
                if let Ok(hint) = inspect_protocol(cache, c) {
                    multi_argument_evidence.insert(
                        candidate_identity(c),
                        multi_argument_observations(
                            &slot.interface,
                            purpose,
                            &hint.multi_argument_declarations,
                        ),
                    );
                }
            }
        }
        if r.approved_sources.is_empty() {
            rank_review_candidates(purpose, &mut pool);
            if advisory_unary {
                pool.sort_by_key(|c| {
                    std::cmp::Reverse(discovery_relevance::candidate_review_priority(
                        discovery_relevance::match_score(
                            purpose,
                            (&c.repository, &c.entrypoint, &c.description),
                        ),
                        callable_evidence
                            .get(&candidate_identity(c))
                            .into_iter()
                            .flatten()
                            .map(|r| {
                                (
                                    r["type_evidence"].as_str().unwrap_or(""),
                                    r["callable_name_match_score"].as_u64().unwrap_or(0),
                                )
                            }),
                    ))
                });
            } else {
                pool.sort_by_key(|c| {
                    std::cmp::Reverse(
                        multi_argument_evidence
                            .get(&candidate_identity(c))
                            .map_or((0, 0), |rows| multi_argument_priority(rows)),
                    )
                });
            }
        }
        if advisory && advisory_unary {
            // Stable demotion only: retain all alternatives and original pins.
            pool.sort_by_key(|c| {
                !behavior_findings
                    .get(&candidate_identity(c))
                    .is_some_and(Vec::is_empty)
            });
        }
        let relevance_evidence = pool
            .iter()
            .map(|c| {
                json!({
                    "repository":c.repository, "commit":c.commit,"entrypoint":c.entrypoint,
                    "metadata_match_score":discovery_relevance::match_score(purpose,
                        (&c.repository, &c.entrypoint, &c.description)),
                    "callable_observations":callable_evidence.get(&candidate_identity(c)),
                    "contract_static_findings":behavior_findings.get(&candidate_identity(c)),"semantic_compatibility":semantic_evidence.get(&candidate_identity(c)),
                    "multi_argument_observations":multi_argument_evidence.get(&candidate_identity(c)),
                    "declared_type_shortlist":advisory_unary && callable_evidence.get(&candidate_identity(c))
                        .is_some_and(|rows|callable_rank(rows)>=2),
                    "behavior_verified":false
                })
            })
            .collect::<Vec<_>>();
        let approved_count = pool
            .iter()
            .filter(|c| approved(c, &r.approved_sources))
            .count();
        let exhausted = budget_exhausted();
        let mut gap = GapEvidence {
            eligible_remaining: approved_count,
            search_uncertain: exhausted || incomplete_search || errors > 0 || protocol_rejected > 0,
            review_blocked: pool.len() > approved_count,
            bounded_search_complete: !exhausted
                && !incomplete_search
                && errors == 0
                && query_count > 0
                && pool.is_empty(),
            ..GapEvidence::default()
        };
        for (reason, count) in pypi_counts
            .iter()
            .chain(github_counts.iter())
            .chain(npm_counts.iter())
        {
            gap.observe_rejection(reason, *count);
        }
        gap_evidence.push(gap);
        diagnostics.push(
            json!({"capability_gap":gap_diagnostic(gap),"slot":i,"metadata_budget_ms":metadata_ms,"metadata_elapsed_ms":metadata_start.elapsed().as_millis(),"metadata_budget_exhausted":exhausted,"inferred_purpose":purpose,"reviewed_description":slot.interface.description,"contract_search_context":contract_search_purpose(&slot.interface,purpose),"attempted_queries":attempted_queries,"approved_candidates":approved_count,"queries_attempted":query_count,"search_failures":errors,"search_incomplete":incomplete_search,"registry_route_budget_exhaustions":registry_route_exhaustions,"registry_recovery_attempts":registry_recovery_attempts,"registry_recovered_candidates":registry_recovered_candidates,"source_index_attempts":source_index_attempts,"source_index_candidates":source_index_candidates,"source_index_exhausted":source_index_exhausted,"structured_acquisition":acquisition.is_some(),"staged_acquisition":staged_diagnostics,
            "pypi_rejections":pypi_counts,"github_rejections":github_counts,"npm_rejections":npm_counts,"npm_release_tag_review_hints":tag_hints,"semantic_rejections":0,"ranking_method":if advisory_unary {"ast_unary_type_tiers_then_name_or_metadata_evidence"} else if r.approved_sources.is_empty() {"advisory_multi_argument_declaration_then_metadata_overlap"} else {"bounded_metadata_term_overlap"},"ranking_evidence":relevance_evidence,
            "graph_protocol_rejections":protocol_rejected,"protocol_inspection_cache_hits":cache.hits()-initial_hits,"eligible_candidates":pool.len(),"distinct_repositories":pool.iter().filter_map(|c| normalize_repo(&c.repository).ok()).collect::<BTreeSet<_>>().len()}),
        );
        if pool.is_empty() && !advisory {
            return Err(format!(
                "no eligible public process metadata for slot {i}; search failures={errors}; discovery_diagnostics={}",
                json!(diagnostics)
            ));
        }
        pools.push(pool);
    }
    Ok(DiscoveryResult {
        pools,
        diagnostics,
        gap_evidence,
    })
}
pub fn discover_graph_component_candidates(
    provider: &dyn CompositionModel,
    r: &DiscoveredGraphRequest,
) -> Result<Value, String> {
    let mut cache = ProtocolCache::default();
    let (discovery, metadata_cache) = composer_integration::with_public_discovery_cache(|| {
        crate::construction_timing::measure("discovery", || discover(provider, r, None, &mut cache))
    });
    let DiscoveryResult {
        pools, diagnostics, ..
    } = discovery?;
    let partial = advisory_report_partial(&diagnostics, pools.iter().any(Vec::is_empty));
    Ok(
        json!({"discovery_only":true,"partial":partial,"execution_authorized":false,"behavior_verified":false,
        "source_license_review_required":true,"metadata_cache":metadata_cache,"discovery_diagnostics":diagnostics,"slots":pools.iter().enumerate().map(|(i,p)|json!({
            "slot":i,"description":r.slots[i].interface.description,"candidates":p,
            "protocol_preflight":p.iter().map(|c|json!({
                "repository":c.repository,"commit":c.commit,"entrypoint":c.entrypoint,
                "hint":inspect_protocol(&mut cache, c).ok(),
                "adapter_assessment":discovery_adapter_assessment(c,&r.approved_sources),
                "behavior_verified":false
            })).collect::<Vec<_>>()
        })).collect::<Vec<_>>(),
        "scope":"bounded public metadata and pinned source marker inspection; no source execution"}),
    )
}
/// A static preparation request, not an execution approval.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapsulePreparationRequest {
    pub report_sha256: String,
    pub slot: usize,
    pub candidate_index: usize,
    pub interface: ReviewedProcessInterface,
    pub output_root: PathBuf,
}

fn select_preparation_candidate(
    report: &[u8],
    req: &CapsulePreparationRequest,
) -> Result<ProcessGitCandidate, String> {
    use sha2::{Digest, Sha256};
    if report.len() > 2 * 1024 * 1024
        || format!("{:x}", Sha256::digest(report)) != req.report_sha256
    {
        return Err("discovery report digest mismatch or size exceeded".into());
    }
    let v: Value = serde_json::from_slice(report).map_err(|e| e.to_string())?;
    if v.get("partial").is_some_and(|p| p != false) {
        return Err("partial discovery report requires completed discovery".into());
    }
    if v["discovery_only"] != true
        || v["execution_authorized"] != false
        || v["behavior_verified"] != false
    {
        return Err("expected unprivileged discovery-only report".into());
    }
    let slots = v["slots"].as_array().ok_or("missing discovery slots")?;
    let mut matches = slots
        .iter()
        .filter(|s| s["slot"].as_u64() == Some(req.slot as u64));
    let slot = matches.next().ok_or("discovery slot missing")?;
    if matches.next().is_some() {
        return Err("duplicate discovery slot".into());
    }
    if slot["description"].as_str() != Some(req.interface.description.as_str()) {
        return Err("interface description does not match discovery slot".into());
    }
    let pool = slot["candidates"]
        .as_array()
        .ok_or("missing discovery candidates")?;
    if pool.len() > 128 {
        return Err("candidate inventory exceeds limit".into());
    }
    let c: ProcessGitCandidate = serde_json::from_value(
        pool.get(req.candidate_index)
            .ok_or("candidate index outside inventory")?
            .clone(),
    )
    .map_err(|e| e.to_string())?;
    if !valid_pin(&c.commit) || normalize_repo(&c.repository).is_err() {
        return Err("candidate requires exact public Git revision".into());
    }
    let entry = Path::new(&c.entrypoint);
    let language = match c.language.as_str() {
        "Python" => SourceLanguage::Python,
        "JavaScript" => SourceLanguage::JavaScript,
        _ => return Err("unsupported preparation language".into()),
    };
    if !entry
        .components()
        .all(|p| matches!(p, std::path::Component::Normal(_)))
        || SourceLanguage::from_path(entry) != Some(language)
        || !match language {
            SourceLanguage::Python => composer_integration::valid_python_entry(&c.entrypoint),
            _ => {
                entry.components().count() == 1
                    || composer_integration::valid_javascript_entry(&c.entrypoint)
            }
        }
    {
        return Err("invalid process entrypoint".into());
    }
    if pool
        .iter()
        .filter(|x| {
            x["repository"] == c.repository
                && x["commit"] == c.commit
                && x["language"] == c.language
                && x["entrypoint"] == c.entrypoint
        })
        .count()
        != 1
    {
        return Err("duplicate candidate identity".into());
    }
    if req.interface.description.trim().is_empty() || req.interface.description.len() > 512 {
        return Err("invalid interface description".into());
    }
    crate::inferred_polyglot_graph::validate_interface(&req.interface)?;
    Ok(c)
}

/// Read-only acquisition and static extraction into a new review bundle.
/// Never invokes a model, dependency installer, runtime or candidate code.
pub fn prepare_discovered_capsule(
    report: &[u8],
    req: &CapsulePreparationRequest,
) -> Result<Value, String> {
    let c = select_preparation_candidate(report, req)?;
    if !req.output_root.is_absolute() || req.output_root.exists() {
        return Err("preparation requires new absolute output destination".into());
    }
    let output = req
        .output_root
        .parent()
        .ok_or("missing output parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join(req.output_root.file_name().ok_or("missing output name")?);
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let stage = output
        .parent()
        .unwrap()
        .join(format!(".composer-prep-{}-{nonce}", std::process::id()));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let scratch = Scratch(stage);
    let repo = acquire_scoped_revision(&c.repository, &c.commit).map_err(|e| e.to_string())?;
    if repo.inventory_truncated || !repo.commit_sha.eq_ignore_ascii_case(&c.commit) {
        return Err("incomplete pinned checkout".into());
    }
    let entry = PathBuf::from(&c.entrypoint);
    let language = SourceLanguage::from_path(&entry).ok_or("unknown language")?;
    let analysis = analyze_repository(&repo.checkout_path).map_err(|e| e.to_string())?;
    if !analysis
        .files
        .iter()
        .any(|f| f.path == entry && f.language == language && !f.has_syntax_errors)
    {
        return Err("entrypoint not successfully analyzed".into());
    }
    let source = fs::read_to_string(repo.checkout_path.join(&entry)).map_err(|e| e.to_string())?;
    let (seeds, shortlist) =
        materialization_seeds(&analysis, &entry, language, &req.interface, &source)?;
    let capsule = scratch.0.join("capsule");
    create_feature_capsule(
        &analysis,
        &CapsuleOptions {
            capability_id: format!("prepared-process-{}", req.slot),
            description: req.interface.description.clone(),
            seed_symbol_ids: seeds,
            output_dir: capsule.clone(),
        },
    )
    .map_err(|e| e.to_string())?;
    let verified = verify_capsule(&capsule).map_err(|e| e.to_string())?;
    let m = &verified.manifest;
    if m.source_commit_sha.as_deref() != Some(repo.commit_sha.as_str())
        || m.source_tree_sha.as_deref() != Some(repo.tree_sha.as_str())
        || m.source_repository_url
            .as_deref()
            .and_then(|u| normalize_repo(u).ok())
            != Some(normalize_repo(&c.repository)?)
        || !m.included_source_files.contains(&entry)
        || m.license_evidence_files.is_empty()
    {
        return Err("capsule provenance, entrypoint or license evidence incomplete".into());
    }
    let result = json!({"preparation_only":true,"execution_authorized":false,"behavior_verified":false,
        "source_review_required":true,"review_granted":false,
        "discovery_binding":{"report_sha256":req.report_sha256,"slot":req.slot},
        "candidate":c,"candidate_index":req.candidate_index,"interface":req.interface,
        "capsule_root":output.join("capsule"),"capsule_manifest_sha256":verified.verification.manifest_sha256,
        "source_repository_url":m.source_repository_url,"source_commit_sha":m.source_commit_sha,"source_tree_sha":m.source_tree_sha,
        "verified_files":verified.verification.verified_files,"license_evidence_files":m.license_evidence_files,
        "callable_shortlist":shortlist,"unresolved_imports":m.external_or_unresolved_imports,
        "boundary_warnings":m.boundary_warnings,"scope":"static extraction only; interface, dependencies, runtime and independent contracts require review"});
    repo.close().map_err(|e| e.to_string())?;
    let after = verify_capsule(&capsule).map_err(|e| e.to_string())?;
    if after.verification.manifest_sha256 != verified.verification.manifest_sha256 {
        return Err("capsule changed during checkout cleanup".into());
    }
    fs::write(
        scratch.0.join("preparation.json"),
        serde_json::to_vec_pretty(&result).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if output.exists() {
        return Err("preparation output already exists".into());
    }
    fs::rename(&scratch.0, &output).map_err(|e| e.to_string())?;
    Ok(result)
}

fn materialization_seeds(
    analysis: &composer_intelligence::RepositoryGraph,
    entry: &Path,
    language: SourceLanguage,
    interface: &ReviewedProcessInterface,
    source: &str,
) -> Result<(Vec<String>, Vec<String>), String> {
    if language == SourceLanguage::Python
        && interface.input.len() == 1
        && interface.output.len() == 1
    {
        let apis =
            composer_integration::inspect_unary_source("Python", &entry.to_string_lossy(), source);
        let projected = crate::library_process::python_projection_symbols(
            interface,
            &entry.to_string_lossy(),
            source,
        );
        if !apis.is_empty() || !projected.is_empty() {
            let mut rows = callable_observations(interface, &interface.description, &apis);
            // Projection evidence is separate from a direct scalar match.
            rows.extend(projected.into_iter().map(|symbol| json!({
                "symbol":symbol, "type_evidence":"projection_candidate", "behavior_verified":false
            })));
            let mut seeds = Vec::new();
            let mut names = Vec::new();
            for row in rows {
                if row["type_evidence"] == "contradictory_type" {
                    continue;
                }
                let name = row["symbol"].as_str().ok_or("invalid callable inventory")?;
                let owner = name.split('.').next().ok_or("invalid callable owner")?;
                let matches = analysis
                    .symbols
                    .iter()
                    .filter(|sym| {
                        sym.file_path == entry
                            && sym.parent_symbol_id.is_none()
                            && sym.name == owner
                            && sym.kind
                                == if name.contains('.') {
                                    SymbolKind::Class
                                } else {
                                    SymbolKind::Function
                                }
                    })
                    .collect::<Vec<_>>();
                if matches.len() != 1 {
                    continue;
                }
                let id = &matches[0].id;
                if !seeds.contains(id) {
                    if seeds.len() >= 8 {
                        continue;
                    }
                    seeds.push(id.clone());
                }
                names.push(name.to_owned());
                if names.len() >= 16 {
                    break;
                }
            }
            if seeds.is_empty() {
                return Err("no compatible bounded Python callable seeds".into());
            }
            return Ok((seeds, names));
        }
    }
    // The cap applies to callable roots, not internal implementation helpers.
    // A direct syntactic default binding identifies a unique declaration even
    // in a large module. Preserve the complete source file and normal boundary
    // analysis; this is not an assertion of arity, safety or behavior.
    if language == SourceLanguage::JavaScript
        && let Some(name) = composer_intelligence::inspect_js_esm_default_binding(source)
            .or_else(|| composer_intelligence::inspect_js_commonjs_default_binding(source))
    {
        let matches = analysis
            .symbols
            .iter()
            .filter(|s| {
                s.file_path == entry
                    && s.parent_symbol_id.is_none()
                    && s.kind == SymbolKind::Function
                    && s.name == name
            })
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err("default export does not resolve to a unique top-level function".into());
        }
        // Preserve existing small-module behavior (including named exports).
        // The export-root recovery only applies when the existing cap fails.
        let total = analysis
            .symbols
            .iter()
            .filter(|s| {
                s.file_path == entry
                    && s.parent_symbol_id.is_none()
                    && matches!(s.kind, SymbolKind::Function | SymbolKind::Class)
            })
            .count();
        if total > 8 {
            return Ok((vec![matches[0].id.clone()], vec![name]));
        }
    }
    let seeds = analysis
        .symbols
        .iter()
        .filter(|s| {
            s.file_path == entry
                && s.parent_symbol_id.is_none()
                && matches!(s.kind, SymbolKind::Function | SymbolKind::Class)
                && (language != SourceLanguage::Python || !s.name.starts_with('_'))
        })
        .map(|s| s.id.clone())
        .take(9)
        .collect::<Vec<_>>();
    if seeds.is_empty() || seeds.len() > 8 {
        return Err("entrypoint must expose 1-8 top-level function/class symbols".into());
    }
    Ok((seeds, vec![]))
}

#[derive(Debug)]
struct MaterializationFailure {
    message: String,
    dependency_stage: bool,
}
impl From<String> for MaterializationFailure {
    fn from(message: String) -> Self {
        Self {
            message,
            dependency_stage: false,
        }
    }
}
impl From<&str> for MaterializationFailure {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

fn materialize(
    provider: &dyn CompositionModel,
    c: &ProcessGitCandidate,
    slot: usize,
    root: &Path,
    r: &DiscoveredGraphRequest,
    preflight_cases: &[PolyglotContractCase],
    cache: &mut ProtocolCache,
) -> Result<(PolyglotComponent, Option<Value>), MaterializationFailure> {
    if !approved(c, &r.approved_sources) {
        return Err("source commit not independently approved".into());
    }
    let language = match c.language.as_str() {
        "Python" => SourceLanguage::Python,
        "JavaScript" => SourceLanguage::JavaScript,
        _ => return Err("unsupported process language".into()),
    };
    let entry = PathBuf::from(&c.entrypoint);
    let valid_entry = entry
        .components()
        .all(|p| matches!(p, std::path::Component::Normal(_)))
        && if language == SourceLanguage::Python {
            composer_integration::valid_python_entry(&c.entrypoint)
        } else {
            entry.components().count() == 1
                || composer_integration::valid_javascript_entry(&c.entrypoint)
        };
    if !valid_entry || SourceLanguage::from_path(&entry) != Some(language) {
        return Err("invalid process entrypoint".into());
    }
    let repo = crate::construction_timing::measure("source_acquisition", || {
        if let Some(bundle) = reviewed_bundle(c, &r.reviewed_bundles) {
            // An explicitly reviewed offline input is authoritative for this
            // acquisition only. Corrupt or substituted bytes fail closed.
            acquire_scoped_bundle(
                &c.repository,
                &c.commit,
                &bundle.tree,
                &bundle.sha256,
                &bundle.path,
            )
        } else {
            acquire_scoped_revision(&c.repository, &c.commit)
        }
    })
    .map_err(|e| e.to_string())?;
    if !repo.commit_sha.eq_ignore_ascii_case(&c.commit) || repo.inventory_truncated {
        return Err("incomplete pinned checkout".into());
    }
    let analysis = crate::construction_timing::measure("source_analysis", || {
        analyze_repository(&repo.checkout_path)
    })
    .map_err(|e| e.to_string())?;
    if !analysis
        .files
        .iter()
        .any(|f| f.path == entry && f.language == language && !f.has_syntax_errors)
    {
        return Err("entrypoint not successfully analyzed".into());
    }
    let source = fs::read_to_string(repo.checkout_path.join(&entry)).map_err(|e| e.to_string())?;
    let (seeds, shortlist) = materialization_seeds(
        &analysis,
        &entry,
        language,
        &r.slots[slot].interface,
        &source,
    )?;
    let capsule = root.join(format!("component-{slot}"));
    create_feature_capsule(
        &analysis,
        &CapsuleOptions {
            capability_id: format!("discovered-process-{slot}"),
            description: r.slots[slot].interface.description.clone(),
            seed_symbol_ids: seeds,
            output_dir: capsule.clone(),
        },
    )
    .map_err(|e| e.to_string())?;
    let verified = verify_capsule(&capsule).map_err(|e| e.to_string())?;
    let m = &verified.manifest;
    if !m
        .source_commit_sha
        .as_deref()
        .is_some_and(|p| p.eq_ignore_ascii_case(&repo.commit_sha))
        || !m
            .source_tree_sha
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(&repo.tree_sha))
        || !m
            .source_repository_url
            .as_deref()
            .and_then(|u| normalize_repo(u).ok())
            .is_some_and(|u| normalize_repo(&c.repository).is_ok_and(|r| r == u))
        || m.license_evidence_files.is_empty()
        || !m.included_source_files.contains(&entry)
    {
        return Err("capsule provenance, license evidence or entrypoint incomplete".into());
    }
    // The capsule now contains the verified closure and provenance. Remove
    // acquisition scratch before any dependency provisioning or execution.
    repo.close().map_err(|e| e.to_string())?;
    let base = if language == SourceLanguage::Python {
        &r.python_image_id
    } else {
        &r.node_image_id
    };
    let provisioning = if let Some(config) = &r.manifest_provisioning {
        let (ecosystem, cache) = if language == SourceLanguage::Python {
            ("python", &config.python_cache)
        } else {
            ("npm", &config.npm_cache)
        };
        Some(
            crate::construction_timing::measure("dependency_provisioning", || {
                composer_integration::provision_verified_manifest(
                    &capsule,
                    &root.join(format!("provision-{slot}")),
                    ecosystem,
                    cache,
                    base,
                )
            })
            .map_err(|e| MaterializationFailure {
                message: e.to_string(),
                dependency_stage: true,
            })?,
        )
    } else {
        None
    };
    let runtime = provisioning
        .as_ref()
        .and_then(|p| p["runtime_image_id"].as_str())
        .unwrap_or(base);
    if inspect_protocol(cache, c)
        .is_ok_and(|h| !h.direct_json_process_hint && h.library_export_marker)
    {
        let mut symbols = analysis
            .symbols
            .iter()
            .filter(|s| {
                s.file_path == entry
                    && s.parent_symbol_id.is_none()
                    && s.kind == SymbolKind::Function
                    && (language != SourceLanguage::Python || !s.name.starts_with('_'))
            })
            .map(|s| s.name.clone())
            .collect::<Vec<_>>();
        if language == SourceLanguage::Python && r.slots[slot].interface.input.len() == 1 {
            let file = m
                .files
                .iter()
                .find(|f| {
                    f.file_kind == "source" && f.source_path.as_deref() == Some(entry.as_path())
                })
                .ok_or("missing verified callable source")?;
            let source = fs::read_to_string(verified.root.join(&file.capsule_path))
                .map_err(|e| e.to_string())?;
            symbols.extend(
                composer_integration::inspect_unary_source("Python", &c.entrypoint, &source)
                    .into_iter()
                    .filter(|api| api.symbol.contains('.'))
                    .map(|api| api.symbol),
            );
        }
        if !shortlist.is_empty() {
            symbols = shortlist;
        }
        provider.construction_scope(&format!("library-interface:{slot}"));
        let component = crate::library_process::prepare_library_process(
            provider,
            crate::library_process::LibraryProcessRequest {
                original: &capsule,
                derived: &root.join(format!("library-{slot}")),
                entry: &entry,
                language,
                symbols: &symbols,
                interface: &r.slots[slot].interface,
                runtime_image_id: runtime,
                cases: &r.slots[slot].contract_cases,
                preflight_cases: Some(preflight_cases),
            },
        )?;
        return Ok((component, provisioning));
    }
    Ok((
        PolyglotComponent {
            capsule_root: capsule,
            language,
            entrypoint: entry,
            runtime_image_id: runtime.to_string(),
            contract_cases: r.slots[slot].contract_cases.clone(),
        },
        provisioning,
    ))
}
// Project only caller-authored graph oracles into component contracts. Never
// infer expected values from the model or from the candidate's own outputs.
fn candidate_preflight_cases(
    slot: &DiscoverySlot,
    node: &composer_integration::PolyglotGraphNode,
    graph_cases: &[PolyglotPipelineCase],
) -> Result<Vec<PolyglotContractCase>, String> {
    // Match the isolated component runner's contract budget; refuse overflow.
    const MAX_CASES: usize = 32;
    if slot.contract_cases.len() > MAX_CASES || graph_cases.len() > MAX_CASES {
        return Err("candidate preflight contract budget exceeded".into());
    }
    let mut cases: Vec<PolyglotContractCase> = Vec::new();
    let mut add = |case: PolyglotContractCase| -> Result<(), String> {
        crate::inferred_polyglot_graph::shape(&case.input, &slot.interface.input)?;
        crate::inferred_polyglot_graph::shape(&case.expected_output, &slot.interface.output)?;
        if let Some(existing) = cases.iter().find(|c| c.input == case.input) {
            if existing.expected_output != case.expected_output {
                return Err("conflicting independent candidate contracts".into());
            }
            return Ok(());
        }
        if cases.len() >= MAX_CASES {
            return Err("candidate preflight contract budget exceeded".into());
        }
        cases.push(case);
        Ok(())
    };
    for case in &slot.contract_cases {
        add(case.clone())?;
    }
    let key = node.component.to_string();
    for case in graph_cases {
        let expected_output = case
            .expected_output
            .get(&key)
            .ok_or("missing independent node output")?
            .clone();
        let input = if node.depends_on.is_empty() {
            case.input
                .get(&key)
                .ok_or("missing independent root input")?
                .clone()
        } else {
            let mut fields = serde_json::Map::new();
            for field in &node.fields {
                let value = case
                    .expected_output
                    .get(field.predecessor.to_string())
                    .and_then(|v| v.get(&field.field))
                    .ok_or("missing independent predecessor field")?
                    .clone();
                if fields.insert(field.target.clone(), value).is_some() {
                    return Err("duplicate independent input binding".into());
                }
            }
            Value::Object(fields)
        };
        add(PolyglotContractCase {
            input,
            expected_output,
        })?;
    }
    Ok(cases)
}

pub fn construct_discovered_polyglot_graph(
    provider: &dyn CompositionModel,
    r: &DiscoveredGraphRequest,
) -> Result<Value, String> {
    validate_request(r)?;
    if r.approved_sources.is_empty()
        || !valid_image(&r.python_image_id)
        || !valid_image(&r.node_image_id)
        || r.graph_cases.is_empty()
        || r.slots.iter().any(|s| s.contract_cases.is_empty())
    {
        return Err("exact approved sources, pinned runtimes and independent component/graph contracts required".into());
    }
    if !r.output_root.is_absolute() || !r.target_root.is_dir() || r.output_root.exists() {
        return Err("invalid construction destination".into());
    }
    let parent = r
        .output_root
        .parent()
        .ok_or("missing output parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let destination = parent.join(r.output_root.file_name().ok_or("missing output name")?);
    let target = r.target_root.canonicalize().map_err(|e| e.to_string())?;
    if destination.starts_with(&target) || target.starts_with(&destination) {
        return Err("construction output overlaps reviewed target".into());
    }
    let interfaces = r
        .slots
        .iter()
        .map(|s| s.interface.clone())
        .collect::<Vec<_>>();
    crate::inferred_polyglot_graph::validate_interfaces(&interfaces)?;
    for slot in &r.slots {
        for case in &slot.contract_cases {
            crate::inferred_polyglot_graph::shape(&case.input, &slot.interface.input)?;
            crate::inferred_polyglot_graph::shape(&case.expected_output, &slot.interface.output)?;
        }
    }
    let acceptance = json!({"component_cases":r.slots.iter().map(|s| &s.contract_cases).collect::<Vec<_>>(),
        "graph_cases":r.graph_cases});
    crate::native_construction::construct_native(
        provider,
        &r.requirement,
        &acceptance,
        &destination,
        "inferred-polyglot-graph",
        "polyglot-graph-model.json",
        |stage, plan| {
            let (graph, assignments) =
                crate::construction_timing::measure("graph_binding", || {
                    crate::inferred_polyglot_graph::bind_graph_for_cases(
                        provider,
                        plan,
                        &interfaces,
                        &r.graph_cases,
                    )
                })?;
            // Reject conflicting/missing oracles before discovery or source acquisition.
            let preflight_cases = r
                .slots
                .iter()
                .enumerate()
                .map(|(i, slot)| {
                    let node = graph
                        .iter()
                        .find(|node| node.component == i)
                        .ok_or("missing graph node")?;
                    candidate_preflight_cases(slot, node, &r.graph_cases)
                })
                .collect::<Result<Vec<_>, String>>()?;
            let purposes = bound_search_purposes(plan, &assignments, r.slots.len())?;
            let mut cache = ProtocolCache::default();
            let DiscoveryResult {
                pools,
                diagnostics,
                gap_evidence,
            } = crate::construction_timing::measure("discovery", || {
                discover(provider, r, Some(&purposes), &mut cache)
            })?;
            let root = stage.join("discovery-work");
            fs::create_dir(&root).map_err(|e| e.to_string())?;
            let scratch = Scratch(root);
            let mut used = BTreeSet::new();
            let mut components = vec![];
            let mut selected = vec![];
            let mut dependency_evidence = vec![];
            let mut adapter_evidence = vec![];
            let mut recovery_evidence = vec![];
            for (i, pool) in pools.iter().enumerate() {
                let mut rejected = BTreeSet::new();
                let mut accepted = false;
                let mut gap = gap_evidence[i];
                for attempt in 0..3 {
                    let eligible = eligible_candidates(pool, &r.approved_sources, &used, &rejected);
                    if eligible.is_empty() {
                        break;
                    }
                    provider.construction_scope(&format!("public-process-selection:{i}"));
                    let singleton = eligible.len() == 1;
                    let candidates = if singleton {
                        vec![]
                    } else {
                        eligible
            .iter()
            .map(|(j, c)| {
                json!({"candidate_id":format!("candidate-{j}"),
            "description":c.description,"language":c.language,"repository":c.repository,
            "entrypoint":c.entrypoint,"protocol_hint":inspect_protocol(&mut cache, c).ok(),
            "builder":"reviewed JSON process; static markers are advisory, independent contracts mandatory"})
            })
            .collect::<Vec<_>>()
                    };
                    let ((candidate_index, chosen), fallback) = crate::construction_timing::measure("candidate_selection", || choose_eligible_candidate(
                        provider, &contract_search_purpose(&r.slots[i].interface, &r.slots[i].interface.description), &eligible, candidates,
                    )).map_err(|_| format!("slot {i}: candidate selection failed; attempt={}; eligible={}; recovery_evidence={}",
                        attempt+1, eligible.len(), json!(recovery_evidence)))?;
                    if singleton {
                        recovery_evidence.push(json!({"slot":i,"attempt":attempt+1,
                            "candidate":chosen,"stage":"advisory_candidate_selection",
                            "outcome":"deterministic_singleton","eligible_count":1}));
                    } else if fallback {
                        recovery_evidence.push(json!({"slot":i,"attempt":attempt+1,
                            "candidate":chosen,"stage":"advisory_candidate_selection",
                            "outcome":"deterministic_abstention_recovery","eligible_count":eligible.len()}));
                    }
                    let attempt_root = scratch.0.join(format!("slot-{i}-attempt-{attempt}"));
                    fs::create_dir(&attempt_root).map_err(|e| e.to_string())?;
                    let (component, provisioning) = match crate::construction_timing::measure(
                        "materialization",
                        || {
                            materialize(
                                provider,
                                chosen,
                                i,
                                &attempt_root,
                                r,
                                &preflight_cases[i],
                                &mut cache,
                            )
                        },
                    ) {
                        Ok(value) => value,
                        Err(error) => {
                            rejected.insert(candidate_index);
                            gap.dependency_blocked |= error.dependency_stage;
                            gap.execution_uncertain |= !error.dependency_stage;
                            let reason = error.message.chars().take(512).collect::<String>();
                            recovery_evidence.push(json!({"slot":i,"attempt":attempt+1,"candidate":chosen,"stage":"materialization","reason":reason,"outcome":"rejected","failure_kind":if error.dependency_stage {"dependency_provisioning"} else {"unresolved_materialization"}}));
                            continue;
                        }
                    };
                    let mut preflight_component = component.clone();
                    preflight_component.contract_cases = preflight_cases[i].clone();
                    if let Err(error) =
                        crate::construction_timing::measure("component_preflight", || {
                            composer_integration::preflight_verified_process_component(
                                &preflight_component,
                                &attempt_root.join("preflight"),
                            )
                        })
                    {
                        rejected.insert(candidate_index);
                        let mismatch = matches!(
                            error,
                            composer_integration::PolyglotError::OutputMismatch { .. }
                        );
                        gap.execution_uncertain |= !mismatch;
                        recovery_evidence.push(json!({"slot":i,"attempt":attempt+1,"candidate":chosen,"stage":"independent_component_preflight","contract_cases_required":preflight_cases[i].len(),"outcome":"rejected","failure_kind":if mismatch {"independent_output_mismatch"} else {"unresolved_preflight"}}));
                        continue;
                    }
                    gap.verified = true;
                    recovery_evidence.push(json!({"slot":i,"attempt":attempt+1,"candidate":chosen,"stage":"independent_component_preflight","contract_cases_required":preflight_cases[i].len(),"outcome":"passed","capability_gap":gap_diagnostic(gap)}));
                    dependency_evidence.push(provisioning);
                    adapter_evidence.push(json!({"slot":i,"candidate":chosen,
                        "discovery_assessment":discovery_adapter_assessment(chosen,&r.approved_sources),
                        "executed_route":"process_bridge",
                        "component_preflight_verified":true,
                        "component_cases_passed":preflight_cases[i].len(),
                        "selection_scope":"existing reviewed process constructor; not generic adapter dispatch",
                        "new_execution_authority_granted":false}));
                    used.insert(normalize_repo(&chosen.repository)?);
                    selected.push(chosen.clone());
                    components.push(component);
                    accepted = true;
                    break;
                }
                if !accepted {
                    gap.eligible_remaining =
                        eligible_candidates(pool, &r.approved_sources, &used, &rejected).len();
                    // Distinct-repository policy is not a semantic absence claim.
                    gap.review_blocked |= pool.iter().any(|c| {
                        approved(c, &r.approved_sources)
                            && normalize_repo(&c.repository).is_ok_and(|key| used.contains(&key))
                    });
                    return Err(format!(
                        "slot {i}: approved candidate recovery exhausted; rejected={}; gap_diagnostic={}; discovery_diagnostics={}; recovery_evidence={}",
                        rejected.len(),
                        gap_diagnostic(gap),
                        diagnostics[i],
                        json!(recovery_evidence)
                    ));
                }
            }
            let options = PolyglotOptions {
                components,
                pipeline_cases: r.graph_cases.clone(),
                target_root: r.target_root.clone(),
                output_root: r.output_root.clone(),
                license_reviewed: true,
            };
            let discovery = json!({"selected":selected,"discovered_pools":pools,"exact_source_approvals":r.approved_sources,
        "manual_component_catalog_supplied":false,"automatic_license_clearance":false,
        "reviewed_offline_bundles":r.reviewed_bundles.iter().map(|b|json!({"repository":b.repository,"commit":b.commit,"entrypoint":b.entrypoint,"tree":b.tree,"sha256":b.sha256})).collect::<Vec<_>>(),
         "manifest_provisioning":dependency_evidence,"candidate_recovery":recovery_evidence,"adapter_evidence":adapter_evidence,
        "architecture_bound_before_discovery":true,"discovery_purposes":purposes,"discovery_diagnostics":diagnostics,"protocol_inspection_cache_hits":cache.hits()});
            let proof = crate::construction_timing::measure("graph_verification", || {
                crate::inferred_polyglot_graph::stage_bound_graph(
                    stage,
                    &options,
                    &interfaces,
                    &graph,
                    &assignments,
                    Some(&discovery),
                    r.allow_single_runtime,
                )
            })?;
            // The publication bundle must never include acquired source/cache workspaces.
            fs::remove_dir_all(&scratch.0).map_err(|e| e.to_string())?;
            Ok(proof)
        },
    )
}
#[cfg(test)]
mod tests {

    #[test]
    fn advisory_inference_failure_preserves_later_slots() {
        struct FailedModel(std::cell::RefCell<Vec<String>>);
        impl CompositionModel for FailedModel {
            fn construction_scope(&self, scope: &str) {
                self.0.borrow_mut().push(scope.into());
            }
            fn complete(&self, _: &str, _: &Value) -> Result<String, String> {
                Err("local test inference failure".into())
            }
        }
        let slot = json!({"interface":{"description":"Normalize text",
            "input":[{"name":"x","kind":"text","description":"input"}],
            "output":[{"name":"y","kind":"text","description":"output"}]},
            "contract_cases":[]});
        let r: DiscoveredGraphRequest = serde_json::from_value(json!({
            "requirement":"Two independent text capabilities",
            "slots":[slot.clone(),slot],"graph_cases":[],
            "target_root":"unused-target","output_root":"unused-output",
            "python_image_id":"unused","node_image_id":"unused",
            "approved_sources":[],"excluded_owners":[]
        }))
        .unwrap();
        let model = FailedModel(std::cell::RefCell::new(vec![]));
        let report = discover_graph_component_candidates(&model, &r).unwrap();
        assert_eq!(
            *model.0.borrow(),
            vec!["public-process-search:0", "public-process-search:1"]
        );
        assert_eq!(report["partial"], true);
        assert_eq!(report["execution_authorized"], false);
        assert_eq!(report["behavior_verified"], false);
        assert_eq!(report["slots"].as_array().unwrap().len(), 2);
        for row in report["discovery_diagnostics"].as_array().unwrap() {
            assert_eq!(row["query_inference_failed"], true);
            assert_eq!(row["capability_gap"]["bounded_search_complete"], false);
        }
        let mut cache = ProtocolCache::default();
        let purposes = vec!["first".into(), "second".into()];
        assert!(discover(&model, &r, Some(&purposes), &mut cache).is_err());
    }

    #[test]
    fn preparation_selection_is_hash_bound_and_non_authorizing() {
        use sha2::{Digest, Sha256};
        let report = json!({"discovery_only":true,"execution_authorized":false,"behavior_verified":false,
            "slots":[{"slot":1,"description":"double integer","candidates":[
                {"repository":"https://github.com/example/fixture.git","commit":"a".repeat(40),
                "language":"Python","entrypoint":"main.py","description":"fixture","declared_license":"MIT"}]}]});
        let bytes = serde_json::to_vec(&report).unwrap();
        let mut req:CapsulePreparationRequest=serde_json::from_value(json!({
            "report_sha256":format!("{:x}",Sha256::digest(&bytes)),"slot":1,"candidate_index":0,
            "interface":{"description":"double integer","input":[{"name":"x","kind":"integer","description":"input"}],
                "output":[{"name":"y","kind":"integer","description":"result"}]},
            "output_root":"unused"})).unwrap();
        assert_eq!(
            select_preparation_candidate(&bytes, &req)
                .unwrap()
                .entrypoint,
            "main.py"
        );
        assert!(
            select_preparation_candidate(b"{}", &req)
                .unwrap_err()
                .contains("digest")
        );
        req.candidate_index = 1;
        assert!(
            select_preparation_candidate(&bytes, &req)
                .unwrap_err()
                .contains("outside inventory")
        );
        req.candidate_index = 0;
        let mut partial = report.clone();
        partial["partial"] = json!(true);
        let partial_bytes = serde_json::to_vec(&partial).unwrap();
        req.report_sha256 = format!("{:x}", Sha256::digest(&partial_bytes));
        assert!(
            select_preparation_candidate(&partial_bytes, &req)
                .unwrap_err()
                .contains("partial")
        );
        let mut bad = report.clone();
        bad["slots"][0]["candidates"][0]["entrypoint"] = json!("../main.py");
        let bad_bytes = serde_json::to_vec(&bad).unwrap();
        req.report_sha256 = format!("{:x}", Sha256::digest(&bad_bytes));
        assert!(
            select_preparation_candidate(&bad_bytes, &req)
                .unwrap_err()
                .contains("entrypoint")
        );
        let mut duplicate = report.clone();
        duplicate["slots"][0]["candidates"]
            .as_array_mut()
            .unwrap()
            .push(report["slots"][0]["candidates"][0].clone());
        let bad_bytes = serde_json::to_vec(&duplicate).unwrap();
        req.report_sha256 = format!("{:x}", Sha256::digest(&bad_bytes));
        assert!(
            select_preparation_candidate(&bad_bytes, &req)
                .unwrap_err()
                .contains("duplicate")
        );
        let mut authorized = report;
        authorized["execution_authorized"] = json!(true);
        let bad_bytes = serde_json::to_vec(&authorized).unwrap();
        req.report_sha256 = format!("{:x}", Sha256::digest(&bad_bytes));
        assert!(
            select_preparation_candidate(&bad_bytes, &req)
                .unwrap_err()
                .contains("unprivileged")
        );
    }
    use super::*;

    #[test]
    fn discovery_adapter_metadata_never_grants_authority() {
        let mut c = ProcessGitCandidate {
            repository: "https://github.com/example/fixture.git".into(),
            commit: "a".repeat(40),
            language: "Python".into(),
            entrypoint: "main.py".into(),
            description: "local fixture metadata".into(),
            declared_license: "MIT".into(),
        };
        let review = ReviewedSourceApproval {
            repository: c.repository.clone(),
            commit: c.commit.clone(),
            license_reviewed: true,
            entrypoint: Some(c.entrypoint.clone()),
        };
        let blocked = discovery_adapter_assessment(&c, &[]);
        assert_eq!(blocked["existing_supported_route"], "process_bridge");
        assert_eq!(blocked["exact_source_license_approval"], false);
        assert!(blocked["plan"]["selected"].is_null());
        let observed = discovery_adapter_assessment(&c, std::slice::from_ref(&review));
        assert_eq!(observed["exact_source_license_approval"], true);
        assert_eq!(observed["execution_authorized"], false);
        assert_eq!(observed["integration_verified"], false);
        assert!(observed["plan"]["selected"].is_null());
        let routes = observed["plan"]["assessments"].as_array().unwrap();
        assert_eq!(routes.len(), 5);
        let process = routes
            .iter()
            .find(|x| x["kind"] == "process_bridge")
            .unwrap();
        for reason in [
            "source_not_pinned",
            "dependencies_not_reviewed",
            "independent_contract_missing",
            "interface_not_reviewed",
            "runtime_not_pinned",
        ] {
            assert!(
                process["blockers"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(reason))
            );
        }
        assert!(
            !process["blockers"]
                .as_array()
                .unwrap()
                .contains(&json!("license_not_reviewed"))
        );
        c.entrypoint = "other.py".into();
        assert_eq!(
            discovery_adapter_assessment(&c, &[review])["exact_source_license_approval"],
            false
        );
        c.language = "Cpp".into();
        assert!(discovery_adapter_assessment(&c, &[])["existing_supported_route"].is_null());
    }

    #[test]
    #[ignore = "requires public HTTPS; static analysis and extraction only"]
    fn live_scoped_capsules_survive_source_cleanup() {
        let scratch =
            std::env::temp_dir().join(format!("composer-capsule-cleanup-{}", std::process::id()));
        fs::create_dir(&scratch).unwrap();
        let _guard = Scratch(scratch.clone());
        for (index, (repository, pin, tree, entry, symbol, count)) in [
            (
                "https://github.com/NitroBrain/gcd-calculator.git",
                "892bcc0189c97f77c231faae8b6401d76864f1b9",
                "45e87d592f6b5fffee64d62042b67aa8ef423047",
                "src/gcd_calculator/gcd.py",
                "gcd",
                4,
            ),
            (
                "https://github.com/trekhleb/javascript-algorithms.git",
                "85293e3e2b88f4d2ce330d956b139cf628aa1e82",
                "3e70a82e1655c0c2ef1659bde094f94cc55eaf4f",
                "src/algorithms/math/is-power-of-two/isPowerOfTwo.js",
                "isPowerOfTwo",
                3,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let acquired = acquire_scoped_revision(repository, pin).unwrap();
            let checkout = acquired.checkout_path.clone();
            assert_eq!(acquired.commit_sha, pin);
            assert_eq!(acquired.tree_sha, tree);
            assert!(!acquired.inventory_truncated);
            let graph = analyze_repository(&checkout).unwrap();
            let seeds = graph
                .symbols
                .iter()
                .filter(|s| s.file_path == Path::new(entry) && s.name == symbol)
                .map(|s| s.id.clone())
                .collect::<Vec<_>>();
            assert_eq!(seeds.len(), 1);
            let capsule = scratch.join(format!("capsule-{index}"));
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: format!("cleanup-control-{index}"),
                    description: "Static capsule lifetime control".into(),
                    seed_symbol_ids: seeds,
                    output_dir: capsule.clone(),
                },
            )
            .unwrap();
            let before = verify_capsule(&capsule).unwrap();
            assert_eq!(before.manifest.source_commit_sha.as_deref(), Some(pin));
            assert_eq!(before.manifest.source_tree_sha.as_deref(), Some(tree));
            assert_eq!(
                before.manifest.source_repository_url.as_deref(),
                Some(repository)
            );
            assert_eq!(before.manifest.files.len(), count);
            let expected = before
                .manifest
                .files
                .iter()
                .map(|f| {
                    let source = f.source_path.as_ref().unwrap();
                    let bytes = fs::read(checkout.join(source)).unwrap();
                    assert_eq!(bytes, fs::read(capsule.join(&f.capsule_path)).unwrap());
                    (f.capsule_path.clone(), bytes)
                })
                .collect::<Vec<_>>();
            acquired.close().unwrap();
            assert!(!checkout.parent().unwrap().exists());
            let after = verify_capsule(&capsule).unwrap();
            assert_eq!(after.manifest.source_commit_sha.as_deref(), Some(pin));
            assert_eq!(after.manifest.source_tree_sha.as_deref(), Some(tree));
            for (path, bytes) in expected {
                assert_eq!(fs::read(capsule.join(path)).unwrap(), bytes);
            }
            println!("CAPSULE_AFTER_CLEANUP {index} {pin} {tree} {count}");
        }
    }

    #[test]
    #[ignore = "requires pinned local Node image; first-party fixture only"]
    fn live_nested_default_export_materialization_normalization() {
        struct Select;
        impl CompositionModel for Select {
            fn complete(&self, _: &str, input: &Value) -> Result<String, String> {
                assert!(!input.to_string().contains("expected_output"));
                let choices = input["input"]["candidates"].as_array().unwrap();
                assert_eq!(choices.len(), 1);
                Ok(json!({"candidate_id":choices[0]["candidate_id"]}).to_string())
            }
        }
        let root = std::env::temp_dir().join(format!(
            "cg-esm-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let _guard = Scratch(root.clone());
        let image = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        let entry = Path::new("src/math/number-check/isEvenNumber.js");
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Determine whether an integer is even",
            "input":[{"name":"number","kind":"integer","description":"integer"}],
            "output":[{"name":"even","kind":"boolean","description":"parity"}]
        }))
        .unwrap();
        let cases = [
            (16_i64, true),
            (3, false),
            (0, true),
            (4294967297, false),
            (4294967298, true),
            (9007199254740991, false),
        ]
        .into_iter()
        .map(|(n, even)| PolyglotContractCase {
            input: json!({"number":n}),
            expected_output: json!({"even":even}),
        })
        .collect::<Vec<_>>();
        for (label, export, expected_binding) in [
            (
                "default",
                "export default function isEvenNumber(n) { return n % 2 === 0; }\n",
                "default",
            ),
            (
                "named",
                "export function isEvenNumber(n) { return n % 2 === 0; }\n",
                "isEvenNumber",
            ),
            (
                "commonjs",
                "function isEvenNumber(n) { return n % 2 === 0; }\nmodule.exports = isEvenNumber;\n",
                "default",
            ),
        ] {
            let work = root.join(label);
            let source = work.join("source");
            fs::create_dir_all(source.join(entry.parent().unwrap())).unwrap();
            fs::write(source.join(entry), export).unwrap();
            fs::write(source.join("LICENSE"), "MIT License\n").unwrap();
            fs::write(
                source.join("package.json"),
                r#"{"name":"composer-parity-fixture","version":"1.0.0","dependencies":{}}"#,
            )
            .unwrap();
            let analysis = analyze_repository(&source).unwrap();
            let (seeds, shortlist) = materialization_seeds(
                &analysis,
                entry,
                SourceLanguage::JavaScript,
                &interface,
                export,
            )
            .unwrap();
            assert!(shortlist.is_empty());
            let symbols = analysis
                .symbols
                .iter()
                .filter(|s| {
                    s.file_path == entry
                        && s.parent_symbol_id.is_none()
                        && s.kind == SymbolKind::Function
                })
                .map(|s| s.name.clone())
                .collect::<Vec<_>>();
            assert_eq!(symbols, vec!["isEvenNumber"]);
            let capsule = work.join("capsule");
            create_feature_capsule(
                &analysis,
                &CapsuleOptions {
                    capability_id: format!("esm-{label}"),
                    description: interface.description.clone(),
                    seed_symbol_ids: seeds,
                    output_dir: capsule.clone(),
                },
            )
            .unwrap();
            verify_capsule(&capsule).unwrap();
            fs::remove_dir_all(&source).unwrap();
            let cache = work.join("cache");
            fs::create_dir(&cache).unwrap();
            let proof = composer_integration::provision_verified_manifest(
                &capsule,
                &work.join("provision"),
                "npm",
                &cache,
                &image,
            )
            .unwrap();
            assert_eq!(proof["runtime_image_id"], image);
            assert_eq!(proof["manifest_requirements"], json!({}));
            let build = |derived: &Path, symbols: &[String]| {
                crate::library_process::prepare_library_process(
                    &Select,
                    crate::library_process::LibraryProcessRequest {
                        original: &capsule,
                        derived,
                        entry,
                        language: SourceLanguage::JavaScript,
                        symbols,
                        interface: &interface,
                        runtime_image_id: &image,
                        cases: &cases,
                        preflight_cases: Some(&cases),
                    },
                )
            };
            let derived = work.join("derived");
            let component = build(&derived, &symbols).unwrap();
            if label == "named" {
                // First-party negative control: an absent binding in a
                // verified capsule must fail without returning raw payload.
                let missing = build(&work.join("missing"), &["missingExport".into()]).unwrap_err();
                assert_eq!(
                    missing,
                    "library callable execution failed at independent case 1; advisory_runtime_phase=export_lookup"
                );
                println!("MISSING_EXPORT_DIAGNOSTIC_VERIFIED");
            }
            let bridge = fs::read_to_string(
                component
                    .capsule_root
                    .join("source/composer_library_process.cjs"),
            )
            .unwrap();
            let prefix = "const spec=JSON.parse(";
            let literal = bridge
                .lines()
                .find_map(|line| line.strip_prefix(prefix))
                .unwrap()
                .strip_suffix(");")
                .unwrap();
            let encoded: String = serde_json::from_str(literal).unwrap();
            let spec: Value = serde_json::from_str(&encoded).unwrap();
            assert_eq!(spec["symbol"], expected_binding);
            println!(
                "NORMALIZED_EXPORT {label} {expected_binding} {} independent contracts passed",
                cases.len()
            );
        }
    }

    #[test]
    #[ignore = "requires pinned local Node image; first-party fixture only"]
    fn live_model_nested_default_export_materialization_normalization() {
        struct Select(crate::HttpCompositionModel);
        impl CompositionModel for Select {
            fn complete(&self, stage: &str, input: &Value) -> Result<String, String> {
                assert!(!input.to_string().contains("expected_output"));
                let result = self.0.complete(stage, input)?;
                println!("LIVE_MODEL_CALL_RETURNED");
                Ok(result)
            }
        }
        let provider = Select(crate::HttpCompositionModel {
            provider: crate::ModelProvider::Ollama,
            model: std::env::var("COMPOSER_GRAPH_MODEL").unwrap(),
        });
        let root = std::env::temp_dir().join(format!(
            "cg-esm-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let _guard = Scratch(root.clone());
        let image = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        let entry = Path::new("src/math/number-check/isEvenNumber.js");
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Determine whether an integer is even",
            "input":[{"name":"number","kind":"integer","description":"integer"}],
            "output":[{"name":"even","kind":"boolean","description":"parity"}]
        }))
        .unwrap();
        let cases = [
            (16_i64, true),
            (3, false),
            (0, true),
            (4294967297, false),
            (4294967298, true),
            (9007199254740991, false),
        ]
        .into_iter()
        .map(|(n, even)| PolyglotContractCase {
            input: json!({"number":n}),
            expected_output: json!({"even":even}),
        })
        .collect::<Vec<_>>();
        for (label, export, expected_binding) in [
            (
                "default",
                "export default function isEvenNumber(n) { return n % 2 === 0; }\n",
                "default",
            ),
            (
                "named",
                "export function isEvenNumber(n) { return n % 2 === 0; }\n",
                "isEvenNumber",
            ),
            (
                "commonjs",
                "function isEvenNumber(n) { return n % 2 === 0; }\nmodule.exports = isEvenNumber;\n",
                "default",
            ),
        ] {
            let work = root.join(label);
            let source = work.join("source");
            fs::create_dir_all(source.join(entry.parent().unwrap())).unwrap();
            fs::write(source.join(entry), export).unwrap();
            fs::write(source.join("LICENSE"), "MIT License\n").unwrap();
            fs::write(
                source.join("package.json"),
                r#"{"name":"composer-parity-fixture","version":"1.0.0","dependencies":{}}"#,
            )
            .unwrap();
            let analysis = analyze_repository(&source).unwrap();
            let (seeds, shortlist) = materialization_seeds(
                &analysis,
                entry,
                SourceLanguage::JavaScript,
                &interface,
                export,
            )
            .unwrap();
            assert!(shortlist.is_empty());
            let symbols = analysis
                .symbols
                .iter()
                .filter(|s| {
                    s.file_path == entry
                        && s.parent_symbol_id.is_none()
                        && s.kind == SymbolKind::Function
                })
                .map(|s| s.name.clone())
                .collect::<Vec<_>>();
            assert_eq!(symbols, vec!["isEvenNumber"]);
            let capsule = work.join("capsule");
            create_feature_capsule(
                &analysis,
                &CapsuleOptions {
                    capability_id: format!("esm-{label}"),
                    description: interface.description.clone(),
                    seed_symbol_ids: seeds,
                    output_dir: capsule.clone(),
                },
            )
            .unwrap();
            verify_capsule(&capsule).unwrap();
            fs::remove_dir_all(&source).unwrap();
            let cache = work.join("cache");
            fs::create_dir(&cache).unwrap();
            let proof = composer_integration::provision_verified_manifest(
                &capsule,
                &work.join("provision"),
                "npm",
                &cache,
                &image,
            )
            .unwrap();
            assert_eq!(proof["runtime_image_id"], image);
            assert_eq!(proof["manifest_requirements"], json!({}));
            let build = |derived: &Path, symbols: &[String]| {
                crate::library_process::prepare_library_process(
                    &provider,
                    crate::library_process::LibraryProcessRequest {
                        original: &capsule,
                        derived,
                        entry,
                        language: SourceLanguage::JavaScript,
                        symbols,
                        interface: &interface,
                        runtime_image_id: &image,
                        cases: &cases,
                        preflight_cases: Some(&cases),
                    },
                )
            };
            let derived = work.join("derived");
            let component = build(&derived, &symbols).unwrap();
            let bridge = fs::read_to_string(
                component
                    .capsule_root
                    .join("source/composer_library_process.cjs"),
            )
            .unwrap();
            let prefix = "const spec=JSON.parse(";
            let literal = bridge
                .lines()
                .find_map(|line| line.strip_prefix(prefix))
                .unwrap()
                .strip_suffix(");")
                .unwrap();
            let encoded: String = serde_json::from_str(literal).unwrap();
            let spec: Value = serde_json::from_str(&encoded).unwrap();
            assert_eq!(spec["symbol"], expected_binding);
            println!(
                "NORMALIZED_EXPORT {label} {expected_binding} {} independent contracts passed",
                cases.len()
            );
        }
    }

    /// Exercise the real construction planning seam on unchanged acceptance
    /// fixtures without acquiring, installing or executing any upstream code.
    #[test]
    #[ignore = "requires a real local model; planning-only, not construction acceptance"]
    fn live_three_benchmark_graph_preflight() {
        let provider = crate::HttpCompositionModel {
            provider: crate::ModelProvider::Ollama,
            model: std::env::var("COMPOSER_GRAPH_MODEL").expect("set a real local model"),
        };
        let rows: Value = serde_json::from_str(include_str!(
            "../../../tests/cross_registry_remaining_cases.json"
        ))
        .unwrap();
        let edges: Value = serde_json::from_str(include_str!(
            "../../../tests/cross_registry_remaining_component_edges.json"
        ))
        .unwrap();
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        let obj = |name: &Value, value: &Value| json!({(text(name)):value});
        let mut failures = Vec::new();
        let mut completed = 0;
        for row in rows.as_array().unwrap() {
            let name = text(&row[0]);
            if !matches!(
                name.as_str(),
                "number-to-words" | "roman-parity" | "entity-escape"
            ) {
                continue;
            }
            let started = std::time::Instant::now();
            let result = (|| -> Result<Vec<usize>, String> {
                let lang = text(&row[1]);
                let consumer_lang = if lang == "Python" {
                    "JavaScript"
                } else {
                    "Python"
                };
                let requirement = format!(
                    "Build a {lang} producer and a {consumer_lang} consumer. Producer: {}. Consumer: {}. The consumer depends on the producer and uses its result as its input.",
                    text(&row[2]),
                    text(&row[3])
                );
                let samples = row[8].as_array().unwrap();
                let mut slots = Vec::new();
                for i in 0..2 {
                    let d = text(&row[2 + i]);
                    let fi = &row[4 + 2 * i];
                    let fo = &row[5 + 2 * i];
                    let mut cases = samples
                        .iter()
                        .take(3)
                        .map(|sample| {
                            json!({
                                "input":obj(&fi[0],&sample[i]),
                                "expected_output":obj(&fo[0],&sample[i+1])
                            })
                        })
                        .collect::<Vec<_>>();
                    if let Some(extra) = edges
                        .get(&name)
                        .and_then(|v| v.get(i))
                        .and_then(Value::as_array)
                    {
                        cases.extend(extra.iter().cloned());
                    }
                    slots.push(serde_json::from_value::<DiscoverySlot>(json!({
                        "interface":{"description":d,"input":[{"name":fi[0],"kind":fi[1],"description":d}],"output":[{"name":fo[0],"kind":fo[1],"description":format!("Result of: {d}")}]},
                        "required_language":if i==0 {lang.as_str()} else {consumer_lang},
                        "contract_cases":cases
                    })).map_err(|e|e.to_string())?);
                }
                let graph_cases = samples.iter().map(|sample| serde_json::from_value::<PolyglotPipelineCase>(json!({
                    "input":{"0":obj(&row[4][0],&sample[0])},
                    "expected_output":{"0":obj(&row[5][0],&sample[1]),"1":obj(&row[7][0],&sample[2])}
                })).map_err(|e|e.to_string())).collect::<Result<Vec<_>,_>>()?;
                assert_eq!(graph_cases.len(), 5);
                let interfaces = slots
                    .iter()
                    .map(|s| s.interface.clone())
                    .collect::<Vec<_>>();
                let plan = crate::infer_architecture(&provider, &requirement)?;
                let (graph, assignments) = crate::inferred_polyglot_graph::bind_graph_for_cases(
                    &provider,
                    &plan,
                    &interfaces,
                    &graph_cases,
                )?;
                assert_eq!(graph.len(), 2);
                let child = graph
                    .iter()
                    .find(|n| n.component == 1)
                    .ok_or("missing consumer")?;
                assert_eq!(child.depends_on, vec![0]);
                assert_eq!(child.fields.len(), 1);
                assert_eq!(child.fields[0].field, text(&row[5][0]));
                assert_eq!(child.fields[0].target, text(&row[6][0]));
                let purposes = bound_search_purposes(&plan, &assignments, 2)?;
                assert_eq!(purposes.len(), 2);
                let counts = (0..2)
                    .map(|i| {
                        let node = graph
                            .iter()
                            .find(|n| n.component == i)
                            .ok_or("missing bound node")?;
                        candidate_preflight_cases(&slots[i], node, &graph_cases).map(|v| v.len())
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                assert_eq!(
                    counts,
                    if name == "roman-parity" {
                        vec![5, 8]
                    } else {
                        vec![5, 5]
                    }
                );
                Ok(counts)
            })();
            match result {
                Ok(counts) => {
                    completed += 1;
                    println!(
                        "PREFLIGHT {name} passed component_cases={counts:?} graph_cases=5 elapsed={:.3}s",
                        started.elapsed().as_secs_f64()
                    );
                }
                Err(e) => {
                    println!(
                        "PREFLIGHT {name} failed: {e} elapsed={:.3}s",
                        started.elapsed().as_secs_f64()
                    );
                    failures.push((name, e));
                }
            }
        }
        assert_eq!(completed + failures.len(), 3);
        assert!(failures.is_empty(), "{failures:?}");
    }

    #[test]
    fn multi_argument_ranking_is_advisory_and_prefers_relevant_plausible_arity() {
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Compare two labels",
            "input":[{"name":"left","kind":"text","description":"first label"},
                     {"name":"right","kind":"text","description":"second label"}],
            "output":[{"name":"result","kind":"integer","description":"distance"}]
        }))
        .unwrap();
        let declarations = composer_intelligence::inspect_multi_argument_callables(
            composer_intelligence::SourceLanguage::JavaScript,
            "function compare(left,right) { return 0; } function compareLabels(a,b,c,d) { return 1; } function unrelated(a,b) { return 2; }",
        );
        let rows = multi_argument_observations(&interface, "Compare labels", &declarations);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["symbol"], "compare");
        assert_eq!(rows[0]["field_name_matches"], 2);
        assert!(
            rows.iter()
                .all(|r| r["behavior_verified"] == false && r["export_verified"] == false)
        );
        assert!(
            rows.iter()
                .any(|r| r["symbol"] == "compareLabels" && r["arity_plausible"] == false)
        );
    }
    #[test]
    fn multifield_search_inference_receives_schema_but_not_independent_cases() {
        struct Capture(std::cell::RefCell<Vec<Value>>);
        impl CompositionModel for Capture {
            fn complete(&self, system: &str, payload: &Value) -> Result<String, String> {
                self.0.borrow_mut().push(payload.clone());
                if system == crate::registry_polyglot::GRAPH_PACKAGE_SYSTEM {
                    Ok(r#"{"package_candidates":["reservation"]}"#.into())
                } else {
                    Err("descriptive inference unavailable".into())
                }
            }
        }
        let slot: DiscoverySlot = serde_json::from_value(json!({
            "interface":{"description":"Reserve available inventory atomically",
                "input":[{"name":"inventory_id","kind":"text","description":"inventory identifier"},
                         {"name":"quantity","kind":"integer","description":"requested quantity"}],
                "output":[{"name":"reserved","kind":"boolean","description":"reservation succeeded"},
                          {"name":"remaining","kind":"integer","description":"remaining inventory"}]},
            "required_language":"Python",
            "contract_cases":[{"input":{"inventory_id":"PRIVATE_INPUT_SENTINEL","quantity":9137},
                               "expected_output":{"reserved":false,"remaining":8271}}]
        })).unwrap();
        let capture = Capture(std::cell::RefCell::new(vec![]));
        let queries = infer_slot_queries(&capture, &slot, "Reserve inventory").unwrap();
        assert!(!queries.is_empty() && queries.len() <= 8);
        let payloads = capture.0.borrow();
        let registry = &payloads[0];
        let purpose = registry["input"]["purpose"].as_str().unwrap();
        assert!(purpose.contains("quantity integer"));
        assert!(purpose.contains("reserved boolean"));
        assert!(purpose.contains("remaining integer"));
        assert!(purpose.len() <= 512);
        let all = serde_json::to_string(&*payloads).unwrap();
        assert!(!all.contains("PRIVATE_INPUT_SENTINEL"));
        assert!(!all.contains("9137"));
        assert!(!all.contains("8271"));
        assert!(!all.contains("expected_output"));
    }

    #[test]
    fn contract_search_context_is_bounded_and_preserves_unary_path() {
        let mut interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Normalize text",
            "input":[{"name":"text","kind":"text","description":"input text"}],
            "output":[{"name":"result","kind":"text","description":"normalized text"}]
        }))
        .unwrap();
        assert_eq!(
            contract_search_purpose(&interface, "Normalize text"),
            "Normalize text"
        );
        interface.input.push(crate::DescribedField {
            name: "locale".into(),
            kind: composer_integration::ApiScalar::Text,
            description: "ÃƒÂ©".repeat(512),
        });
        let purpose = contract_search_purpose(&interface, &"ÃƒÂ©".repeat(512));
        assert!(purpose.len() <= 512);
        assert!(purpose.contains("outputs: result text"));
        assert!(purpose.contains("inputs: text text"));
    }
    #[test]
    fn rejected_registry_hints_preserve_grounded_search_budget() {
        struct InvalidHints;
        impl CompositionModel for InvalidHints {
            fn complete(&self, system: &str, _: &Value) -> Result<String, String> {
                if system == crate::registry_polyglot::GRAPH_PACKAGE_SYSTEM {
                    return Ok(
                        r#"{"package_candidates":["https://example.invalid/untrusted"]}"#.into(),
                    );
                }
                Err("model unavailable for descriptive inference".into())
            }
        }
        let slot: DiscoverySlot = serde_json::from_value(json!({
            "interface":{"description":"Trim leading and trailing whitespace",
                "input":[{"name":"text","kind":"text","description":"input text"}],
                "output":[{"name":"trimmed","kind":"text","description":"trimmed text"}]},
            "required_language":"JavaScript",
            "contract_cases":[{"input":{"text":" a "},"expected_output":{"trimmed":"a"}}]
        }))
        .unwrap();
        let queries =
            infer_slot_queries(&InvalidHints, &slot, &slot.interface.description).unwrap();
        assert!(!queries.is_empty() && queries.len() <= 8);
        assert!(queries.iter().any(|q| q.contains("whitespace")));
        assert!(queries.iter().all(|q| !q.contains("example.invalid")));
    }

    // Exercise the actual four-node binding route with independently frozen
    // contracts. No approved sources, package installation or execution.
    #[test]
    #[ignore = "requires a real local model; graph binding only"]
    fn live_catalog_intake_graph_binding() {
        let provider = crate::HttpCompositionModel {
            provider: crate::ModelProvider::Ollama,
            model: std::env::var("COMPOSER_GRAPH_MODEL").expect("set a real local model"),
        };
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/catalog_intake_upstream_cases.json"
        ))
        .unwrap();
        let slots: Vec<DiscoverySlot> = serde_json::from_value(fixture["slots"].clone()).unwrap();
        let cases: Vec<PolyglotPipelineCase> =
            serde_json::from_value(fixture["graph_cases"].clone()).unwrap();
        let interfaces = slots
            .iter()
            .map(|s| s.interface.clone())
            .collect::<Vec<_>>();
        let started = std::time::Instant::now();
        let plan =
            crate::infer_architecture(&provider, fixture["requirement"].as_str().unwrap()).unwrap();
        let (graph, assignments) = crate::inferred_polyglot_graph::bind_graph_for_cases(
            &provider,
            &plan,
            &interfaces,
            &cases,
        )
        .unwrap();
        assert_eq!(graph.len(), 4);
        let expected = json!([
            {"component":0,"depends_on":[],"fields":[]},
            {"component":1,"depends_on":[0],"fields":[{"predecessor":0,"field":"decoded","target":"decoded"}]},
            {"component":2,"depends_on":[1],"fields":[{"predecessor":1,"field":"trimmed","target":"trimmed"}]},
            {"component":3,"depends_on":[1],"fields":[{"predecessor":1,"field":"trimmed","target":"trimmed"}]}
        ]);
        let mut observed = graph.clone();
        observed.sort_by_key(|n| n.component);
        println!(
            "CATALOG_GRAPH {}",
            serde_json::to_string(&observed).unwrap()
        );
        assert_eq!(serde_json::to_value(&observed).unwrap(), expected);
        let purposes = bound_search_purposes(&plan, &assignments, 4).unwrap();
        assert_eq!(purposes.len(), 4);
        let counts = observed
            .iter()
            .map(|n| {
                candidate_preflight_cases(&slots[n.component], n, &cases)
                    .unwrap()
                    .len()
            })
            .collect::<Vec<_>>();
        assert_eq!(counts, vec![6, 6, 6, 6]);
        // A missing independently expected branch output must fail closed.
        let mut incomplete = cases.clone();
        incomplete[0]
            .expected_output
            .as_object_mut()
            .unwrap()
            .remove("3");
        assert!(
            crate::inferred_polyglot_graph::validate_oracles(&incomplete, &interfaces, &graph)
                .is_err()
        );
        println!(
            "CATALOG_BINDING_VERIFIED component_cases={counts:?} graph_cases={} elapsed={:.3}s",
            cases.len(),
            started.elapsed().as_secs_f64()
        );
    }

    #[test]
    fn candidate_preflight_covers_independent_graph_edge_cases() {
        let slot: DiscoverySlot = serde_json::from_value(json!({
            "interface":{"description":"Classify an integer",
                "input":[{"name":"number","kind":"integer","description":"input integer"}],
                "output":[{"name":"even","kind":"boolean","description":"even parity"}]},
            "contract_cases":[{"input":{"number":4},"expected_output":{"even":true}}]
        }))
        .unwrap();
        let node = composer_integration::PolyglotGraphNode {
            component: 1,
            depends_on: vec![0],
            fields: vec![composer_integration::GraphField {
                predecessor: 0,
                field: "count".into(),
                target: "number".into(),
            }],
        };
        let graph_cases = vec![
            PolyglotPipelineCase {
                input: json!({"0":{"text":"four"}}),
                expected_output: json!({"0":{"count":4},"1":{"even":true}}),
            },
            PolyglotPipelineCase {
                input: json!({"0":{"text":""}}),
                expected_output: json!({"0":{"count":0},"1":{"even":true}}),
            },
            PolyglotPipelineCase {
                input: json!({"0":{"text":"negative"}}),
                expected_output: json!({"0":{"count":-3},"1":{"even":false}}),
            },
        ];
        let cases = candidate_preflight_cases(&slot, &node, &graph_cases).unwrap();
        assert_eq!(cases.len(), 3);
        assert_eq!(cases[1].input, json!({"number":0}));
        assert_eq!(cases[1].expected_output, json!({"even":true}));
        assert_eq!(cases[2].input, json!({"number":-3}));
        let mut inconsistent = graph_cases;
        inconsistent[0].expected_output["1"]["even"] = json!(false);
        assert!(candidate_preflight_cases(&slot, &node, &inconsistent).is_err());
    }

    #[test]
    #[ignore = "requires Docker and an exact local COMPOSER_PYTHON_IMAGE_ID"]
    fn live_candidate_preflight_rejects_zero_edge_mismatch() {
        let image = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "composer-edge-preflight-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        let slot: DiscoverySlot = serde_json::from_value(json!({
            "interface":{"description":"Classify an integer",
                "input":[{"name":"number","kind":"integer","description":"input integer"}],
                "output":[{"name":"even","kind":"boolean","description":"even parity"}]},
            "contract_cases":[{"input":{"number":4},"expected_output":{"even":true}}]
        }))
        .unwrap();
        let node = composer_integration::PolyglotGraphNode {
            component: 0,
            depends_on: vec![],
            fields: vec![],
        };
        let graph_cases = vec![
            PolyglotPipelineCase {
                input: json!({"0":{"number":0}}),
                expected_output: json!({"0":{"even":true}}),
            },
            PolyglotPipelineCase {
                input: json!({"0":{"number":-3}}),
                expected_output: json!({"0":{"even":false}}),
            },
        ];
        let expanded = candidate_preflight_cases(&slot, &node, &graph_cases).unwrap();
        assert_eq!(expanded.len(), 3);
        let fixture = |name: &str, expression: &str| {
            let source = root.join(name);
            fs::create_dir(&source).unwrap();
            fs::write(source.join("LICENSE-MIT"), "MIT License\n").unwrap();
            fs::write(source.join("main.py"), format!(
                "import json\nimport sys\ndef classify(number):\n    return {expression}\nif __name__ == '__main__':\n    request = json.load(sys.stdin)\n    print(json.dumps({{'even': classify(request['number'])}}))\n"
            )).unwrap();
            let graph = analyze_repository(&source).unwrap();
            let seed = graph.symbols.iter().find(|s| s.name == "classify").unwrap();
            let capsule = root.join(format!("{name}-capsule"));
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: name.into(),
                    description: "Local authored parity control".into(),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: capsule.clone(),
                },
            )
            .unwrap();
            PolyglotComponent {
                capsule_root: capsule,
                language: SourceLanguage::Python,
                entrypoint: PathBuf::from("main.py"),
                runtime_image_id: image.clone(),
                contract_cases: slot.contract_cases.clone(),
            }
        };
        let mut defective = fixture("defective-parity", "number != 0 and number % 2 == 0");
        composer_integration::preflight_verified_process_component(
            &defective,
            &root.join("baseline"),
        )
        .unwrap();
        defective.contract_cases = expanded.clone();
        let rejected = composer_integration::preflight_verified_process_component(
            &defective,
            &root.join("expanded-bad"),
        );
        assert!(
            matches!(
                rejected,
                Err(composer_integration::PolyglotError::OutputMismatch { case_index: 2, .. })
            ),
            "{rejected:?}"
        );
        let mut correct = fixture("correct-parity", "number % 2 == 0");
        correct.contract_cases = expanded;
        composer_integration::preflight_verified_process_component(
            &correct,
            &root.join("expanded-good"),
        )
        .unwrap();
        assert!(!root.join("published").exists());
    }

    #[test]
    #[ignore = "requires live public npm and GitHub metadata and read-only source acquisition"]
    fn live_html_escape_release_and_named_callable_capsule() {
        let mut counts = DiscoveryRejections::new();
        let candidates = composer_integration::discover_npm_process_git_with_rejections(
            "jstransformer escape html",
            5,
            &[],
            &mut counts,
        )
        .unwrap();
        println!("candidates={candidates:?} rejections={counts:?}");
        let c = candidates
            .iter()
            .find(|c| {
                c.repository.eq_ignore_ascii_case(
                    "https://github.com/jstransformers/jstransformer-escape-html.git",
                ) && c.commit == "0f03a5e07c889b5543442b22e214e0fb50174ae6"
                    && c.entrypoint == "index.js"
            })
            .expect("exact registry release not retrieved");
        assert!(
            c.inspect_protocol()
                .unwrap()
                .unary_apis
                .iter()
                .any(|api| api.symbol == "render")
        );
        let root = std::env::temp_dir().join(format!(
            "composer-static-escape-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        let repo =
            acquire_and_inspect_revision(&c.repository, &root.join("checkouts"), Some(&c.commit))
                .unwrap();
        assert_eq!(repo.commit_sha, c.commit);
        assert!(!repo.inventory_truncated);
        let graph = analyze_repository(&repo.checkout_path).unwrap();
        let entry = Path::new("index.js");
        let source = fs::read_to_string(repo.checkout_path.join(entry)).unwrap();
        let interface: ReviewedProcessInterface=serde_json::from_value(json!({"description":"Escape HTML text","input":[{"name":"text","kind":"text","description":"source text"}],"output":[{"name":"escaped","kind":"text","description":"escaped text"}]})).unwrap();
        let (seeds, _) = materialization_seeds(
            &graph,
            entry,
            SourceLanguage::JavaScript,
            &interface,
            &source,
        )
        .unwrap();
        let names = graph
            .symbols
            .iter()
            .filter(|s| seeds.contains(&s.id))
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["render"]);
        let capsule = root.join("capsule");
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "html-escape-review".into(),
                description: interface.description,
                seed_symbol_ids: seeds,
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let verified = verify_capsule(&capsule).unwrap();
        let m = &verified.manifest;
        assert_eq!(m.source_commit_sha.as_deref(), Some(c.commit.as_str()));
        assert_eq!(m.source_tree_sha.as_deref(), Some(repo.tree_sha.as_str()));
        assert!(!m.license_evidence_files.is_empty());
        assert!(m.included_source_files.contains(&PathBuf::from("index.js")));
        let manifest: Value = serde_json::from_str(
            &fs::read_to_string(repo.checkout_path.join("package.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["dependencies"], json!({"escape-html":"^1.0.3"}));
        println!(
            "STATIC_ESCAPE_CAPSULE commit={} tree={} names={names:?} dependencies={} license={:?}",
            repo.commit_sha, repo.tree_sha, manifest["dependencies"], m.license_evidence_files
        );
    }

    #[test]
    #[ignore = "requires exact owner-authorized HTML request, reviewed caches, Docker and public Git"]
    fn live_authorized_html_decoder_preflight() {
        struct SelectDecode(std::cell::Cell<usize>);
        impl CompositionModel for SelectDecode {
            fn complete(&self, _: &str, input: &Value) -> Result<String, String> {
                let candidates = input["input"]["candidates"]
                    .as_array()
                    .ok_or("missing candidates")?;
                assert!(!input.to_string().contains("expected_output"));
                let attempt = self.0.get();
                self.0.set(attempt + 1);
                let name = if attempt == 0 { "encode" } else { "decode" };
                let candidate = candidates
                    .iter()
                    .find(|c| c["symbol"] == name)
                    .ok_or("callable missing")?;
                if attempt > 0 {
                    assert!(!candidates.iter().any(|c| c["symbol"] == "encode"));
                }
                println!("diagnostic callable={}", candidate["symbol"]);
                Ok(json!({"candidate_id":candidate["candidate_id"]}).to_string())
            }
        }
        let path = std::env::var("COMPOSER_AUTHORIZED_HTML_REQUEST").unwrap();
        let r: DiscoveredGraphRequest = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let c = ProcessGitCandidate {
            repository: "https://github.com/PtechAmanja/codecrafter.git".into(),
            commit: "57b1c094aa77749e8daeaad918c88b6335e96dde".into(),
            language: "Python".into(),
            entrypoint: "codecrafter/modules/html_module.py".into(),
            description: "HTML entity decoding".into(),
            declared_license: "MIT".into(),
        };
        assert!(approved(&c, &r.approved_sources));
        let root = std::env::temp_dir().join(format!(
            "composer-authorized-preflight-{}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        let root = root.canonicalize().unwrap();
        let selector = SelectDecode(std::cell::Cell::new(0));
        let node = composer_integration::PolyglotGraphNode {
            component: 0,
            depends_on: vec![],
            fields: vec![],
        };
        let expanded = candidate_preflight_cases(&r.slots[0], &node, &r.graph_cases).unwrap();
        assert_eq!(expanded.len(), 5);
        let (mut component, _) = materialize(
            &selector,
            &c,
            0,
            &root,
            &r,
            &expanded,
            &mut ProtocolCache::default(),
        )
        .unwrap();
        component.contract_cases = expanded;
        let result = composer_integration::preflight_verified_process_component(
            &component,
            &root.join("preflight"),
        );
        println!("decoder preflight verdict: {result:?}");
        result.unwrap();
        assert_eq!(selector.0.get(), 2);
    }

    #[test]
    #[ignore = "requires live public GitHub metadata and read-only source acquisition"]
    fn live_html_decoder_retrieval_and_static_capsule() {
        let mut counts = DiscoveryRejections::new();
        // Derive the query from the benchmark requirement using the production
        // recovery planner; no repository name or expected output is supplied.
        let queries = discovery_query_recovery::recovery_queries(
            "Decode HTML named and numeric character references",
            vec!["decode html".into(), "character references".into()],
        );
        let query = queries
            .iter()
            .find(|q| q.contains("encoding") && q.contains("decoding"))
            .expect("missing capability vocabulary");
        let report = composer_integration::discover_public_process_git_with_rejections(
            query,
            "Python",
            3,
            &[],
            &mut counts,
        )
        .unwrap();
        for candidate in &report.candidates {
            println!(
                "{} {} {}",
                candidate.repository, candidate.commit, candidate.entrypoint
            );
        }
        println!("rejections={counts:?}");
        let c = report
            .candidates
            .iter()
            .find(|c| {
                c.repository
                    .eq_ignore_ascii_case("https://github.com/PtechAmanja/codecrafter.git")
                    && c.entrypoint == "codecrafter/modules/html_module.py"
            })
            .expect("previously identified HTML decoder not retrieved");
        let hint = c.inspect_protocol().unwrap();
        assert!(hint.unary_apis.iter().any(|a| a.symbol == "decode"));
        let root = std::env::temp_dir().join(format!(
            "composer-static-html-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        // Static review only: no adapter generation, installation, import, or execution.
        // Exercise the canonical path spelling used by native construction.
        let canonical = root.canonicalize().unwrap();
        let repo = acquire_and_inspect_revision(
            &c.repository,
            &canonical.join("checkouts"),
            Some(&c.commit),
        )
        .unwrap();
        assert_eq!(repo.commit_sha, c.commit);
        assert!(!repo.inventory_truncated);
        let analysis = analyze_repository(&repo.checkout_path).unwrap();
        let entry = Path::new(&c.entrypoint);
        let source = fs::read_to_string(repo.checkout_path.join(entry)).unwrap();
        let interface: ReviewedProcessInterface=serde_json::from_value(json!({"description":"Decode HTML named and numeric character references","input":[{"name":"text","kind":"text","description":"encoded HTML entities"}],"output":[{"name":"decoded","kind":"text","description":"decoded text"}]})).unwrap();
        let (seeds, names) = materialization_seeds(
            &analysis,
            entry,
            SourceLanguage::Python,
            &interface,
            &source,
        )
        .unwrap();
        assert!(names.iter().any(|n| n == "decode"), "{names:?}");
        let capsule = root.join("review-capsule");
        create_feature_capsule(
            &analysis,
            &CapsuleOptions {
                capability_id: "html-review".into(),
                description: interface.description,
                seed_symbol_ids: seeds,
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let verified = verify_capsule(&capsule).unwrap();
        let m = &verified.manifest;
        assert_eq!(m.source_commit_sha.as_deref(), Some(c.commit.as_str()));
        assert_eq!(m.source_tree_sha.as_deref(), Some(repo.tree_sha.as_str()));
        assert!(!m.license_evidence_files.is_empty());
        for path in [
            "codecrafter/__init__.py",
            "codecrafter/modules/__init__.py",
            "codecrafter/modules/html_module.py",
            "codecrafter/main.py",
            "codecrafter/modules/base64_module.py",
            "codecrafter/modules/binary_module.py",
            "codecrafter/modules/hex_module.py",
            "codecrafter/modules/rot_module.py",
            "codecrafter/modules/url_module.py",
        ] {
            assert!(
                m.included_source_files.contains(&PathBuf::from(path)),
                "missing {path}"
            );
        }
        println!(
            "STATIC_CAPSULE commit={} tree={} files={:?} licenses={:?} shortlist={names:?}",
            repo.commit_sha, repo.tree_sha, m.included_source_files, m.license_evidence_files
        );
    }

    #[test]
    #[ignore = "requires live public GitHub metadata; search results can change"]
    fn live_description_recovery_finds_cardinal_word_callable() {
        let query = discovery_query_recovery::description_recovery_query(
            "Convert a nonnegative integer to English cardinal words",
            "number",
            "words",
        )
        .unwrap();
        let mut counts = DiscoveryRejections::new();
        let report = composer_integration::discover_recent_python_description_git(
            &query,
            3,
            &[],
            &mut counts,
        )
        .unwrap();
        let mut found = false;
        for c in report.candidates {
            let hint = c.inspect_protocol().unwrap();
            println!(
                "{} {} {} {:?}",
                c.repository,
                c.commit,
                c.entrypoint,
                hint.unary_apis
                    .iter()
                    .map(|a| &a.symbol)
                    .collect::<Vec<_>>()
            );
            if c.repository
                .eq_ignore_ascii_case("https://github.com/RealAoss/spelledout.git")
                && hint.unary_apis.iter().any(|a| a.symbol == "words")
            {
                found = true;
            }
        }
        println!("query={query}; rejections={counts:?}");
        assert!(
            found,
            "expected independently identified public candidate in live retrieval; no source execution"
        );
    }

    /// Exercise the production discovery seam (no construction) against fresh
    /// JavaScript requirements. The model supplies no hints, so retrieval must
    /// come from the requirement-grounded recovery query. Live metadata only;
    /// no source execution and no approval is inferred from discovery.
    #[test]
    #[ignore = "requires live public GitHub metadata; search rankings can change"]
    fn live_native_discovery_recovers_fresh_javascript_sources_and_admission_is_exact() {
        struct GroundedOnly;
        impl CompositionModel for GroundedOnly {
            fn complete(&self, _: &str, _: &Value) -> Result<String, String> {
                Err("model hints unavailable; requirement-grounded recovery only".into())
            }
        }
        let cases = [
            (
                "Count whitespace separated words in text",
                "value",
                "count",
                "count words string",
                "tenheadedlion/eleventy-plugin-wordcount-extended",
                "src/wordcount.js",
            ),
            (
                "Count newline separated lines in text",
                "value",
                "count",
                "count lines string",
                "jamestalmage/num-lines",
                "index.js",
            ),
            (
                "Remove accents in text",
                "value",
                "result",
                "remove accents string",
                "tyxla/remove-accents",
                "index.js",
            ),
        ];
        let root = std::env::temp_dir().join(format!(
            "composer-native-discovery-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let slots = cases
            .iter()
            .map(|(description, input, output, ..)| {
                serde_json::from_value::<DiscoverySlot>(json!({
                    "interface":{
                        "description":description,
                        "input":[{"name":input,"kind":"text","description":*description}],
                        "output":[{"name":output,"kind":"text","description":format!("Result of: {description}")}]
                    },
                    "required_language":"JavaScript",
                    "contract_cases":[]
                }))
                .unwrap()
            })
            .collect::<Vec<_>>();
        let request = DiscoveredGraphRequest {
            requirement: "Build a JavaScript text analysis application".into(),
            slots,
            graph_cases: vec![],
            target_root: root.join("target"),
            output_root: root.join("output"),
            python_image_id: String::new(),
            node_image_id: String::new(),
            approved_sources: vec![],
            reviewed_bundles: vec![],
            excluded_owners: vec![],
            allow_single_runtime: true,
            manifest_provisioning: None,
        };
        let started = std::time::Instant::now();
        let report = discover_graph_component_candidates(&GroundedOnly, &request).unwrap();
        let slots = report["slots"].as_array().unwrap();
        assert_eq!(slots.len(), cases.len());
        for (i, (description, _, _, expected_query, expected_repo, expected_path)) in
            cases.iter().enumerate()
        {
            let attempted = report["discovery_diagnostics"][i]["attempted_queries"]
                .as_array()
                .unwrap();
            assert!(
                attempted
                    .iter()
                    .any(|q| q["query"] == *expected_query && q["description_search"] == true),
                "slot {i} did not use the grounded description search: {attempted:?}"
            );
            let candidates = slots[i]["candidates"].as_array().unwrap();
            let found = candidates
                .iter()
                .find(|c| {
                    c["repository"].as_str().is_some_and(|r| {
                        r.eq_ignore_ascii_case(&format!("https://github.com/{expected_repo}.git"))
                    }) && c["entrypoint"] == *expected_path
                })
                .unwrap_or_else(|| {
                    panic!(
                        "slot {i} ({description}) did not recover {expected_repo}/{expected_path}: {candidates:?}"
                    )
                });
            let commit = found["commit"].as_str().unwrap();
            assert!(valid_pin(commit), "slot {i}: invalid pin {commit}");
            let preflight = slots[i]["protocol_preflight"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| {
                    p["repository"] == found["repository"] && p["entrypoint"] == found["entrypoint"]
                })
                .expect("missing protocol preflight for recovered source");
            let hint = &preflight["hint"];
            assert!(
                hint["direct_json_process_hint"] == true
                    || (hint["library_export_marker"] == true
                        && hint["stdin_marker"] == false
                        && hint["stdout_marker"] == false),
                "slot {i}: recovered source lacks a callable process contract: {hint}"
            );
            // Admission remains exact: discovery never grants review by itself.
            let candidate = ProcessGitCandidate {
                repository: found["repository"].as_str().unwrap().into(),
                commit: commit.into(),
                language: "JavaScript".into(),
                entrypoint: found["entrypoint"].as_str().unwrap().into(),
                description: description.to_string(),
                declared_license: "MIT".into(),
            };
            let approval =
                |repository: &str, commit: &str, license_reviewed: bool| ReviewedSourceApproval {
                    repository: repository.into(),
                    commit: commit.into(),
                    license_reviewed,
                    entrypoint: None,
                };
            assert!(approved(
                &candidate,
                &[approval(&candidate.repository, &candidate.commit, true)]
            ));
            assert!(!approved(
                &candidate,
                &[approval(&candidate.repository, &"0".repeat(40), true)]
            ));
            assert!(!approved(
                &candidate,
                &[approval(
                    "https://github.com/example/other.git",
                    &candidate.commit,
                    true
                )]
            ));
            assert!(!approved(
                &candidate,
                &[approval(&candidate.repository, &candidate.commit, false)]
            ));
            println!(
                "NATIVE_DISCOVERY slot={i} repo={} pin={} entry={}",
                candidate.repository, candidate.commit, candidate.entrypoint
            );
        }
        println!(
            "NATIVE_DISCOVERY_VERIFIED slots={} elapsed={:.3}s",
            cases.len(),
            started.elapsed().as_secs_f64()
        );
    }

    #[test]
    fn named_commonjs_callable_can_seed_a_capsule() {
        let root = std::env::temp_dir().join(format!(
            "composer-named-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        let source = "exports.name = 'fixture';\nexports.render = function (text) { return text.trim(); };\nif (false) { exports.hidden = function (text) { return text; }; }";
        let checkout = root.join("source");
        fs::create_dir(&checkout).unwrap();
        fs::write(checkout.join("index.js"), source).unwrap();
        let graph = analyze_repository(&checkout).unwrap();
        let interface: ReviewedProcessInterface=serde_json::from_value(json!({"description":"Trim text","input":[{"name":"text","kind":"text","description":"source"}],"output":[{"name":"trimmed","kind":"text","description":"result"}]})).unwrap();
        let (seeds, _) = materialization_seeds(
            &graph,
            Path::new("index.js"),
            SourceLanguage::JavaScript,
            &interface,
            source,
        )
        .unwrap();
        let names = graph
            .symbols
            .iter()
            .filter(|s| seeds.contains(&s.id))
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["render"]);
        assert!(!graph.symbols.iter().any(|s| s.name == "hidden"));
        let capsule = root.join("capsule");
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "named-export".into(),
                description: interface.description,
                seed_symbol_ids: seeds,
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let verified = verify_capsule(&capsule).unwrap();
        assert!(
            verified
                .manifest
                .included_source_files
                .contains(&PathBuf::from("index.js"))
        );
    }

    #[test]
    fn large_js_module_seeds_direct_export_without_counting_private_helpers() {
        let root = std::env::temp_dir().join(format!(
            "composer-large-js-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        let checkout = root.join("source");
        fs::create_dir(&checkout).unwrap();
        let mut body = (0..12)
            .map(|i| format!("function helper{i}(x) {{ return x; }}\n"))
            .collect::<String>();
        body.push_str("function publicTransform(value) { return helper11(value); }\n");
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Transform text","input":[{"name":"text","kind":"text","description":"source"}],
            "output":[{"name":"result","kind":"text","description":"result"}]
        })).unwrap();
        let entry = Path::new("index.js");
        for (label, suffix) in [
            (
                "valid",
                "module.exports = publicTransform;\nmodule.exports.default = publicTransform;",
            ),
            (
                "ambiguous",
                "module.exports = publicTransform;\nmodule.exports = helper1;",
            ),
            ("nested", "if (false) { module.exports = publicTransform; }"),
        ] {
            let source = format!("{body}{suffix}\n");
            fs::write(checkout.join(entry), &source).unwrap();
            let graph = analyze_repository(&checkout).unwrap();
            let result = materialization_seeds(
                &graph,
                entry,
                SourceLanguage::JavaScript,
                &interface,
                &source,
            );
            if label != "valid" {
                assert!(result.is_err(), "{label}");
                continue;
            }
            let (seeds, shortlist) = result.unwrap();
            assert_eq!(shortlist, ["publicTransform"]);
            assert_eq!(seeds.len(), 1);
            assert_eq!(
                graph
                    .symbols
                    .iter()
                    .find(|s| s.id == seeds[0])
                    .unwrap()
                    .name,
                "publicTransform"
            );
            let capsule = root.join("capsule");
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: "large-js-export".into(),
                    description: interface.description.clone(),
                    seed_symbol_ids: seeds,
                    output_dir: capsule.clone(),
                },
            )
            .unwrap();
            let verified = verify_capsule(&capsule).unwrap();
            let file = verified
                .manifest
                .files
                .iter()
                .find(|f| f.file_kind == "source" && f.source_path.as_deref() == Some(entry))
                .unwrap();
            assert_eq!(
                fs::read(verified.root.join(&file.capsule_path)).unwrap(),
                source.as_bytes()
            );
            assert_eq!(
                composer_intelligence::inspect_js_commonjs_default_binding(&source).as_deref(),
                Some("publicTransform")
            );
        }
    }

    #[test]
    #[ignore = "requires exact previously reviewed offline bundle; static inspection only"]
    fn reviewed_large_js_bundle_materializes_export_without_execution() {
        use sha2::{Digest, Sha256};
        let bundle = PathBuf::from(
            std::env::var_os("COMPOSER_REVIEWED_JS_BUNDLE").expect("reviewed bundle path"),
        );
        let evidence: Value = serde_json::from_str(include_str!("../../../docs/validation/identifier-utf8-dependency-and-fixture-preflight-20261209.json")).unwrap();
        let candidate = &evidence["candidates"][1];
        let repo_url = candidate["repository"].as_str().unwrap();
        let pin = candidate["commit"].as_str().unwrap();
        let tree = candidate["tree"].as_str().unwrap();
        let digest = "23552aa771ca0f0b09fa4336a4c55ff713c0dd35d204e610878c8619c8c2d77d";
        let repo = acquire_scoped_bundle(repo_url, pin, tree, digest, &bundle).unwrap();
        assert!(!repo.inventory_truncated);
        let entry = Path::new(candidate["entrypoint"].as_str().unwrap());
        let source = fs::read_to_string(repo.checkout_path.join(entry)).unwrap();
        let graph = analyze_repository(&repo.checkout_path).unwrap();
        let total = graph
            .symbols
            .iter()
            .filter(|s| {
                s.file_path == entry
                    && s.parent_symbol_id.is_none()
                    && matches!(s.kind, SymbolKind::Function | SymbolKind::Class)
            })
            .count();
        assert!(total > 8, "original cap must be reproduced");
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Count UTF-8 bytes in a string",
            "input":[{"name":"text","kind":"text","description":"source text"}],
            "output":[{"name":"bytes","kind":"integer","description":"byte count"}]
        }))
        .unwrap();
        let (seeds, shortlist) = materialization_seeds(
            &graph,
            entry,
            SourceLanguage::JavaScript,
            &interface,
            &source,
        )
        .unwrap();
        assert_eq!(seeds.len(), 1);
        assert_eq!(shortlist, ["sizeof"]);
        assert_eq!(
            composer_intelligence::inspect_js_commonjs_default_binding(&source).as_deref(),
            Some("sizeof")
        );
        let root = std::env::temp_dir().join(format!(
            "composer-reviewed-js-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        let capsule = root.join("capsule");
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "reviewed-js-static".into(),
                description: interface.description,
                seed_symbol_ids: seeds,
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let verified = verify_capsule(&capsule).unwrap();
        let m = &verified.manifest;
        assert_eq!(m.source_commit_sha.as_deref(), Some(pin));
        assert_eq!(m.source_tree_sha.as_deref(), Some(tree));
        assert_eq!(m.source_repository_url.as_deref(), Some(repo_url));
        assert!(!m.license_evidence_files.is_empty());
        for f in &m.files {
            let rel = f
                .source_path
                .as_ref()
                .expect("source provenance")
                .to_string_lossy()
                .replace('\\', "/");
            let observed = format!(
                "{:x}",
                Sha256::digest(fs::read(verified.root.join(&f.capsule_path)).unwrap())
            );
            assert_eq!(
                candidate["files_sha256"][&rel].as_str(),
                Some(observed.as_str()),
                "reviewed file {rel}"
            );
        }
        let manifest_digest = verified.verification.manifest_sha256.clone();
        let source_count = m.included_source_files.len();
        let file_count = m.files.len();
        let scratch = repo.checkout_path.parent().unwrap().to_path_buf();
        repo.close().unwrap();
        assert!(!scratch.exists());
        assert_eq!(
            verify_capsule(&capsule)
                .unwrap()
                .verification
                .manifest_sha256,
            manifest_digest
        );
        println!(
            "STATIC_JS_EXPORT top_level={total} seeds=1 binding=sizeof runtime_export=default source_files={source_count} verified_files={file_count} manifest_sha256={manifest_digest} upstream_execution=false"
        );
    }

    #[test]
    fn large_python_module_selects_relevant_late_callable() {
        let root = std::env::temp_dir().join(format!(
            "composer-large-module-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        let mut source = (0..24)
            .map(|i| format!("def unrelated_{i}(raw: str) -> int:\n    return 0\n"))
            .collect::<String>();
        source.push_str(
            "def parse_quantity(raw: str, radix=10) -> int:\n    return int(raw,radix)\n",
        );
        source.push_str("def parse_quantity_text(raw: str) -> str:\n    return raw\n");
        fs::write(root.join("quantities.py"), &source).unwrap();
        let graph = analyze_repository(&root).unwrap();
        let interface: ReviewedProcessInterface=serde_json::from_value(json!({"description":"Parse quantity","input":[{"name":"raw","kind":"text","description":"quantity text"}],"output":[{"name":"quantity","kind":"integer","description":"quantity"}]})).unwrap();
        let (seeds, names) = materialization_seeds(
            &graph,
            Path::new("quantities.py"),
            SourceLanguage::Python,
            &interface,
            &source,
        )
        .unwrap();
        assert!(seeds.len() <= 8);
        assert_eq!(names.first().map(String::as_str), Some("parse_quantity"));
        assert!(!names.iter().any(|n| n == "parse_quantity_text"));
        let selected = graph
            .symbols
            .iter()
            .find(|s| s.name == "parse_quantity")
            .unwrap();
        assert!(seeds.contains(&selected.id));
    }

    #[test]
    #[ignore = "requires live public npm and GitHub metadata"]
    fn live_registry_recovery_recovers_published_parser_from_discovered_pin() {
        // Retained discovery evidence, not a production candidate catalog.
        let original = ProcessGitCandidate {
            repository: "https://github.com/bendrucker/parse-int.git".into(),
            commit: "c2ccf4d64dec397367c11b566f3ceda34bb4401c".into(),
            language: "JavaScript".into(),
            entrypoint: "index.js".into(),
            description: "Strict integer parsing".into(),
            declared_license: "MIT".into(),
        };
        let mut counts = DiscoveryRejections::new();
        let mut hints = Vec::new();
        let (recovered, attempts) = recover_registry_candidates(
            "Parse a base-ten integer string",
            std::slice::from_ref(&original),
            &[],
            |query| {
                discover_npm_process_git_with_reviewed_tags(
                    query,
                    3,
                    &[],
                    &mut counts,
                    &|_, _| false,
                    &mut hints,
                )
                .unwrap()
            },
        );
        println!("attempts={attempts}, recovered={recovered:?}, rejections={counts:?}");
        assert_eq!(attempts, 1);
        assert!(
            recovered
                .iter()
                .any(|c| c.commit == "65aa75418551570a249817ab1b6fe103441ad6da"
                    && c.repository.eq_ignore_ascii_case(&original.repository)
                    && c.entrypoint == original.entrypoint)
        );
        assert!(recovered.iter().all(|c| !approved(c, &[])));
    }

    #[test]
    #[ignore = "requires retained discovery metadata and live npm/GitHub; read-only"]
    fn live_registry_recovery_from_retained_reviewed_pool() {
        #[derive(Deserialize)]
        struct Fixture {
            purpose: String,
            pool: Vec<ProcessGitCandidate>,
            approvals: Vec<ReviewedSourceApproval>,
        }
        let path = std::env::var("COMPOSER_REGISTRY_RECOVERY_FIXTURE").unwrap();
        let fixture: Fixture = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert!(!fixture.pool.iter().any(|c| approved(c, &fixture.approvals)));
        let mut counts = DiscoveryRejections::new();
        let mut hints = Vec::new();
        let mut queries = vec![];
        let (recovered, attempts) = recover_registry_candidates(
            &fixture.purpose,
            &fixture.pool,
            &fixture.approvals,
            |query| {
                queries.push(query.to_string());
                discover_npm_process_git_with_reviewed_tags(
                    query,
                    3,
                    &[],
                    &mut counts,
                    &|repo, pin| {
                        fixture.approvals.iter().any(|a| {
                            a.license_reviewed
                                && valid_pin(&a.commit)
                                && a.commit.eq_ignore_ascii_case(pin)
                                && normalize_repo(&a.repository)
                                    .ok()
                                    .zip(normalize_repo(repo).ok())
                                    .is_some_and(|(a, b)| a == b)
                        })
                    },
                    &mut hints,
                )
                .unwrap()
            },
        );
        println!(
            "queries={queries:?} attempts={attempts} recovered={recovered:?} rejections={counts:?}"
        );
        assert!(attempts <= 2);
        assert!(recovered.iter().any(|c| approved(c, &fixture.approvals)));
        assert!(recovered.iter().all(|c| fixture.pool.iter().any(|p| {
            normalize_repo(&p.repository).ok() == normalize_repo(&c.repository).ok()
                && p.entrypoint == c.entrypoint
        })));
    }

    #[test]
    fn incremental_registry_recovery_reserves_probes_for_discovered_reviewed_releases() {
        let make = |name: &str, pin: &str| ProcessGitCandidate {
            repository: format!("https://github.com/example/{name}.git"),
            commit: pin.repeat(40),
            language: "JavaScript".into(),
            entrypoint: "index.js".into(),
            description: "Escape text".into(),
            declared_license: "MIT".into(),
        };
        let unrelated = make("escape-other", "a");
        let head = make("escape-reviewed", "b");
        let release = make("escape-reviewed", "c");
        let second = make("escape-second", "d");
        let second_release = make("escape-second", "e");
        let approvals = [&release, &second_release]
            .into_iter()
            .map(|c| ReviewedSourceApproval {
                repository: c.repository.clone(),
                commit: c.commit.clone(),
                license_reviewed: true,
                entrypoint: None,
            })
            .collect::<Vec<_>>();
        let mut budget = RegistryRecoveryBudget::default();
        let mut queries = vec![];
        let mut lookup = |q: &str| {
            queries.push(q.to_owned());
            if q == "escape reviewed" {
                vec![make("escape-impostor", "c"), release.clone()]
            } else if q == "escape second" {
                vec![second_release.clone()]
            } else {
                vec![]
            }
        };
        let early = recover_registry_candidates_scoped(
            "Escape text",
            std::slice::from_ref(&unrelated),
            &approvals,
            &mut budget,
            true,
            &mut lookup,
        );
        assert!(early.is_empty());
        assert!(budget.visited.is_empty());
        let pool = vec![unrelated.clone(), head.clone()];
        let found = recover_registry_candidates_scoped(
            "Escape text",
            &pool,
            &approvals,
            &mut budget,
            true,
            &mut lookup,
        );
        assert_eq!(found.len(), 1);
        assert!(approved(&found[0], &approvals));
        assert_eq!(budget.visited.len(), 1);
        assert!(
            recover_registry_candidates_scoped(
                "Escape text",
                &pool,
                &approvals,
                &mut budget,
                true,
                &mut lookup
            )
            .is_empty()
        );
        let mut pool = pool;
        pool.push(second);
        let found = recover_registry_candidates_scoped(
            "Escape text",
            &pool,
            &approvals,
            &mut budget,
            true,
            &mut lookup,
        );
        assert_eq!(found.len(), 1);
        assert!(approved(&found[0], &approvals));
        assert_eq!(budget.visited.len(), 2);
        assert!(
            recover_registry_candidates_scoped(
                "Escape text",
                &pool,
                &approvals,
                &mut budget,
                false,
                &mut lookup
            )
            .is_empty()
        );
        assert_eq!(queries, vec!["escape reviewed", "escape second"]);
    }

    #[test]
    fn registry_recovery_is_bounded_and_retains_exact_repository_identity() {
        let make = |owner: &str, name: &str, pin: &str, description: &str| ProcessGitCandidate {
            repository: format!("https://github.com/{owner}/{name}.git"),
            commit: pin.repeat(40),
            language: "JavaScript".into(),
            entrypoint: "index.js".into(),
            description: description.into(),
            declared_license: "MIT".into(),
        };
        let pool = vec![
            make("one", "parse-quantity", "a", "Parse quantity"),
            make("one", "parse-quantity", "b", "Parse quantity"),
            make("two", "quantity-parser", "c", "Parse quantity"),
            make("three", "quantity-reader", "d", "Quantity"),
        ];
        let mut queries = Vec::new();
        let (recovered, attempts) =
            recover_registry_candidates("Parse quantity", &pool, &[], |q| {
                queries.push(q.to_string());
                if q == "parse quantity" {
                    vec![
                        make("one", "parse-quantity", "e", "npm release"),
                        make("impostor", "parse-quantity", "f", "same name"),
                    ]
                } else {
                    vec![make("two", "quantity-parser", "9", "npm release")]
                }
            });
        assert_eq!(attempts, 2);
        assert_eq!(queries, vec!["parse quantity", "quantity parser"]);
        assert_eq!(
            recovered
                .iter()
                .map(|c| c.commit.as_str())
                .collect::<Vec<_>>(),
            vec!["e".repeat(40), "9".repeat(40)]
        );
        assert!(recovered.iter().all(|c| !approved(c, &[])));
        assert_eq!(pool.len(), 4);
    }

    #[test]
    fn registry_recovery_prioritizes_discovered_repository_with_reviewed_revision() {
        let make = |name: &str, description: &str, pin: &str| ProcessGitCandidate {
            repository: format!("https://github.com/example/{name}.git"),
            commit: pin.repeat(40),
            language: "JavaScript".into(),
            entrypoint: "index.js".into(),
            description: description.into(),
            declared_license: "MIT".into(),
        };
        let pool = vec![
            make("parse-quantity", "Parse quantity", "a"),
            make("quantity-parser", "Parse quantity", "b"),
            make("conversion", "Quantity utility", "c"),
        ];
        let release = make("conversion", "Quantity utility", "d");
        let approvals = vec![
            ReviewedSourceApproval {
                repository: release.repository.clone(),
                commit: release.commit.clone(),
                license_reviewed: true,
                entrypoint: None,
            },
            ReviewedSourceApproval {
                repository: "https://github.com/example/undiscovered.git".into(),
                commit: "e".repeat(40),
                license_reviewed: true,
                entrypoint: None,
            },
        ];
        let mut queries = vec![];
        let (recovered, attempts) =
            recover_registry_candidates("Parse quantity", &pool, &approvals, |q| {
                queries.push(q.to_string());
                if q == "conversion" {
                    vec![release.clone()]
                } else {
                    vec![]
                }
            });
        assert_eq!(attempts, 2);
        assert_eq!(queries[0], "conversion");
        assert!(!queries.iter().any(|q| q == "undiscovered"));
        assert_eq!(recovered.len(), 1);
        assert!(approved(&recovered[0], &approvals));
        assert!(!approved(&pool[2], &approvals));
    }

    #[test]
    fn named_default_exports_preserve_advisory_callable_relevance() {
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Escape XML text content",
            "input":[{"name":"raw","kind":"text","description":"raw text"}],
            "output":[{"name":"escaped","kind":"text","description":"escaped text"}]
        }))
        .unwrap();
        let relevant = composer_integration::inspect_unary_source(
            "JavaScript",
            "index.js",
            "function escapeXmlText(value) { return encode(value); } module.exports = escapeXmlText;",
        );
        let generic = composer_integration::inspect_unary_source(
            "JavaScript",
            "index.js",
            "module.exports = function(value) { return encode(value); };",
        );
        let rows = callable_observations(&interface, &interface.description, &relevant);
        let other = callable_observations(&interface, &interface.description, &generic);
        assert_eq!(rows[0]["symbol"], "default");
        assert_eq!(rows[0]["type_evidence"], "unknown_type");
        assert!(
            rows[0]["callable_name_match_score"].as_u64().unwrap()
                > other[0]["callable_name_match_score"].as_u64().unwrap()
        );
        assert_eq!(rows[0]["behavior_verified"], false);
    }

    #[test]
    fn compact_destination_ranks_relevant_typed_callable_first() {
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Convert camelCase identifier to snake_case",
            "input":[{"name":"text","kind":"text","description":"identifier"}],
            "output":[{"name":"result","kind":"text","description":"converted identifier"}]
        }))
        .unwrap();
        let apis = composer_integration::inspect_unary_source(
            "Python",
            "fixture.py",
            "def camelcase(x: str) -> str:\n    return x\n\ndef snakecase(x: str) -> str:\n    return x\n\ndef uppercase(x: str) -> str:\n    return x\n",
        );
        let rows = callable_observations(&interface, &interface.description, &apis);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["symbol"], "snakecase");
        assert_eq!(rows[0]["type_evidence"], "declared_compatible");
        assert!(rows[0]["callable_name_match_score"].as_u64().unwrap() > 0);
        assert!(rows.iter().all(|r| r["behavior_verified"] == false));
    }

    #[test]
    fn callable_preflight_separates_real_ast_type_evidence_from_unknowns() {
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Parse quantity",
            "input":[{"name":"raw","kind":"text","description":"quantity text"}],
            "output":[{"name":"quantity","kind":"integer","description":"integer quantity"}]
        }))
        .unwrap();
        let apis = composer_integration::inspect_unary_source(
            "Python",
            "quantity.py",
            "def parse_quantity(raw: str) -> int:\n    return int(raw)\n\ndef format_quantity(raw: str) -> str:\n    return raw\n\ndef unrelated(raw):\n    return raw\n",
        );
        let rows = callable_observations(&interface, "Parse quantity", &apis);
        let find = |symbol: &str| rows.iter().find(|r| r["symbol"] == symbol).unwrap();
        assert_eq!(
            find("parse_quantity")["type_evidence"],
            "declared_compatible"
        );
        assert_eq!(
            find("format_quantity")["type_evidence"],
            "contradictory_type"
        );
        assert_eq!(find("unrelated")["type_evidence"], "unknown_type");
        assert_eq!(callable_rank(&rows), 3);
        assert!(rows.iter().all(|r| r["behavior_verified"] == false));
        let js = composer_integration::inspect_unary_source(
            "JavaScript",
            "index.js",
            "module.exports = function(raw) { return true; };",
        );
        let js_rows = callable_observations(&interface, "Parse quantity", &js);
        assert_eq!(js_rows.len(), 1);
        assert_eq!(js_rows[0]["type_evidence"], "contradictory_type");
        assert_eq!(callable_rank(&js_rows), 0);
        let js = composer_integration::inspect_unary_source(
            "JavaScript",
            "index.js",
            "module.exports = function(raw) { return parseInt(raw, 10); };",
        );
        let rows = callable_observations(&interface, "Parse quantity", &js);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["type_evidence"], "unknown_type");
        assert_eq!(callable_rank(&rows), 1);
    }
    #[test]
    fn search_purposes_are_bound_to_inferred_architecture_not_slot_order() {
        let node =
            |id: &str, purpose: &str, depends_on: Vec<String>| composer_core::SubsystemPlan {
                id: id.into(),
                title: id.into(),
                purpose: purpose.into(),
                depends_on,
                risk: composer_core::DecisionRisk::High,
            };
        let plan = composer_core::compile_inferred_architecture(
            "Build a text analysis application",
            &[
                node("inferred-normalize", "Normalize Unicode labels", vec![]),
                node(
                    "inferred-count",
                    "Count tokens in normalized labels",
                    vec!["inferred-normalize".into()],
                ),
            ],
        )
        .unwrap();
        let assignments = std::collections::BTreeMap::from([
            ("inferred-normalize".to_string(), 1usize),
            ("inferred-count".to_string(), 0usize),
        ]);
        let purposes = bound_search_purposes(&plan, &assignments, 2).unwrap();
        assert_eq!(
            purposes,
            vec![
                "Count tokens in normalized labels",
                "Normalize Unicode labels"
            ]
        );
        let duplicate = std::collections::BTreeMap::from([
            ("inferred-normalize".to_string(), 0usize),
            ("inferred-count".to_string(), 0usize),
        ]);
        assert!(bound_search_purposes(&plan, &duplicate, 2).is_err());
        assert!(bound_search_purposes(&plan, &assignments, 3).is_err());
    }

    #[test]
    fn abstention_recovery_uses_only_remaining_exact_approved_candidates() {
        struct Reply(&'static str);
        impl CompositionModel for Reply {
            fn complete(&self, _: &str, input: &Value) -> Result<String, String> {
                assert!(!input.to_string().contains("expected_output"));
                Ok(self.0.into())
            }
        }
        let make = |name: &str, pin: &str| ProcessGitCandidate {
            repository: format!("https://github.com/example/{name}.git"),
            commit: pin.repeat(40),
            language: "Python".into(),
            entrypoint: "main.py".into(),
            description: name.into(),
            declared_license: "MIT".into(),
        };
        let pool = vec![
            make("used", "a"),
            make("rejected", "b"),
            make("unapproved", "c"),
            make("normalize-label", "d"),
            make("normalize-label", "e"),
            make("other", "f"),
        ];
        let approvals = [0, 1, 3, 5]
            .iter()
            .map(|&i| ReviewedSourceApproval {
                repository: pool[i].repository.clone(),
                commit: pool[i].commit.clone(),
                license_reviewed: true,
                entrypoint: None,
            })
            .collect::<Vec<_>>();
        let used = BTreeSet::from([normalize_repo(&pool[0].repository).unwrap()]);
        let mut rejected = BTreeSet::from([1]);
        let reply = Reply(r#"{"candidate_id":null}"#);
        let pick = |rejected: &BTreeSet<usize>, model: &dyn CompositionModel| {
            let eligible = eligible_candidates(&pool, &approvals, &used, rejected);
            let choices = eligible
                .iter()
                .map(|(i, _)| json!({"candidate_id":format!("candidate-{i}")}))
                .collect();
            choose_eligible_candidate(model, "Normalize label", &eligible, choices)
        };
        assert!(pick(&rejected, &Reply(r#"{"candidate_id":"candidate-4"}"#)).is_err());
        let (first, fallback) = pick(&rejected, &reply).unwrap();
        assert_eq!(first.0, 3);
        assert!(fallback);
        rejected.insert(first.0);
        let (second, fallback) = pick(&rejected, &reply).unwrap();
        assert_eq!(second.0, 5);
        assert!(!fallback);
        struct NoModel;
        impl CompositionModel for NoModel {
            fn complete(&self, _: &str, _: &Value) -> Result<String, String> {
                panic!("singleton must not invoke model")
            }
        }
        let (chosen, fallback) = pick(&rejected, &NoModel).unwrap();
        assert_eq!(chosen.0, 5);
        assert!(!fallback);
        rejected.insert(second.0);
        assert!(pick(&rejected, &reply).is_err());
    }

    #[test]
    fn recovery_never_reuses_rejected_or_unapproved_candidates() {
        let candidate = |name: &str| ProcessGitCandidate {
            repository: format!("https://github.com/example/{name}.git"),
            commit: "a".repeat(40),
            language: "Python".into(),
            entrypoint: "main.py".into(),
            description: "test".into(),
            declared_license: "MIT".into(),
        };
        let pool = vec![
            candidate("first"),
            candidate("second"),
            candidate("unapproved"),
        ];
        let approvals = pool[..2]
            .iter()
            .map(|c| ReviewedSourceApproval {
                repository: c.repository.clone(),
                commit: c.commit.clone(),
                license_reviewed: true,
                entrypoint: None,
            })
            .collect::<Vec<_>>();
        let mut rejected = BTreeSet::new();
        let mut used = BTreeSet::new();
        assert_eq!(
            eligible_candidates(&pool, &approvals, &used, &rejected)
                .iter()
                .map(|x| x.0)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
        rejected.insert(0);
        assert_eq!(
            eligible_candidates(&pool, &approvals, &used, &rejected)[0].0,
            1
        );
        used.insert(normalize_repo(&pool[1].repository).unwrap());
        assert!(eligible_candidates(&pool, &approvals, &used, &rejected).is_empty());
    }
    #[test]
    fn approvals_are_exact_and_not_model_granted() {
        let c = ProcessGitCandidate {
            repository: "https://github.com/example/project.git".into(),
            commit: "a".repeat(40),
            language: "Python".into(),
            entrypoint: "main.py".into(),
            description: "test".into(),
            declared_license: "MIT".into(),
        };
        let mut a = ReviewedSourceApproval {
            repository: "https://github.com/Example/Project".into(),
            commit: "a".repeat(40),
            license_reviewed: true,
            entrypoint: None,
        };
        assert!(approved(&c, &[a.clone()]));
        a.entrypoint = Some("other.py".into());
        assert!(!approved(&c, &[a.clone()]));
        a.entrypoint = Some("main.py".into());
        assert!(approved(&c, &[a.clone()]));
        let mut sibling = c.clone();
        sibling.entrypoint = "src/other.py".into();
        assert!(!approved(&sibling, &[a.clone()]));
        a.license_reviewed = false;
        assert!(!approved(&c, &[a.clone()]));
        a.license_reviewed = true;
        a.commit = "b".repeat(40);
        assert!(!approved(&c, &[a.clone()]));
        a.commit = "a".repeat(40);
        a.repository = "https://example.org/example/project".into();
        assert!(!approved(&c, &[a]));
        assert!(!approved(&c, &[]));
    }
}

#[cfg(test)]
#[test]
#[ignore = "read-only public metadata and pinned source inspection; no upstream execution"]
fn live_h13_reviewed_context_retrieval() {
    let query = discovery_query_recovery::operation_context_query(
        "Escape ampersands and angle brackets for HTML text content",
    )
    .unwrap();
    let approved_source = ReviewedSourceApproval {
        repository: "https://github.com/jstransformers/jstransformer-escape-html.git".into(),
        commit: "0f03a5e07c889b5543442b22e214e0fb50174ae6".into(),
        license_reviewed: true,
        entrypoint: Some("index.js".into()),
    };
    let root = std::env::temp_dir().join("composer-readonly-h13-context");
    let request = DiscoveredGraphRequest {
        requirement: "HTML text transformation".into(),
        slots: vec![],
        graph_cases: vec![],
        target_root: root.join("target"),
        output_root: root.join("output"),
        python_image_id: String::new(),
        node_image_id: String::new(),
        approved_sources: vec![approved_source.clone()],
        reviewed_bundles: vec![],
        excluded_owners: vec![],
        allow_single_runtime: true,
        manifest_provisioning: None,
    };
    let mut counts = DiscoveryRejections::new();
    let rows = reviewed_context_candidates(&query, &request, &mut counts, &mut vec![]).unwrap();
    println!("READ_ONLY_CONTEXT query={query:?} rows={rows:?} counts={counts:?}");
    assert_eq!(rows.len(), 1);
    assert!(approved(&rows[0], &[approved_source]));
    let mut wrong = request;
    wrong.approved_sources[0].entrypoint = Some("other.js".into());
    assert!(!approved(&rows[0], &wrong.approved_sources));
}

#[cfg(test)]
mod offline_bundle_tests {
    use super::*;
    #[test]
    fn reviewed_bundle_materialization_refuses_substitution_before_model_or_execution() {
        use sha2::{Digest, Sha256};

        struct NoModel;
        impl CompositionModel for NoModel {
            fn complete(&self, _: &str, _: &Value) -> Result<String, String> {
                panic!("invalid offline source must not reach model selection")
            }
        }

        let root = std::env::temp_dir().join(format!(
            "composer-bundle-route-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let _cleanup = Scratch(root.clone());
        let fixture = root.join("owned");
        fs::create_dir(&fixture).unwrap();
        let git = |args: &[&str]| {
            let out = composer_repository::hardened_git_command()
                .arg("-C")
                .arg(&fixture)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "fixture Git: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "--quiet", "--template=", "--object-format=sha1"]);
        // Deliberately omit the reviewed index.js entrypoint. Even a genuine
        // reviewed bundle must not be materialized with another callable.
        fs::write(fixture.join("other.js"), "module.exports = x => x;\n").unwrap();
        fs::write(fixture.join("LICENSE"), "First-party fixture only\n").unwrap();
        git(&["add", "--", "other.js", "LICENSE"]);
        git(&[
            "-c",
            "user.name=Composer Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "owned static fixture",
        ]);
        let pin = git(&["rev-parse", "HEAD"]);
        let tree = git(&["rev-parse", "HEAD^{tree}"]);
        let path = root.join("source.bundle");
        git(&["bundle", "create", path.to_str().unwrap(), "HEAD"]);
        let original = fs::read(&path).unwrap();
        let digest = format!("{:x}", Sha256::digest(&original));
        let candidate = ProcessGitCandidate {
            repository: "https://github.com/example/owned-bundle-fixture.git".into(),
            commit: pin.clone(),
            language: "JavaScript".into(),
            entrypoint: "index.js".into(),
            description: "Owned fixture".into(),
            declared_license: "MIT".into(),
        };
        let approval = ReviewedSourceApproval {
            repository: candidate.repository.clone(),
            commit: pin.clone(),
            license_reviewed: true,
            entrypoint: Some(candidate.entrypoint.clone()),
        };
        let bundle = ReviewedSourceBundle {
            repository: candidate.repository.clone(),
            commit: pin,
            tree,
            entrypoint: candidate.entrypoint.clone(),
            sha256: digest.clone(),
            path: path.clone(),
        };
        let slot = DiscoverySlot {
            interface: ReviewedProcessInterface {
                description: "Owned fixture".into(),
                input: vec![],
                output: vec![],
            },
            required_language: Some("JavaScript".into()),
            contract_cases: vec![],
        };
        let mut request = DiscoveredGraphRequest {
            requirement: "First-party offline acquisition refusal fixture".into(),
            slots: vec![slot.clone(), slot],
            graph_cases: vec![],
            target_root: root.clone(),
            output_root: root.join("publication"),
            python_image_id: String::new(),
            node_image_id: String::new(),
            approved_sources: vec![approval],
            reviewed_bundles: vec![bundle],
            excluded_owners: vec![],
            allow_single_runtime: true,
            manifest_provisioning: None,
        };
        validate_request(&request).unwrap();
        let check = |r: &DiscoveredGraphRequest, expected: &str| {
            let error = materialize(
                &NoModel,
                &candidate,
                0,
                &root,
                r,
                &[],
                &mut ProtocolCache::default(),
            )
            .expect_err("fixture must stop before capsule or execution");
            assert!(
                error.message.contains(expected),
                "unexpected failure: {:?}",
                error
            );
            assert!(!error.dependency_stage);
            assert!(!root.join("component-0").exists());
            assert!(!r.output_root.exists());
        };
        check(&request, "entrypoint not successfully analyzed");
        request.reviewed_bundles[0].sha256 = "0".repeat(64);
        check(&request, "offline bundle SHA-256 mismatch");
        request.reviewed_bundles[0].sha256 = digest;
        let original_tree = request.reviewed_bundles[0].tree.clone();
        request.reviewed_bundles[0].tree = "0".repeat(40);
        check(&request, "offline bundle commit or tree mismatch");
        request.reviewed_bundles[0].tree = original_tree;
        let mut changed = original.clone();
        changed.push(0);
        fs::write(&path, changed).unwrap();
        check(&request, "offline bundle SHA-256 mismatch");
        fs::write(&path, &original).unwrap();
        check(&request, "entrypoint not successfully analyzed");
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn offline_bundle_requires_exact_path_scoped_source_approval() {
        let approval = ReviewedSourceApproval {
            repository: "https://github.com/example/project.git".into(),
            commit: "1".repeat(40),
            license_reviewed: true,
            entrypoint: Some("index.js".into()),
        };
        let bundle = ReviewedSourceBundle {
            repository: approval.repository.clone(),
            commit: approval.commit.clone(),
            tree: "2".repeat(40),
            entrypoint: "index.js".into(),
            sha256: "3".repeat(64),
            path: std::env::temp_dir().join("reviewed.bundle"),
        };
        let approvals = [approval.clone()];
        assert!(validate_reviewed_bundles(std::slice::from_ref(&bundle), &approvals).is_ok());
        assert!(validate_reviewed_bundles(std::slice::from_ref(&bundle), &[]).is_err());
        assert!(validate_reviewed_bundles(&[bundle.clone(), bundle.clone()], &approvals).is_err());
        let mut wrong = bundle.clone();
        wrong.entrypoint = "other.js".into();
        assert!(validate_reviewed_bundles(&[wrong], &approvals).is_err());
        let mut wrong = bundle.clone();
        wrong.commit = "4".repeat(40);
        assert!(validate_reviewed_bundles(&[wrong], &approvals).is_err());
        let mut wrong = bundle.clone();
        wrong.sha256 = "invalid".into();
        assert!(validate_reviewed_bundles(&[wrong], &approvals).is_err());
        let mut wrong = bundle.clone();
        wrong.path = PathBuf::from("relative.bundle");
        assert!(validate_reviewed_bundles(&[wrong], &approvals).is_err());
        let mut wide = approval;
        wide.entrypoint = None;
        assert!(validate_reviewed_bundles(&[bundle], &[wide]).is_err());
    }
}

#[cfg(test)]
mod route_budget_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn slow_registry_leaves_time_for_the_next_route_and_retains_result() {
        let _slot = composer_integration::PublicMetadataBudget::start(Duration::from_secs(2));
        let (value, expired) = registry_route_budget(true, || {
            let allocated = composer_integration::PublicMetadataBudget::remaining().unwrap();
            assert!(allocated <= Duration::from_secs(1));
            std::thread::sleep(allocated + Duration::from_millis(10));
            "retained candidate"
        });
        assert_eq!(value, "retained candidate");
        assert!(expired);
        assert!(!composer_integration::PublicMetadataBudget::exhausted());
    }

    #[test]
    fn construction_does_not_install_advisory_subdeadline() {
        let (value, expired) = registry_route_budget(false, || {
            assert!(composer_integration::PublicMetadataBudget::remaining().is_none());
            42
        });
        assert_eq!(value, 42);
        assert!(!expired);
    }

    #[test]
    fn report_does_not_claim_complete_search_after_partial_route_or_error() {
        assert!(advisory_report_partial(
            &[json!({"search_incomplete": true})],
            false
        ));
        assert!(advisory_report_partial(
            &[json!({"search_failures": 1})],
            false
        ));
        assert!(advisory_report_partial(
            &[json!({"metadata_budget_exhausted": true})],
            false
        ));
        assert!(advisory_report_partial(
            &[json!({"query_inference_failed": true})],
            false
        ));
        assert!(advisory_report_partial(&[], true));
        assert!(!advisory_report_partial(
            &[json!({"search_failures": 0, "search_incomplete": false})],
            false
        ));
    }
}
