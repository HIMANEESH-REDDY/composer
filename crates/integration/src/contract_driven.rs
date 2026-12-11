//! Discover, rank, and test reviewed APIs without a capability alias catalog.
//! Source inventory is an explicit trust boundary, not a capability router.
//! Live registry discovery never grants execution permission.
use crate::{
    ExternalDiscoveryOptions, ExternalDiscoveryResult, UpstreamRecoveryCandidate,
    UpstreamRecoveryOptions, UpstreamRecoveryResult, VerifiedRustError, discover_external_rust,
    recover_upstream_crate,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedApiInventory {
    pub schema_version: u32,
    pub approved_sources: Vec<UpstreamRecoveryCandidate>,
    pub archive_sha256: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub git_tree_pins: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct ContractDrivenOptions {
    pub query: String,
    pub inventory: PathBuf,
    pub target: PathBuf,
    pub output: PathBuf,
    pub target_alias: String,
    pub target_signature: Option<String>,
    pub contract_test: PathBuf,
    pub registry_cache: PathBuf,
    pub excluded_owners: Vec<String>,
    pub api_kind: String,
    pub disable_default_features: bool,
    pub license_reviewed: bool,
    pub strict_closure: bool,
    pub compiler_pool: bool,
    pub semantic_model: Option<PathBuf>,
    pub semantic_reranker: Option<PathBuf>,
    pub semantic_source_context: bool,
    pub semantic_compiler_filter: bool,
    pub target_member: Option<String>,
    pub strict_git_cache: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct ContractDrivenResult {
    pub discovery: ExternalDiscoveryResult,
    pub reviewed_candidates: Vec<UpstreamRecoveryCandidate>,
    pub unreviewed_discovery_count: usize,
    pub cached_reviewed_candidates: Vec<UpstreamRecoveryCandidate>,
    pub integration: Option<UpstreamRecoveryResult>,
    pub completed: bool,
    pub semantic_ranking: Vec<crate::semantic_retrieval::SemanticRank>,
    pub compiler_admission: Vec<CompilerAdmission>,
    pub limitation: String,
}

#[derive(Debug, Serialize)]
pub struct CompilerAdmission {
    pub package: String,
    pub symbol: String,
    pub admitted: bool,
    pub elapsed_seconds: f64,
}

fn compiler_rejection(message: &str) -> bool {
    message.contains("isolated Cargo resolution/build/tests exited with exited 101")
        && message
            .lines()
            .any(|line| line.trim_start().starts_with("error[E"))
}

fn identity(c: &UpstreamRecoveryCandidate) -> (&str, &str, &str, &str) {
    (
        &c.package,
        &c.version_requirement,
        &c.public_symbol,
        &c.upstream_repository,
    )
}
fn package_identity(c: &UpstreamRecoveryCandidate) -> (&str, &str, &str) {
    (&c.package, &c.version_requirement, &c.upstream_repository)
}
fn validate_inventory(inventory: &ReviewedApiInventory) -> Result<(), VerifiedRustError> {
    if inventory.schema_version != 2 || !(1..=32).contains(&inventory.approved_sources.len()) {
        return Err(VerifiedRustError::Unsafe(
            "inventory requires schema 2 and 1-32 reviewed APIs with exact archive pins".into(),
        ));
    }
    if inventory.archive_sha256.len() > crate::registry_provenance::MAX_CLOSURE_PACKAGES
        || inventory
            .archive_sha256
            .values()
            .any(|d| !crate::registry_provenance::valid_digest(d))
    {
        return Err(VerifiedRustError::Unsafe(
            "invalid reviewed archive pins".into(),
        ));
    }
    if inventory.git_tree_pins.len() > 16
        || inventory.git_tree_pins.iter().any(|(source, tree)| {
            source.len() > 512
                || tree.len() != 40
                || !tree
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    {
        return Err(VerifiedRustError::Unsafe("invalid strict Git pins".into()));
    }
    let mut seen = BTreeSet::new();
    for c in &inventory.approved_sources {
        if c.package.is_empty()
            || c.package.len() > 64
            || !c.package.as_bytes()[0].is_ascii_lowercase()
            || !c
                .package
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            || semver::Version::parse(&c.version_requirement)
                .ok()
                .is_none_or(|v| v.to_string() != c.version_requirement || !v.pre.is_empty())
            || c.public_symbol.len() > 320
            || c.public_symbol.split("::").count() > 4
            || !c.public_symbol.split("::").all(|s| {
                !s.is_empty()
                    && s != "_"
                    && s.as_bytes()[0].is_ascii_alphabetic()
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
            || c.upstream_commit.len() != 40
            || !c.upstream_commit.bytes().all(|b| b.is_ascii_hexdigit())
            || composer_repository::GitHubRepository::parse(&c.upstream_repository)
                .ok()
                .is_none_or(|repo| repo.clone_url.trim_end_matches(".git") != c.upstream_repository)
            || !inventory
                .archive_sha256
                .contains_key(&format!("{}@{}", c.package, c.version_requirement))
            || !seen.insert(identity(c))
        {
            return Err(VerifiedRustError::Unsafe(
                "inventory contains invalid, duplicate or non-exact reviewed API".into(),
            ));
        }
    }
    Ok(())
}
fn rank_reviewed(
    discovered: &[UpstreamRecoveryCandidate],
    inventory: &[UpstreamRecoveryCandidate],
    excluded: &[String],
) -> Vec<UpstreamRecoveryCandidate> {
    let allowed = |c: &&UpstreamRecoveryCandidate| {
        composer_repository::GitHubRepository::parse(&c.upstream_repository)
            .ok()
            .is_some_and(|repo| {
                !excluded
                    .iter()
                    .any(|owner| owner.eq_ignore_ascii_case(&repo.owner))
            })
    };
    let mut result = Vec::new();
    // Exact identity matches first, in live discovery order. Never substitute
    // discovery HEAD for the independently reviewed release commit.
    for d in discovered {
        if let Some(c) = inventory
            .iter()
            .filter(allowed)
            .find(|c| identity(c) == identity(d))
        {
            result.push(c.clone());
        }
    }
    // A discovered, reviewed package may expose other reviewed APIs.
    // Their behavior must be checked against the same immutable target tests.
    // No candidate from a package absent from discovery is eligible.
    for d in discovered {
        let mut alternatives = inventory
            .iter()
            .filter(allowed)
            .filter(|c| package_identity(c) == package_identity(d))
            .filter(|c| !result.iter().any(|r| identity(r) == identity(c)))
            .cloned()
            .collect::<Vec<_>>();
        alternatives.sort_by(|a, b| a.public_symbol.cmp(&b.public_symbol));
        result.extend(alternatives);
    }
    let mut seen = BTreeSet::new();
    result.retain(|c| {
        seen.insert((
            c.package.clone(),
            c.version_requirement.clone(),
            c.public_symbol.clone(),
            c.upstream_repository.clone(),
        ))
    });
    result.truncate(5);
    result
}

fn expand_reviewed_candidates(
    query: &str,
    kind: &str,
    registry: &Path,
    live: &[UpstreamRecoveryCandidate],
    inventory: &[UpstreamRecoveryCandidate],
    excluded: &[String],
) -> (
    Vec<UpstreamRecoveryCandidate>,
    Vec<UpstreamRecoveryCandidate>,
) {
    use crate::external_discovery::{cached_reviewed_api, query_api_score};
    let mut ranked = rank_reviewed(live, inventory, excluded);
    let mut supplement = inventory
        .iter()
        .filter(|c| {
            !ranked.iter().any(|r| identity(r) == identity(c))
                && query_api_score(query, &c.public_symbol).is_some()
                && composer_repository::GitHubRepository::parse(&c.upstream_repository)
                    .ok()
                    .is_some_and(|repo| {
                        !excluded.iter().any(|o| o.eq_ignore_ascii_case(&repo.owner))
                    })
        })
        .cloned()
        .collect::<Vec<_>>();
    supplement.sort_by_key(|c| {
        let (overlap, extra) = query_api_score(query, &c.public_symbol).unwrap_or_default();
        (
            std::cmp::Reverse(overlap),
            extra,
            c.package.clone(),
            c.public_symbol.clone(),
        )
    });
    // Fixed bound on extra metadata requests; do not scan arbitrary cached code.
    let supplemental = supplement
        .into_iter()
        .take(8)
        .filter(|c| cached_reviewed_api(registry, c, kind))
        .collect::<Vec<_>>();
    ranked.extend(supplemental.iter().cloned());
    // Stable sort: favor query overlap, keep existing live ordering on ties.
    ranked.sort_by_key(|c| {
        let (overlap, extra) = query_api_score(query, &c.public_symbol).unwrap_or((0, usize::MAX));
        (std::cmp::Reverse(overlap), extra)
    });
    // Reserve the initial attempt for the best ranked candidate, then give
    // independent repositories a chance before retrying sibling APIs.
    let mut seen = BTreeSet::new();
    let (mut independent, siblings): (Vec<_>, Vec<_>) = ranked
        .into_iter()
        .partition(|c| seen.insert(c.upstream_repository.clone()));
    independent.extend(siblings);
    independent.truncate(5);
    (independent, supplemental)
}

fn load_inventory(path: &Path) -> Result<ReviewedApiInventory, VerifiedRustError> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 512 * 1024 {
        return Err(VerifiedRustError::Unsafe(
            "reviewed inventory must be a regular JSON file under 512 KiB".into(),
        ));
    }
    let data = serde_json::from_slice(&fs::read(path)?)?;
    validate_inventory(&data)?;
    Ok(data)
}

/// Metadata-only recovery hints from an explicitly reviewed inventory.
/// A hint is not a discovery result or permission to execute a candidate.
/// Require the exact concrete signature and a subsequent fresh registry search.
pub fn reviewed_scalar_discovery_hints(
    inventory_path: &Path,
    registry: &Path,
    target_signature: &str,
    excluded: &[String],
) -> Result<Vec<(String, String)>, VerifiedRustError> {
    let signature = crate::api_signature::parse_rule(&format!("candidate={target_signature}"))?;
    let inventory = load_inventory(inventory_path)?;
    let mut hints = Vec::new();
    for c in &inventory.approved_sources {
        let Ok(repo) = composer_repository::GitHubRepository::parse(&c.upstream_repository) else {
            continue;
        };
        if excluded.iter().any(|o| o.eq_ignore_ascii_case(&repo.owner)) {
            continue;
        }
        let Some(roots) = crate::external_discovery::registry_source_roots(
            registry,
            &c.package,
            &c.version_requirement,
        ) else {
            continue;
        };
        if roots.len() != 1 {
            continue;
        }
        let compatible =
            crate::api_discovery::semantic_public_api(&roots[0], "scalar", &c.public_symbol)
                .and_then(|a| a.concrete_signature)
                .is_some_and(|(p, r)| p == signature.parameters && r == signature.result);
        if !compatible {
            continue;
        }
        let name = c.public_symbol.rsplit("::").next().unwrap_or_default();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        let hint = (c.package.clone(), name.to_owned());
        if !hints.contains(&hint) {
            hints.push(hint);
        }
        if hints.len() >= 3 {
            break;
        }
    }
    Ok(hints)
}

pub fn compose_contract_driven(
    options: &ContractDrivenOptions,
) -> Result<ContractDrivenResult, VerifiedRustError> {
    compose_contract_driven_inner(options, None, None)
}

/// Select an API using an immutable caller-authored contract, not model
/// similarity or registry search. All type-compatible reviewed candidates
/// must fit the existing verifier budget; never silently truncate this pool.
pub fn compose_contract_behavioral(
    options: &ContractDrivenOptions,
) -> Result<ContractDrivenResult, VerifiedRustError> {
    if !options.license_reviewed {
        return Err(VerifiedRustError::ReviewRequired);
    }
    if options.api_kind != "scalar"
        || !options.strict_closure
        || options.semantic_model.is_some()
        || options.semantic_reranker.is_some()
        || options.semantic_source_context
        || options.semantic_compiler_filter
    {
        return Err(VerifiedRustError::Unsafe(
            "behavioral selection requires scalar APIs, strict closure and no semantic model"
                .into(),
        ));
    }
    let signature = options.target_signature.as_deref().ok_or_else(|| {
        VerifiedRustError::Unsafe(
            "behavioral selection requires an explicit target signature".into(),
        )
    })?;
    let signature = crate::api_signature::parse_rule(&format!("candidate={signature}"))?;
    let inventory = load_inventory(&options.inventory)?;
    let mut pool = Vec::new();
    let mut verified = BTreeSet::new();
    for candidate in &inventory.approved_sources {
        let Ok(repo) = composer_repository::GitHubRepository::parse(&candidate.upstream_repository)
        else {
            continue;
        };
        if options
            .excluded_owners
            .iter()
            .any(|owner| owner.eq_ignore_ascii_case(&repo.owner))
        {
            continue;
        }
        let key = format!("{}@{}", candidate.package, candidate.version_requirement);
        if verified.insert(key.clone()) {
            crate::registry_provenance::verify_archive(
                &options.registry_cache,
                &candidate.package,
                &candidate.version_requirement,
                &inventory.archive_sha256[&key],
            )?;
        }
        let roots = crate::external_discovery::registry_source_roots(
            &options.registry_cache,
            &candidate.package,
            &candidate.version_requirement,
        )
        .ok_or_else(|| VerifiedRustError::Unsafe("reviewed source is not cached".into()))?;
        if roots.len() != 1 {
            return Err(VerifiedRustError::Unsafe(
                "ambiguous cached reviewed source".into(),
            ));
        }
        if crate::api_discovery::semantic_public_api(&roots[0], "scalar", &candidate.public_symbol)
            .and_then(|api| api.concrete_signature)
            .is_some_and(|(params, result)| {
                params == signature.parameters && result == signature.result
            })
        {
            pool.push(candidate.clone());
        }
    }
    if !(1..=5).contains(&pool.len()) {
        return Err(VerifiedRustError::Unsafe(format!(
            "behavioral selection requires 1-5 exact type-compatible reviewed APIs; found {}",
            pool.len()
        )));
    }
    // The original reviewed order is not a semantic ranking. The existing
    // compiler and isolated behavioral verifier must accept the candidate.
    let mut report = compose_contract_from_reviewed_pool(options, &pool)?;
    report.discovery.selection_mode = "offline_typed_behavioral_pool".into();
    report.limitation = "Exact-signature reviewed offline pool; first independently contract-verified implementation wins. Passing finite tests does not prove uniqueness or universal equivalence.".into();
    Ok(report)
}

/// Consume a prior discovery result instead of searching again. Discovery remains
/// advisory: only independently reviewed pinned inventory entries can execute.
pub fn compose_contract_from_discovery(
    options: &ContractDrivenOptions,
    discovery: &ExternalDiscoveryResult,
) -> Result<ContractDrivenResult, VerifiedRustError> {
    validate_linked_discovery(options, discovery)?;
    compose_contract_driven_inner(options, Some(discovery), None)
}

/// Explicit reviewed pool for transactional stage replay. No candidate can
/// enter the pool unless its full identity occurs in the validated inventory.
pub(crate) fn compose_contract_from_reviewed_pool(
    options: &ContractDrivenOptions,
    pool: &[UpstreamRecoveryCandidate],
) -> Result<ContractDrivenResult, VerifiedRustError> {
    compose_contract_driven_inner(options, None, Some(pool))
}

fn validate_linked_discovery(
    options: &ContractDrivenOptions,
    discovery: &ExternalDiscoveryResult,
) -> Result<(), VerifiedRustError> {
    if discovery.query != options.query
        || discovery.api_kind != options.api_kind
        || discovery.candidates.is_empty()
        || discovery.candidates.len() > 5
        || options.semantic_model.is_some()
        || options.semantic_reranker.is_some()
        || options.semantic_source_context
        || options.semantic_compiler_filter
        || !options.strict_closure
    {
        return Err(VerifiedRustError::Unsafe("linked discovery requires matching nonempty bounded results, strict closure and no independent semantic search".into()));
    }
    Ok(())
}

fn compose_contract_driven_inner(
    options: &ContractDrivenOptions,
    prior_discovery: Option<&ExternalDiscoveryResult>,
    reviewed_pool: Option<&[UpstreamRecoveryCandidate]>,
) -> Result<ContractDrivenResult, VerifiedRustError> {
    if !options.license_reviewed {
        return Err(VerifiedRustError::ReviewRequired);
    }
    let inventory = load_inventory(&options.inventory)?;
    if options.output.exists() {
        return Err(VerifiedRustError::OutputExists(options.output.clone()));
    }
    if options.api_kind == "macro" && options.target_signature.is_some() {
        return Err(VerifiedRustError::Unsafe(
            "macro cannot use a function adapter".into(),
        ));
    }
    let layout = crate::strict_workspace::StrictWorkspace::load(
        &options.target,
        options.target_member.as_deref(),
    )?;
    crate::strict_workspace::verify_reviewed_git_patches(
        &options.target,
        &options.target.join("Cargo.lock"),
        (options.strict_closure && options.strict_git_cache.is_some())
            .then_some(&inventory.git_tree_pins),
    )?;
    crate::reviewed::validate_contract_test_kind(
        &layout.target_dir,
        &options.contract_test,
        &options.target_alias,
        options.api_kind == "macro",
    )?;
    if (options.semantic_reranker.is_some() || options.semantic_source_context)
        && options.semantic_model.is_none()
    {
        return Err(VerifiedRustError::Unsafe(
            "reranking requires a semantic encoder".into(),
        ));
    }
    if options.api_kind == "trait" && options.semantic_model.is_none() && reviewed_pool.is_none() {
        return Err(VerifiedRustError::Unsafe(
            "trait selection requires semantic mode and explicit reviewed method paths".into(),
        ));
    }
    if options.semantic_compiler_filter
        && (options.semantic_model.is_none()
            || !options.strict_closure
            || reviewed_pool.is_some()
            || prior_discovery.is_some())
    {
        return Err(VerifiedRustError::Unsafe(
            "compiler admission requires semantic mode and strict reviewed closure".into(),
        ));
    }
    let mut compiler_admission = Vec::new();
    let admission_start = std::time::Instant::now();
    let mut semantic_ranking = Vec::new();
    let semantic_candidates = if let Some(pool) = reviewed_pool {
        if !options.strict_closure || !(1..=5).contains(&pool.len()) {
            return Err(VerifiedRustError::Unsafe(
                "explicit pool requires strict closure and 1-5 candidates".into(),
            ));
        }
        let mut seen = BTreeSet::new();
        for candidate in pool {
            let version = semver::Version::parse(&candidate.version_requirement).ok();
            if version
                .as_ref()
                .is_none_or(|v| !v.pre.is_empty() || v.to_string() != candidate.version_requirement)
                || !inventory.archive_sha256.contains_key(&format!(
                    "{}@{}",
                    candidate.package, candidate.version_requirement
                ))
                || !inventory.approved_sources.iter().any(|c| {
                    identity(c) == identity(candidate)
                        && c.upstream_commit == candidate.upstream_commit
                })
                || !seen.insert(identity(candidate))
                || composer_repository::GitHubRepository::parse(&candidate.upstream_repository)
                    .ok()
                    .is_none_or(|repo| {
                        options
                            .excluded_owners
                            .iter()
                            .any(|o| o.eq_ignore_ascii_case(&repo.owner))
                    })
                || !crate::external_discovery::cached_reviewed_api(
                    &options.registry_cache,
                    candidate,
                    &options.api_kind,
                )
            {
                return Err(VerifiedRustError::Unsafe(
                    "explicit pool candidate is not exact, reviewed, cached and eligible".into(),
                ));
            }
        }
        Some(pool.to_vec())
    } else if let Some(model) = &options.semantic_model {
        if !matches!(
            options.api_kind.as_str(),
            "scalar" | "generic" | "trait" | "macro"
        ) {
            return Err(VerifiedRustError::Unsafe(
                "semantic retrieval supports scalar, generic, reviewed trait-method and exported declarative macro APIs".into(),
            ));
        }
        let signature = options.target_signature.as_deref();
        if signature.is_none() && matches!(options.api_kind.as_str(), "scalar" | "trait") {
            return Err(VerifiedRustError::Unsafe(
                "scalar and trait semantic retrieval require an explicit target signature".into(),
            ));
        }
        let (pool, ranking) = crate::semantic_retrieval::rank_filtered(
            (&options.query, signature),
            &options.api_kind,
            crate::semantic_retrieval::RankingModel {
                model,
                reranker: options.semantic_reranker.as_deref(),
                source_context: options.semantic_source_context,
            },
            &options.registry_cache,
            &inventory,
            &options.excluded_owners,
            |c| {
                if !options.semantic_compiler_filter {
                    return Ok(true);
                }
                if compiler_admission.len() >= 32
                    || admission_start.elapsed() >= std::time::Duration::from_secs(600)
                {
                    return Err(VerifiedRustError::Unsafe(
                        "compiler admission budget exhausted; no partial ranking".into(),
                    ));
                }
                let keys = crate::upstream_recovery::existing_dependency_keys(&layout.target_dir)?;
                let manifest: toml::Value =
                    toml::from_str(&fs::read_to_string(layout.target_dir.join("Cargo.toml"))?)
                        .map_err(|e| VerifiedRustError::Toml(e.to_string()))?;
                let reusable = manifest
                    .get("dependencies")
                    .and_then(toml::Value::as_table)
                    .and_then(|deps| {
                        deps.iter()
                            .find(|(key, value)| {
                                (*key == &c.package || key.starts_with("composer_"))
                                    && crate::upstream_crate::exact_dependency_matches(
                                        value,
                                        key,
                                        &c.package,
                                        &c.version_requirement,
                                        options.disable_default_features,
                                    )
                            })
                            .map(|(key, _)| key.clone())
                    });
                let alias = match reusable {
                    Some(key) if key == c.package => None,
                    Some(key) => Some(key),
                    None => crate::upstream_recovery::isolation_alias(&c.package, &keys)?,
                };
                let start = std::time::Instant::now();
                let pin = inventory
                    .archive_sha256
                    .get(&format!("{}@{}", c.package, c.version_requirement))
                    .ok_or_else(|| {
                        VerifiedRustError::Unsafe("missing admission archive pin".into())
                    })?
                    .clone();
                let result =
                    crate::upstream_crate::check_upstream_crate(&crate::UpstreamCrateOptions {
                        target_root: options.target.clone(),
                        output_root: options.output.clone(),
                        package: c.package.clone(),
                        version: c.version_requirement.clone(),
                        public_symbol: c.public_symbol.clone(),
                        target_alias: options.target_alias.clone(),
                        dependency_alias: alias,
                        expected_archive_sha256: Some(pin),
                        strict_closure_pins: Some(inventory.archive_sha256.clone()),
                        target_member: options.target_member.clone(),
                        strict_git_cache: options.strict_git_cache.clone(),
                        strict_git_pins: inventory.git_tree_pins.clone(),
                        disable_default_features: options.disable_default_features,
                        macro_contract: options.api_kind == "macro",
                        target_signature: options.target_signature.clone(),
                        contract_test: options.contract_test.clone(),
                        registry_cache: options.registry_cache.clone(),
                        upstream_repository: c.upstream_repository.clone(),
                        upstream_commit: c.upstream_commit.clone(),
                        license_reviewed: true,
                    });
                let admitted = match result {
                    Ok(()) => true,
                    Err(VerifiedRustError::Docker(ref msg)) if compiler_rejection(msg) => false,
                    Err(e) => return Err(e),
                };
                compiler_admission.push(CompilerAdmission {
                    package: c.package.clone(),
                    symbol: c.public_symbol.clone(),
                    admitted,
                    elapsed_seconds: start.elapsed().as_secs_f64(),
                });
                Ok(admitted)
            },
        )?;
        semantic_ranking = ranking;
        Some(pool)
    } else {
        None
    };
    let discovery = if let Some(previous) = prior_discovery {
        previous.clone()
    } else if semantic_candidates.is_some() {
        ExternalDiscoveryResult {
            query: options.query.clone(),
            function_name: None,
            api_kind: options.api_kind.clone(),
            selection_mode: if reviewed_pool.is_some() {
                "explicit_reviewed_stage_pool"
            } else if options.semantic_reranker.is_some() {
                "offline_cross_encoder_reviewed_pool"
            } else {
                "offline_embedding_reviewed_pool"
            }
            .into(),
            candidates: Vec::new(),
            inspected_packages: 0,
            rejected_packages: 0,
            provenance_limit: "Offline reviewed archive search; no live registry search".into(),
        }
    } else {
        discover_external_rust(&ExternalDiscoveryOptions {
            query: options.query.clone(),
            function_name: None,
            api_kind: options.api_kind.clone(),
            exclude_owners: options.excluded_owners.clone(),
            registry_cache: options.registry_cache.clone(),
            max_candidates: 5,
        })?
    };
    let (mut candidates, cached_reviewed_candidates) = if let Some(pool) = semantic_candidates {
        (pool, Vec::new())
    } else if prior_discovery.is_some() {
        (
            rank_reviewed(
                &discovery.candidates,
                &inventory.approved_sources,
                &options.excluded_owners,
            ),
            Vec::new(),
        )
    } else {
        expand_reviewed_candidates(
            &options.query,
            &options.api_kind,
            &options.registry_cache,
            &discovery.candidates,
            &inventory.approved_sources,
            &options.excluded_owners,
        )
    };
    // Typed contracts may consider reviewed public functions even when their
    // names share no query words. Actual Rust compilation and independent
    // tests, not a name match, decide acceptance. Bound this pool to five.
    if reviewed_pool.is_none()
        && prior_discovery.is_none()
        && options.semantic_model.is_none()
        && options.compiler_pool
        && options.target_signature.is_some()
        && options.api_kind != "macro"
    {
        let mut typed = Vec::new();
        for candidate in &inventory.approved_sources {
            if typed.len() >= 2 {
                break;
            }
            if candidates
                .iter()
                .any(|c| identity(c) == identity(candidate))
            {
                continue;
            }
            if composer_repository::GitHubRepository::parse(&candidate.upstream_repository)
                .ok()
                .is_some_and(|repo| {
                    options
                        .excluded_owners
                        .iter()
                        .any(|o| o.eq_ignore_ascii_case(&repo.owner))
                })
            {
                continue;
            }
            if crate::external_discovery::cached_reviewed_api(
                &options.registry_cache,
                candidate,
                &options.api_kind,
            ) {
                typed.push(candidate.clone());
            }
        }
        candidates.truncate(5 - typed.len());
        candidates.extend(typed);
    }
    let unreviewed_discovery_count = discovery
        .candidates
        .iter()
        .filter(|d| {
            !inventory
                .approved_sources
                .iter()
                .any(|c| identity(c) == identity(d))
        })
        .count();
    let integration = if candidates.is_empty() {
        None
    } else {
        Some(recover_upstream_crate(&UpstreamRecoveryOptions {
            target_root: options.target.clone(),
            output_root: options.output.clone(),
            target_alias: options.target_alias.clone(),
            target_signature: options.target_signature.clone(),
            contract_test: options.contract_test.clone(),
            registry_cache: options.registry_cache.clone(),
            candidates: candidates.clone(),
            reviewed_archive_pins: Some(inventory.archive_sha256.clone()),
            strict_closure: options.strict_closure,
            target_member: options.target_member.clone(),
            strict_git_cache: options.strict_git_cache.clone(),
            strict_git_pins: inventory.git_tree_pins.clone(),
            license_reviewed: true,
            disable_default_features: options.disable_default_features,
            macro_contract: options.api_kind == "macro",
        })?)
    };
    let completed = integration.as_ref().is_some_and(|r| r.completed);
    Ok(ContractDrivenResult {
        discovery, reviewed_candidates: candidates, unreviewed_discovery_count, cached_reviewed_candidates, integration, completed, semantic_ranking, compiler_admission,
        limitation: "Bounded live registry discovery plus exact reviewed cached API search; compiler and target tests select compatible APIs. Registry-to-Git provenance is not authenticated, and tests do not establish universal semantic equivalence.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn candidate(pkg: &str, sym: &str, sha: char) -> UpstreamRecoveryCandidate {
        UpstreamRecoveryCandidate {
            package: pkg.into(),
            version_requirement: "1.2.3".into(),
            public_symbol: sym.into(),
            upstream_repository: format!("https://github.com/example/{pkg}"),
            upstream_commit: sha.to_string().repeat(40),
        }
    }
    #[test]
    fn linked_discovery_fails_closed_without_matching_reviewed_inventory() {
        let root =
            std::env::temp_dir().join(format!("composer-linked-discovery-{}", std::process::id()));
        let target = root.join("target");
        fs::create_dir_all(target.join("src")).unwrap();
        fs::create_dir_all(target.join("tests")).unwrap();
        fs::write(
            target.join("Cargo.toml"),
            "[package]\nname = \"linked_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(target.join("src/lib.rs"), "").unwrap();
        fs::write(target.join("tests/contract.rs"), "use linked_fixture::ported_jaro;\n#[test] fn behavior() { assert_eq!(ported_jaro(\"a\", \"a\"), 1.0); }").unwrap();
        let inventory = ReviewedApiInventory {
            schema_version: 2,
            approved_sources: vec![candidate("unrelated", "jaro", 'b')],
            archive_sha256: [("unrelated@1.2.3".into(), "b".repeat(64))].into(),
            git_tree_pins: Default::default(),
        };
        let inventory_path = root.join("inventory.json");
        fs::write(&inventory_path, serde_json::to_vec(&inventory).unwrap()).unwrap();
        let mut options = ContractDrivenOptions {
            query: "jaro".into(),
            inventory: inventory_path,
            target: target.clone(),
            output: root.join("verified"),
            target_alias: "ported_jaro".into(),
            target_signature: None,
            contract_test: "tests/contract.rs".into(),
            registry_cache: root.clone(),
            excluded_owners: vec![],
            api_kind: "scalar".into(),
            disable_default_features: false,
            license_reviewed: true,
            strict_closure: true,
            compiler_pool: true,
            semantic_model: None,
            semantic_reranker: None,
            semantic_source_context: false,
            semantic_compiler_filter: false,
            target_member: None,
            strict_git_cache: None,
        };
        let discovery = ExternalDiscoveryResult {
            query: "jaro".into(),
            function_name: Some("jaro".into()),
            api_kind: "scalar".into(),
            selection_mode: "test-fixture".into(),
            candidates: vec![candidate("discovered", "jaro", 'a')],
            inspected_packages: 1,
            rejected_packages: 0,
            provenance_limit: "test fixture".into(),
        };
        let result = compose_contract_from_discovery(&options, &discovery).unwrap();
        assert!(!result.completed);
        assert_eq!(result.unreviewed_discovery_count, 1);
        assert!(result.reviewed_candidates.is_empty());
        assert!(result.integration.is_none());
        assert!(!options.output.exists());
        options.strict_closure = false;
        assert!(compose_contract_from_discovery(&options, &discovery).is_err());
        options.strict_closure = true;
        options.query = "different".into();
        assert!(compose_contract_from_discovery(&options, &discovery).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn discovery_prioritizes_exact_matches_without_authorizing_unknown_apis() {
        let discovered = [
            candidate("first", "foo", 'a'),
            candidate("unknown", "foo", 'a'),
            candidate("second", "foo", 'a'),
        ];
        let inventory = [
            candidate("first", "bar", 'b'),
            candidate("second", "foo", 'b'),
            candidate("first", "foo", 'b'),
            candidate("absent", "foo", 'b'),
        ];
        let ranked = rank_reviewed(&discovered, &inventory, &[]);
        assert_eq!(
            ranked
                .iter()
                .map(|c| (c.package.as_str(), c.public_symbol.as_str()))
                .collect::<Vec<_>>(),
            [("first", "foo"), ("second", "foo"), ("first", "bar")]
        );
        assert!(ranked.iter().all(|c| c.upstream_commit == "b".repeat(40)));
        assert!(rank_reviewed(&discovered, &inventory, &["EXAMPLE".into()]).is_empty());
        let mut wrong = inventory[0].clone();
        wrong.version_requirement = "1.2.4".into();
        assert!(rank_reviewed(&discovered, &[wrong], &[]).is_empty());
    }
    #[test]
    fn independent_repositories_get_a_chance_before_sibling_apis() {
        let inventory = [
            candidate("first", "jaro_winkler", 'b'),
            candidate("first", "jaro", 'b'),
            candidate("second", "jaro", 'b'),
        ];
        let live = [
            candidate("first", "jaro_winkler", 'a'),
            candidate("second", "jaro", 'a'),
        ];
        let (ranked, extra) = expand_reviewed_candidates(
            "jaro winkler",
            "scalar",
            Path::new("unused-cache"),
            &live,
            &inventory,
            &[],
        );
        assert!(extra.is_empty());
        assert_eq!(
            ranked
                .iter()
                .map(|c| (c.package.as_str(), c.public_symbol.as_str()))
                .collect::<Vec<_>>(),
            [
                ("first", "jaro_winkler"),
                ("second", "jaro"),
                ("first", "jaro")
            ]
        );
    }
    #[test]
    fn inventory_rejects_semver_ranges_and_duplicate_identities() {
        let mut inv = ReviewedApiInventory {
            schema_version: 2,
            approved_sources: vec![candidate("first", "foo", 'a')],
            archive_sha256: [("first@1.2.3".into(), "a".repeat(64))].into(),
            git_tree_pins: Default::default(),
        };
        assert!(validate_inventory(&inv).is_ok());
        inv.approved_sources.push(candidate("first", "foo", 'b'));
        assert!(validate_inventory(&inv).is_err());
        inv.approved_sources.pop();
        inv.approved_sources[0].version_requirement = "^1.2".into();
        assert!(validate_inventory(&inv).is_err());
    }
}
