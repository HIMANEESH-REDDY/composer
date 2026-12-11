//! Public metadata references precede expensive pinned-source inspection.
use super::*;
use crate::external_discovery::PublicMetadataBudget as Budget;
use std::collections::BTreeMap;

#[derive(Debug, Default, Serialize)]
pub struct StagedAcquisitionReport {
    pub references: usize,
    pub distinct_repositories: usize,
    pub registry_references: usize,
    pub source_references: usize,
    pub source_queries: usize,
    pub registry_queries: usize,
    pub repository_queries: usize,
    pub inspected_repositories: usize,
    pub inspection_failures: usize,
    pub inspection_waves: usize,
    pub peak_workers: usize,
    pub exact_callable_candidates: usize,
    pub release_pinned_candidates: usize,
    pub uninspected_repositories: usize,
    pub closure_observations: Vec<serde_json::Value>,
    pub collection_failures: usize,
    pub collection_routes: Vec<serde_json::Value>,
    pub collection_peak_workers: usize,
    pub collection_elapsed_ms: u64,
    pub incomplete: bool,
    pub candidates: Vec<ProcessGitCandidate>,
}
struct Reference {
    repo: GitHubRepository,
    origins: BTreeSet<&'static str>,
    indexed: Vec<(String, String)>,
    hint: String,
    hit: Option<ProcessHit>,
    release: Option<RegistryRelease>,
}
fn offer(
    pool: &mut BTreeMap<String, Reference>,
    url: &str,
    origin: &'static str,
    hint: &str,
    indexed: Option<(&str, &str)>,
    hit: Option<ProcessHit>,
    excluded: &[String],
) -> bool {
    let Some(repo) = registry_repo(url) else {
        return false;
    };
    if excluded.iter().any(|o| o.eq_ignore_ascii_case(&repo.owner)) {
        return false;
    }
    let key = repo.clone_url.to_ascii_lowercase();
    if pool.len() >= 32 && !pool.contains_key(&key) {
        return false;
    }
    let row = pool.entry(key).or_insert_with(|| Reference {
        repo,
        origins: BTreeSet::new(),
        indexed: vec![],
        hint: String::new(),
        hit: None,
        release: None,
    });
    row.origins.insert(origin);
    if row.hint.is_empty() {
        row.hint = hint.chars().filter(|c| !c.is_control()).take(240).collect();
    }
    if let Some((path, blob)) = indexed {
        if row.indexed.len() < 3 && !row.indexed.iter().any(|(p, b)| p == path && b == blob) {
            row.indexed.push((path.into(), blob.into()));
        }
    }
    if hit.is_some() {
        row.hit = hit;
    }
    true
}
fn relevance(row: &Reference, query: &str) -> (usize, usize, usize) {
    let terms = semantic_subject_terms(query);
    let name = semantic_subject_terms(&row.repo.name);
    let mut text = semantic_subject_terms(&row.hint);
    if let Some(hit) = &row.hit {
        text.extend(semantic_subject_terms(
            hit.description.as_deref().unwrap_or(""),
        ));
    }
    let hits = terms
        .iter()
        .filter(|t| name.contains(*t) || text.contains(*t))
        .count();
    // Prefer corroborated references and actual release hints over generic
    // indexed paths. None of these signals qualifies the source.
    let confidence = usize::from(row.release.is_some()) * 3
        + usize::from(row.origins.len() > 1) * 2
        + usize::from(!row.indexed.is_empty() && hits > 0);
    (confidence, hits, row.origins.len())
}
fn ordered_references(pool: BTreeMap<String, Reference>, query: &str) -> Vec<Reference> {
    let mut rows: Vec<_> = pool.into_values().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(relevance(r, query)));
    let mut out = vec![];
    if !rows.is_empty() {
        out.push(rows.remove(0));
    }
    for origin in ["source", "registry", "repository"] {
        if out.iter().any(|r| r.origins.contains(origin)) {
            continue;
        }
        if let Some(i) = rows.iter().position(|r| r.origins.contains(origin)) {
            out.push(rows.remove(i));
        }
    }
    out.extend(rows);
    out
}
fn github_page(
    query: &str,
    lang: &str,
    code: bool,
) -> Result<serde_json::Value, VerifiedRustError> {
    let q = if code {
        format!("q={query} in:file language:{lang}")
    } else {
        format!("q={query} language:{lang} is:public size:<=4096")
    };
    let jq = if code {
        "{incomplete_results,items:(.items|map({path,sha,repository:.repository.html_url}))}"
    } else {
        "{incomplete_results,items:(.items|map({html_url,private,archived,language,size,description,license:(.license|if .==null then null else {spdx_id} end)}))}"
    };
    Ok(serde_json::from_str(&staged_search(&[
        "api",
        "--hostname",
        "github.com",
        "--method",
        "GET",
        if code {
            "search/code"
        } else {
            "search/repositories"
        },
        "-f",
        &q,
        "-f",
        if code { "per_page=12" } else { "per_page=10" },
        "--jq",
        jq,
    ])?)?)
}
#[derive(Clone, Debug)]
struct RegistryRelease {
    name: String,
    version: String,
}
fn registry_refs(
    query: &str,
    language: &str,
) -> Result<Vec<(String, RegistryRelease)>, VerifiedRustError> {
    let mut refs = vec![];
    if language == "JavaScript" {
        let raw = npm_metadata(&format!(
            "-/v1/search?text={}&size=8",
            query.replace(' ', "%20")
        ))?;
        if let Some(rows) = raw["objects"].as_array() {
            for row in rows.iter().take(8) {
                let p = &row["package"];
                let Some(name) = p["name"]
                    .as_str()
                    .filter(|n| npm_name(n) && !n.starts_with("@types/"))
                else {
                    continue;
                };
                if let Some(url) = p["links"]["repository"].as_str() {
                    if let Some(version) = p["version"].as_str().filter(|v| npm_version(v)) {
                        refs.push((
                            url.into(),
                            RegistryRelease {
                                name: name.into(),
                                version: version.into(),
                            },
                        ));
                    }
                }
            }
        }
    } else {
        let name = query.to_ascii_lowercase().replace([' ', '_'], "-");
        if !npm_name(&name) || name.contains('/') {
            return Ok(refs);
        }
        if let CachedMetadata::Present(raw) = pypi_metadata(&name)? {
            let v: serde_json::Value = serde_json::from_str(&raw)?;
            let i = &v["info"];
            if i["name"]
                .as_str()
                .is_some_and(|n| n.to_ascii_lowercase().replace('_', "-") == name)
            {
                if let Some(urls) = i["project_urls"].as_object() {
                    for (_, u) in urls
                        .iter()
                        .filter(|(k, _)| {
                            matches!(
                                k.to_ascii_lowercase().as_str(),
                                "source" | "source code" | "repository" | "homepage" | "github"
                            )
                        })
                        .take(5)
                    {
                        if let Some(url) = u.as_str().and_then(pypi_repository) {
                            if let Some(version) =
                                i["version"].as_str().filter(|v| pypi_release_version(v))
                            {
                                refs.push((
                                    url.clone_url,
                                    RegistryRelease {
                                        name: name.clone(),
                                        version: version.into(),
                                    },
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(refs)
}

fn npm_repository_url(m: &serde_json::Value) -> Option<&str> {
    m["repository"]
        .as_str()
        .or_else(|| m["repository"]["url"].as_str())
}
fn sha512_registry_integrity(value: &str) -> bool {
    let Some(payload) = value.strip_prefix("sha512-") else {
        return false;
    };
    payload.len() == 88
        && payload.ends_with("==")
        && payload[..86]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}

// Resolve registry references to a specific release source, not HEAD.
// Registry metadata and matching manifests are necessary but do not establish
// archive equivalence, dependency safety, or permission to execute.
fn release_pin(
    row: &Reference,
    language: &str,
    base: &str,
    license: &str,
) -> Result<Option<String>, VerifiedRustError> {
    let Some(release) = &row.release else {
        return Ok(None);
    };
    let same_repo = |url: &str| {
        registry_repo(url).is_some_and(|r| r.clone_url.eq_ignore_ascii_case(&row.repo.clone_url))
    };
    let raw_file = |path: &str, pin: &str| {
        gh(&[
            "api",
            "--hostname",
            "github.com",
            "-H",
            "Accept: application/vnd.github.raw+json",
            &format!("{base}/contents/{path}?ref={pin}"),
        ])
    };
    if language == "JavaScript" {
        if !npm_name(&release.name) || !npm_version(&release.version) {
            return Ok(None);
        }
        let m = npm_metadata(&format!(
            "{}/{}",
            release.name.replace('/', "%2F").replace('@', "%40"),
            release.version
        ))?;
        if m["name"] != release.name
            || m["version"] != release.version
            || m["license"] != license
            || !npm_repository_url(&m).is_some_and(same_repo)
            || !m["dist"]["integrity"]
                .as_str()
                .is_some_and(sha512_registry_integrity)
        {
            return Ok(None);
        }
        let Some(pin) = m["gitHead"].as_str().filter(|p| valid_source_blob(p)) else {
            return Ok(None);
        };
        let manifest: serde_json::Value = serde_json::from_str(&raw_file("package.json", pin)?)?;
        if manifest["name"] != release.name
            || manifest["version"] != release.version
            || manifest["license"] != license
        {
            return Ok(None);
        }
        return Ok(Some(pin.into()));
    }
    if !npm_name(&release.name)
        || release.name.contains('/')
        || !pypi_release_version(&release.version)
    {
        return Ok(None);
    }
    let CachedMetadata::Present(raw) = pypi_metadata(&release.name)? else {
        return Ok(None);
    };
    let m: serde_json::Value = serde_json::from_str(&raw)?;
    let info = &m["info"];
    if info["name"]
        .as_str()
        .is_none_or(|v| v.to_ascii_lowercase().replace('_', "-") != release.name)
        || info["version"] != release.version
        || !info["project_urls"]
            .as_object()
            .is_some_and(|v| v.values().any(|u| u.as_str().is_some_and(same_repo)))
        || !m["urls"].as_array().is_some_and(|v| {
            v.iter().any(|u| {
                u["digests"]["sha256"]
                    .as_str()
                    .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            })
        })
    {
        return Ok(None);
    }
    let mut pins = BTreeSet::new();
    for tag in [format!("v{}", release.version), release.version.clone()] {
        if let Ok(raw) = gh(&[
            "api",
            "--hostname",
            "github.com",
            &format!("{base}/commits/{tag}"),
            "--jq",
            ".sha",
        ]) {
            let pin = raw.trim();
            if valid_source_blob(pin) {
                pins.insert(pin.to_owned());
            }
        }
    }
    if pins.len() != 1 {
        return Ok(None);
    }
    let pin = pins.into_iter().next().unwrap();
    let manifest: toml::Value = match raw_file("pyproject.toml", &pin)?.parse() {
        Ok(m) => m,
        Err(_) => return Ok(None),
    };
    let Some(project) = manifest.get("project") else {
        return Ok(None);
    };
    if project
        .get("name")
        .and_then(toml::Value::as_str)
        .is_none_or(|n| n.to_ascii_lowercase().replace('_', "-") != release.name)
        || project.get("version").and_then(toml::Value::as_str) != Some(release.version.as_str())
    {
        return Ok(None);
    }
    Ok(Some(pin))
}

fn exact_callable_rank(
    intent: Option<&EntrypointIntent>,
    hint: &ProcessProtocolHint,
    symbol: &str,
) -> (u8, usize, usize) {
    let Some(intent) = intent else {
        return (1, 0, 0);
    };
    let ordinary = source_priority(intent, hint);
    if ordinary.0 == 0 {
        return ordinary;
    }
    let evidence = semantic_compatibility(intent, hint);
    for a in &hint.unary_apis {
        if evidence
            .iter()
            .any(|r| r.callable == a.symbol && r.status != "scalar_signature")
        {
            continue;
        }
        if (a.symbol == symbol || a.declared_name.as_deref() == Some(symbol))
            && a.input == intent.input
            && a.output == intent.output
            && export_priority(intent, a).0 >= 3
        {
            return (5, ordinary.1, ordinary.2);
        }
    }
    ordinary
}

// Only use positive, explicit metadata contradictions. Missing metadata
// and ambiguous libraries stay eligible; repository names never prove behavior.
fn unrelated_application(intent: &EntrypointIntent, name: &str, description: &str) -> bool {
    if !intent.offline {
        return false;
    }
    let desc = api_terms(description);
    let name = api_terms(name);
    let subject = api_terms(&intent.result)
        .into_iter()
        .filter(|w| {
            !matches!(
                w.as_str(),
                "raw" | "normalized" | "result" | "output" | "value" | "text"
            )
        })
        .collect::<BTreeSet<_>>();
    if !subject.is_empty() && subject.iter().all(|w| name.contains(w) || desc.contains(w)) {
        return false;
    }
    // Project-level advertised purpose, not a list of particular repositories.
    [
        "scanner",
        "recon",
        "embedding",
        "database",
        "server",
        "middleware",
        "workflow",
        "dashboard",
        "monitoring",
    ]
    .iter()
    .any(|w| desc.contains(*w) || name.contains(*w))
}
fn inspect_reference(
    mut row: Reference,
    language: &str,
    query: &str,
    symbol: &str,
    counts: &mut DiscoveryRejections,
) -> Result<Vec<(ProcessGitCandidate, (u8, usize, usize))>, VerifiedRustError> {
    let base = format!("repos/{}/{}", row.repo.owner, row.repo.name);
    let hit = match row.hit.take() {
        Some(hit) => hit,
        None => serde_json::from_str(&gh(&["api", "--hostname", "github.com", &base])?)?,
    };
    if hit.private
        || hit.archived
        || hit.language.as_deref() != Some(language)
        || hit.size > 32768
        || registry_repo(&hit.html_url)
            .is_none_or(|repo| !repo.clone_url.eq_ignore_ascii_case(&row.repo.clone_url))
    {
        reject(counts, "staged_repository_policy");
        return Ok(vec![]);
    }
    if entrypoint_intent().is_some_and(|i| {
        unrelated_application(&i, &row.repo.name, hit.description.as_deref().unwrap_or(""))
    }) {
        reject(counts, "staged_unrelated_application");
        return Ok(vec![]);
    }
    let Some(license) = hit.license.map(|l| l.spdx_id).filter(|s| {
        matches!(
            s.as_str(),
            "MIT" | "Apache-2.0" | "BSD-2-Clause" | "BSD-3-Clause" | "ISC"
        )
    }) else {
        reject(counts, "license_not_allowed_or_missing");
        return Ok(vec![]);
    };
    let release = if row.release.is_some() {
        match release_pin(&row, language, &base, &license) {
            Ok(Some(pin)) => Some(pin),
            Ok(None) => {
                reject(counts, "staged_release_identity_unresolved");
                return Ok(vec![]);
            }
            Err(error) => {
                reject(counts, "staged_release_metadata_failure");
                return Err(error);
            }
        }
    } else {
        None
    };
    let pin = match &release {
        Some(pin) => pin.clone(),
        None => gh(&[
            "api",
            "--hostname",
            "github.com",
            &format!("{base}/commits/HEAD"),
            "--jq",
            ".sha",
        ])?,
    };
    let pin = pin.trim();
    if !valid_source_blob(pin) {
        return Ok(vec![]);
    }
    if release.is_some() {
        let actual = gh(&[
            "api",
            "--hostname",
            "github.com",
            &format!("{base}/license?ref={pin}"),
            "--jq",
            ".license.spdx_id",
        ])?;
        if actual.trim() != license {
            reject(counts, "staged_release_license_mismatch");
            return Ok(vec![]);
        }
    }
    let inventory: serde_json::Value = serde_json::from_str(&gh(&[
        "api",
        "--hostname",
        "github.com",
        &format!("{base}/git/trees/{pin}?recursive=1"),
        "--jq",
        "{truncated:.truncated,entries:(.tree[:257]|map([.path,.type,.mode,(.size//0),.sha]))}",
    ])?)?;
    let Some(entries) = inventory["entries"].as_array() else {
        return Ok(vec![]);
    };
    if inventory["truncated"] != false || entries.len() > 256 {
        reject(counts, "staged_tree_bound");
        return Ok(vec![]);
    }
    let mut tree: Vec<TreeEntry> = vec![];
    let mut exact = vec![];
    let mut names = BTreeSet::new();
    for entry in entries {
        let (Some(path), Some(kind), Some(mode), Some(size)) = (
            entry[0].as_str(),
            entry[1].as_str(),
            entry[2].as_str(),
            entry[3].as_u64(),
        ) else {
            return Ok(vec![]);
        };
        if !names.insert(path.to_ascii_lowercase()) {
            reject(counts, "ambiguous_tree_path");
            return Ok(vec![]);
        }
        if kind == "blob"
            && mode == "100644"
            && (1..=131072).contains(&size)
            && row
                .indexed
                .iter()
                .any(|(p, b)| p == path && entry[4].as_str() == Some(b.as_str()))
        {
            exact.push(path.to_owned());
        }
        tree.push((path.into(), kind.into(), mode.into(), size));
    }
    if !tree_root_license_present(false, &tree) {
        reject(counts, "license_file_missing");
        return Ok(vec![]);
    }
    let paths = if language == "Python" {
        let (paths, rejections) = candidate_paths_with_rejections(false, &tree, query, None);
        for (reason, n) in rejections {
            *counts.entry(reason).or_insert(0) += n;
        }
        paths
    } else {
        let mut paths = process_entrypoints(language)?
            .iter()
            .filter(|p| {
                tree.iter().any(|(n, k, m, s)| {
                    n == **p && k == "blob" && m == "100644" && (1..=131072).contains(s)
                })
            })
            .map(|p| p.to_string())
            .collect::<Vec<_>>();
        paths.extend(nested_javascript_paths(false, &tree, query, counts));
        paths
    };
    let mut paths = paths;
    // Indexed hits may rank admitted paths, but may never expand admission.
    let terms = api_terms(symbol);
    paths.sort_by_key(|path| {
        let path_terms = api_terms(path);
        let hits = terms.intersection(&path_terms).count();
        (!exact.contains(path), std::cmp::Reverse(hits))
    });
    let mut seen = BTreeSet::new();
    let mut ranked = vec![];
    paths.retain(|path| {
        let candidate = ProcessGitCandidate {
            repository: row.repo.clone_url.clone(),
            commit: pin.into(),
            language: language.into(),
            entrypoint: path.clone(),
            declared_license: license.clone(),
            description: String::new(),
        };
        if retained_negative(&candidate) {
            reject(counts, "retained_exact_contract_rejection");
            false
        } else {
            true
        }
    });
    for path in paths
        .into_iter()
        .filter(|path| seen.insert(path.clone()))
        .take(4)
    {
        if Budget::exhausted() {
            break;
        }
        let c = ProcessGitCandidate {
            repository: row.repo.clone_url.clone(),
            commit: pin.into(),
            language: language.into(),
            entrypoint: path,
            declared_license: license.clone(),
            description: hit
                .description
                .as_deref()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(240)
                .collect(),
        };
        let mut c = c;
        if let Some(r) = &row.release {
            c.description = format!(
                "{} {}@{} (release source pin; archive equivalence unverified): {}",
                if language == "Python" { "PyPI" } else { "npm" },
                r.name,
                r.version,
                c.description
            );
        }
        match c.inspect_protocol() {
            Ok(h)
                if h.direct_json_process_hint
                    || (h.library_export_marker && !h.stdin_marker && !h.stdout_marker) =>
            {
                if entrypoint_intent().is_some_and(|i| {
                    i.offline
                        && h.static_behavior
                            .flags
                            .contains("network_capability_import")
                }) {
                    reject(counts, "staged_offline_network_capability");
                    continue;
                }
                let rank = exact_callable_rank(entrypoint_intent().as_ref(), &h, symbol);
                let semantic = current_semantic_compatibility(&h);
                if !semantic.is_empty()
                    && semantic
                        .iter()
                        .all(|r| matches!(r.status.as_str(), "input_conflict" | "output_conflict"))
                {
                    reject(counts, "staged_semantic_incompatible");
                    continue;
                }
                ranked.push((c, rank));
                if rank.0 >= 3 {
                    break;
                }
            }
            _ => reject(counts, "staged_protocol_unavailable_or_ineligible"),
        }
    }
    Ok(ranked)
}

// A deliberately bounded, non-executing audit of *observed* local import
// edges. Unknown dynamic targets, external packages and missing files block
// this check. Full archive, runtime and advisory qualification remains separate.
fn local_import_candidates(language: &str, from: &str, import: &str) -> Vec<String> {
    let dir = from.rsplit_once('/').map_or("", |(d, _)| d);
    if language == "JavaScript" {
        if !import.starts_with("./") && !import.starts_with("../") {
            return vec![];
        }
        let mut parts = dir.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>();
        for part in import.split('/') {
            if part == "." {
                continue;
            }
            if part == ".." {
                if parts.pop().is_none() {
                    return vec![];
                }
                continue;
            }
            if part.is_empty()
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                || part.ends_with('.')
                || part.len() > 128
            {
                return vec![];
            }
            if matches!(
                part.split('.')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str(),
                "con"
                    | "prn"
                    | "aux"
                    | "nul"
                    | "com1"
                    | "com2"
                    | "com3"
                    | "com4"
                    | "com5"
                    | "com6"
                    | "com7"
                    | "com8"
                    | "com9"
                    | "lpt1"
                    | "lpt2"
                    | "lpt3"
                    | "lpt4"
                    | "lpt5"
                    | "lpt6"
                    | "lpt7"
                    | "lpt8"
                    | "lpt9"
            ) {
                return vec![];
            }
            parts.push(part);
        }
        if parts.is_empty() {
            return vec![];
        }
        let root = parts.join("/");
        if [".js", ".json", ".cjs", ".mjs"]
            .iter()
            .any(|ext| root.ends_with(ext))
        {
            vec![root]
        } else {
            vec![
                format!("{root}.js"),
                format!("{root}/index.js"),
                format!("{root}.json"),
            ]
        }
    } else {
        let levels = import.bytes().take_while(|b| *b == b'.').count();
        let rel = &import[levels..];
        let mut parents = dir.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>();
        if levels > 0 {
            if levels > parents.len() {
                return vec![];
            }
            for _ in 1..levels {
                parents.pop();
            }
        } else {
            // Absolute imports are resolved against the repository root.
            // A src-layout candidate can also refer to its top-level package.
            parents.clear();
            if from.starts_with("src/") {
                parents.push("src");
            }
        }
        let prefix = if parents.is_empty() {
            String::new()
        } else {
            format!("{}/", parents.join("/"))
        };
        if rel.is_empty()
            || rel.split('.').any(|p| {
                let lower = p.to_ascii_lowercase();
                p.is_empty()
                    || p.len() > 64
                    || !p
                        .as_bytes()
                        .first()
                        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                    || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
                    || (lower.len() == 4
                        && (lower.starts_with("com") || lower.starts_with("lpt"))
                        && matches!(lower.as_bytes()[3], b'1'..=b'9'))
            })
        {
            return vec![];
        }
        let root = format!("{prefix}{}", rel.replace('.', "/"));
        vec![format!("{root}.py"), format!("{root}/__init__.py")]
    }
}
fn known_inert_builtin(language: &str, import: &str) -> bool {
    if language == "JavaScript" {
        matches!(
            import.strip_prefix("node:").unwrap_or(import),
            "url" | "path" | "querystring" | "util" | "assert" | "buffer"
        )
    } else {
        matches!(
            import,
            "__future__"
                | "typing"
                | "collections"
                | "collections.abc"
                | "functools"
                | "re"
                | "ipaddress"
                | "urllib.parse"
                | "unicodedata"
                | "math"
                | "string"
                | "json"
                | "itertools"
                | "operator"
                | "enum"
                | "dataclasses"
        )
    }
}
fn observe_local_closure(c: &ProcessGitCandidate) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    let mut files = vec![];
    let mut blocked = BTreeSet::new();
    let Ok(repo) = GitHubRepository::parse(&c.repository) else {
        return serde_json::json!({"status":"blocked","reason":"invalid_repository","qualified":false});
    };
    let base = format!("repos/{}/{}", repo.owner, repo.name);
    let inv = gh(&[
        "api",
        "--hostname",
        "github.com",
        &format!("{base}/git/trees/{}?recursive=1", c.commit),
        "--jq",
        "{truncated:.truncated,entries:(.tree[:257]|map([.path,.type,.mode,(.size//0),.sha]))}",
    ])
    .ok()
    .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
    let Some(inv) = inv else {
        return serde_json::json!({"status":"blocked","reason":"tree_unavailable","qualified":false});
    };
    let Some(entries) = inv["entries"]
        .as_array()
        .filter(|v| v.len() <= 256 && inv["truncated"] == false)
    else {
        return serde_json::json!({"status":"blocked","reason":"tree_bound","qualified":false});
    };
    let mut paths = BTreeSet::new();
    if entries.iter().any(|e| {
        e[0].as_str()
            .is_none_or(|p| !paths.insert(p.to_ascii_lowercase()))
    }) {
        return serde_json::json!({"status":"blocked","reason":"ambiguous_tree_path","qualified":false});
    }
    let regular = |path: &str| {
        entries.iter().find(|e| {
            e[0] == path
                && e[1] == "blob"
                && e[2] == "100644"
                && e[3].as_u64().is_some_and(|n| (1..=131072).contains(&n))
                && e[4].as_str().is_some_and(valid_source_blob)
        })
    };
    let manifest_path = if c.language == "Python" {
        "pyproject.toml"
    } else {
        "package.json"
    };
    if regular(manifest_path).is_some() {
        match gh(&[
            "api",
            "--hostname",
            "github.com",
            "-H",
            "Accept: application/vnd.github.raw+json",
            &format!("{base}/contents/{manifest_path}?ref={}", c.commit),
        ]) {
            Ok(raw) if raw.len() <= 131072 => {
                let deps = if c.language == "Python" {
                    raw.parse::<toml::Value>()
                        .ok()
                        .and_then(|m| m.get("project").cloned())
                        .map(|project| {
                            let dynamic = project
                                .get("dynamic")
                                .and_then(toml::Value::as_array)
                                .is_some_and(|v| {
                                    v.iter().any(|d| d.as_str() == Some("dependencies"))
                                });
                            dynamic
                                || project
                                    .get("dependencies")
                                    .is_some_and(|d| d.as_array().is_none_or(|v| !v.is_empty()))
                        })
                } else {
                    serde_json::from_str::<serde_json::Value>(&raw)
                        .ok()
                        .map(|m| {
                            [
                                "dependencies",
                                "optionalDependencies",
                                "peerDependencies",
                                "bundledDependencies",
                                "bundleDependencies",
                            ]
                            .iter()
                            .any(|k| {
                                m.get(k).is_some_and(|v| match v {
                                    serde_json::Value::Object(v) => !v.is_empty(),
                                    serde_json::Value::Array(v) => !v.is_empty(),
                                    _ => true,
                                })
                            })
                        })
                };
                if deps != Some(false) {
                    blocked.insert("manifest_external_or_unresolved_dependencies".into());
                }
                files.push(serde_json::json!({"path":manifest_path,"retrieved_utf8_sha256":format!("{:x}",Sha256::digest(raw.as_bytes()))}));
            }
            _ => {
                blocked.insert("manifest_unavailable".into());
            }
        }
    } else {
        blocked.insert("manifest_missing".into());
    }
    let mut pending = vec![c.entrypoint.clone()];
    let mut seen = BTreeSet::new();
    while let Some(path) = pending.pop() {
        if seen.contains(&path) {
            continue;
        }
        if seen.len() >= 12 || Budget::exhausted() {
            blocked.insert("closure_budget".to_owned());
            break;
        }
        seen.insert(path.clone());
        let Some(entry) = regular(&path) else {
            blocked.insert(format!("missing_regular_file:{path}"));
            continue;
        };
        if c.language == "Python" {
            let parts = path.split('/').collect::<Vec<_>>();
            for n in 1..parts.len() {
                let init = format!("{}/__init__.py", parts[..n].join("/"));
                if regular(&init).is_some() {
                    pending.push(init);
                } else {
                    blocked.insert(format!("package_initializer_unverified:{init}"));
                }
            }
        }
        let Ok(raw) = gh(&[
            "api",
            "--hostname",
            "github.com",
            "-H",
            "Accept: application/vnd.github.raw+json",
            &format!("{base}/contents/{path}?ref={}", c.commit),
        ]) else {
            blocked.insert(format!("source_unavailable:{path}"));
            continue;
        };
        if raw.len() > 131072 {
            blocked.insert(format!("source_bound:{path}"));
            continue;
        }
        files.push(serde_json::json!({"path":path,"tree_blob":entry[4],"retrieved_utf8_sha256":format!("{:x}",Sha256::digest(raw.as_bytes()))}));
        if path.ends_with(".json") {
            if serde_json::from_str::<serde_json::Value>(&raw).is_err() {
                blocked.insert(format!("invalid_json:{path}"));
            }
            continue;
        }
        let lang = if c.language == "Python" {
            composer_intelligence::SourceLanguage::Python
        } else {
            composer_intelligence::SourceLanguage::JavaScript
        };
        let b = composer_intelligence::inspect_static_behavior(lang, &raw);
        if !b.parsed || b.truncated || b.unresolved_imports {
            blocked.insert(format!("unresolved_import_analysis:{path}"));
        }
        for flag in b.flags.iter().filter(|f| {
            matches!(
                f.as_str(),
                "possible_external_effect"
                    | "environment_read"
                    | "legacy_runtime_symbol"
                    | "network_capability_import"
            )
        }) {
            blocked.insert(format!("source_risk:{path}:{flag}"));
        }
        for import in &b.imports {
            let options = local_import_candidates(&c.language, &path, import);
            let found = options
                .into_iter()
                .filter(|p| regular(p).is_some())
                .collect::<Vec<_>>();
            if found.len() == 1 {
                pending.push(found[0].clone());
            } else if found.is_empty() && known_inert_builtin(&c.language, import) {
                continue;
            } else {
                blocked.insert(format!("unresolved_dependency:{path}:{import}"));
            }
        }
    }
    serde_json::json!({"repository":c.repository,"commit":c.commit,"entrypoint":c.entrypoint,"status":if blocked.is_empty(){"observed_local_edges_resolved"}else{"blocked"},"files":files,"blockers":blocked,"archive_equivalence_verified":false,"full_dependency_closure_verified":false,"qualified":false})
}

const MAX_INSPECTION_WORKERS: usize = 3;
const MAX_INSPECTION_REPOSITORIES: usize = 12;

fn worker_budget(left: std::time::Duration, strong_reference: bool) -> std::time::Duration {
    // Give high-quality references a longer slice, but never allow a
    // single wave to consume an unbounded amount of the slot.
    left.min(std::time::Duration::from_millis(if strong_reference {
        5000
    } else {
        2200
    }))
}
fn strong_reference(row: &Reference, query: &str) -> bool {
    !row.indexed.is_empty() || row.release.is_some() || relevance(row, query).1 >= 2
}
fn inspect_wave(
    rows: Vec<Reference>,
    language: &str,
    query: &str,
    symbol: &str,
    deadline: std::time::Instant,
) -> Vec<(
    Result<Vec<(ProcessGitCandidate, (u8, usize, usize))>, VerifiedRustError>,
    DiscoveryRejections,
    bool,
)> {
    let cache = PUBLIC_DISCOVERY_CACHE.with(|c| c.borrow().clone());
    let intent = entrypoint_intent();
    std::thread::scope(|scope| {
        let mut workers = vec![];
        for row in rows {
            let cache = cache.clone();
            let intent = intent.clone();
            let strong = strong_reference(&row, query);
            workers.push(scope.spawn(move || {
                let prior = PUBLIC_DISCOVERY_CACHE.with(|c| c.replace(cache));
                let _cache = CacheScope(prior);
                let previous = ENTRYPOINT_INTENT.with(|c| c.replace(intent));
                let _intent = EntrypointIntentGuard {
                    previous,
                    _thread: std::marker::PhantomData,
                };
                let _budget = Budget::start(worker_budget(
                    deadline.saturating_duration_since(std::time::Instant::now()),
                    strong,
                ));
                let mut counts = DiscoveryRejections::new();
                let result = inspect_reference(row, language, query, symbol, &mut counts);
                (result, counts, Budget::exhausted())
            }));
        }
        workers
            .into_iter()
            .map(|worker| {
                worker.join().unwrap_or_else(|_| {
                    (
                        Err(VerifiedRustError::Dependency(
                            "metadata inspection worker failed".into(),
                        )),
                        DiscoveryRejections::new(),
                        true,
                    )
                })
            })
            .collect()
    })
}

enum CollectedRoute {
    Registry(Vec<(String, RegistryRelease)>),
    GitHub(serde_json::Value),
}
const MAX_COLLECTION_WORKERS: usize = 3;
type CollectionOutcome<'a, T> = (
    &'static str,
    &'a str,
    Result<T, VerifiedRustError>,
    u64,
    bool,
);

// A shared deadline bounds the wave. Each worker has a separate thread-local
// deadline, so transport latency in one route cannot consume another's budget.
// The metadata transport itself enforces that deadline and kills timed-out
// subprocesses; this is not a general-purpose cancellation mechanism.
fn collect_wave<'a, T: Send>(
    routes: &[(&'static str, &'a str)],
    allowance: std::time::Duration,
    retrieve: impl Fn(&str, &str) -> Result<T, VerifiedRustError> + Sync,
) -> Vec<CollectionOutcome<'a, T>> {
    assert!(routes.len() <= MAX_COLLECTION_WORKERS);
    let allowance = Budget::remaining().map_or(allowance, |left| left.min(allowance));
    let deadline = std::time::Instant::now() + allowance;
    let cache = PUBLIC_DISCOVERY_CACHE.with(|c| c.borrow().clone());
    std::thread::scope(|scope| {
        let mut workers = vec![];
        for &(origin, query) in routes {
            let cache = cache.clone();
            let retrieve = &retrieve;
            workers.push((
                origin,
                query,
                scope.spawn(move || {
                    let prior = PUBLIC_DISCOVERY_CACHE.with(|c| c.replace(cache));
                    let _cache = CacheScope(prior);
                    let _budget = Budget::start(
                        deadline.saturating_duration_since(std::time::Instant::now()),
                    );
                    let started = std::time::Instant::now();
                    let result = if Budget::exhausted() {
                        Err(VerifiedRustError::Dependency(
                            "provider deadline exhausted".into(),
                        ))
                    } else {
                        retrieve(origin, query)
                    };
                    (
                        result,
                        started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                        Budget::exhausted(),
                    )
                }),
            ));
        }
        workers
            .into_iter()
            .map(|(origin, query, worker)| {
                let (result, ms, expired) = worker.join().unwrap_or_else(|_| {
                    (
                        Err(VerifiedRustError::Dependency(
                            "metadata collection worker failed".into(),
                        )),
                        0,
                        true,
                    )
                });
                (origin, query, result, ms, expired)
            })
            .collect()
    })
}

pub fn discover_staged_process_git(
    symbol: &str,
    queries: &[String],
    language: &str,
    excluded: &[String],
    counts: &mut DiscoveryRejections,
) -> Result<StagedAcquisitionReport, VerifiedRustError> {
    if !api_identifier(symbol)
        || queries.is_empty()
        || queries.len() > 3
        || queries.iter().any(|q| !valid_query(q))
        || !matches!(language, "Python" | "JavaScript")
    {
        return Err(VerifiedRustError::Unsafe(
            "invalid staged discovery input".into(),
        ));
    }
    let Some(remaining) = Budget::remaining() else {
        return Err(VerifiedRustError::Unsafe(
            "staged discovery requires bounded metadata".into(),
        ));
    };
    let mut report = StagedAcquisitionReport::default();
    let mut pool = BTreeMap::new();
    {
        let _collect = Budget::start(remaining * 3 / 10);
        let alternate = queries.iter().skip(1).find(|q| *q != &queries[0]);
        let mut routes = vec![
            ("source", symbol),
            ("registry", queries[0].as_str()),
            ("repository", queries[0].as_str()),
        ];
        if let Some(q) = alternate {
            routes.push(("repository", q));
        }
        let started = std::time::Instant::now();
        let mut collected = vec![];
        for (index, wave) in routes.chunks(MAX_COLLECTION_WORKERS).enumerate() {
            let Some(left) =
                Budget::remaining().filter(|d| *d >= std::time::Duration::from_millis(300))
            else {
                report.incomplete = true;
                break;
            };
            // Preserve a slice for the distinct alternate query; never retry a route.
            let allowance = if index == 0 && routes.len() > MAX_COLLECTION_WORKERS {
                left * 3 / 4
            } else {
                left
            };
            report.collection_peak_workers = report.collection_peak_workers.max(wave.len());
            collected.extend(collect_wave(wave, allowance, |origin, query| {
                if origin == "registry" {
                    registry_refs(query, language).map(CollectedRoute::Registry)
                } else {
                    github_page(query, language, origin == "source").map(CollectedRoute::GitHub)
                }
            }));
        }
        report.collection_elapsed_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        for (origin, query, result, elapsed_ms, expired) in collected {
            let (rows, partial) = match &result {
                Ok(CollectedRoute::Registry(rows)) => (rows.len(), false),
                Ok(CollectedRoute::GitHub(page)) => (
                    page["items"].as_array().map_or(0, Vec::len),
                    page["incomplete_results"] != false,
                ),
                Err(_) => (0, true),
            };
            report.collection_routes.push(serde_json::json!({"origin":origin,"query":query,"elapsed_ms":elapsed_ms,"expired":expired,"success":result.is_ok(),"partial":partial||expired,"rows":rows}));
            report.incomplete |= expired || partial;
            if origin == "registry" {
                report.registry_queries += 1;
                match result {
                    Ok(CollectedRoute::Registry(rows)) => {
                        for (url, release) in rows {
                            if offer(&mut pool, &url, origin, &release.name, None, None, excluded) {
                                if let Some(repo) = registry_repo(&url) {
                                    let row = pool
                                        .get_mut(&repo.clone_url.to_ascii_lowercase())
                                        .expect("accepted reference");
                                    if row.release.is_none() {
                                        row.release = Some(release);
                                    }
                                }
                                report.references += 1;
                                report.registry_references += 1;
                            }
                        }
                    }
                    _ => {
                        report.collection_failures += 1;
                        report.incomplete = true;
                    }
                }
            } else {
                if origin == "source" {
                    report.source_queries += 1;
                } else {
                    report.repository_queries += 1;
                }
                match result {
                    Ok(CollectedRoute::GitHub(page)) => {
                        report.incomplete |= page["incomplete_results"] != false;
                        if let Some(hits) = page["items"].as_array() {
                            for hit in hits.iter().take(12) {
                                if origin == "source" {
                                    let (Some(url), Some(path), Some(blob)) = (
                                        hit["repository"].as_str(),
                                        hit["path"].as_str(),
                                        hit["sha"].as_str(),
                                    ) else {
                                        continue;
                                    };
                                    if valid_process_entry(language, path)
                                        && valid_source_blob(blob)
                                        && offer(
                                            &mut pool,
                                            url,
                                            origin,
                                            path,
                                            Some((path, blob)),
                                            None,
                                            excluded,
                                        )
                                    {
                                        report.references += 1;
                                        report.source_references += 1;
                                    }
                                } else if let Ok(h) =
                                    serde_json::from_value::<ProcessHit>(hit.clone())
                                {
                                    if h.private
                                        || h.archived
                                        || h.language.as_deref() != Some(language)
                                    {
                                        continue;
                                    }
                                    let url = h.html_url.clone();
                                    let desc = h.description.clone().unwrap_or_default();
                                    if offer(
                                        &mut pool,
                                        &url,
                                        origin,
                                        &desc,
                                        None,
                                        Some(h),
                                        excluded,
                                    ) {
                                        report.references += 1;
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        report.collection_failures += 1;
                        report.incomplete = true;
                    }
                }
            }
        }
    }
    report.distinct_repositories = pool.len();
    let rows = ordered_references(pool, &queries.join(" "));
    // Keep the established worker cap and preserve more fallback time when
    // reference collection failed or produced no high-confidence hints.
    let reserve = if report.collection_failures > 0
        || (report.source_references == 0 && report.registry_references == 0)
    {
        remaining * 3 / 10
    } else {
        remaining / 4
    };
    let audit_reserve = remaining * 15 / 100;
    let available = Budget::remaining()
        .unwrap_or_default()
        .saturating_sub(reserve + audit_reserve);
    let mut ranked = vec![];
    if !available.is_zero() {
        let _inspection = Budget::start(available);
        let deadline = std::time::Instant::now() + Budget::remaining().unwrap_or_default();
        let joined = queries.join(" ");
        let mut pending = rows.into_iter().take(MAX_INSPECTION_REPOSITORIES);
        loop {
            let Some(left) =
                Budget::remaining().filter(|d| *d >= std::time::Duration::from_millis(700))
            else {
                break;
            };
            let strong = ranked
                .iter()
                .filter(|(_, rank): &&(ProcessGitCandidate, (u8, usize, usize))| rank.0 >= 4)
                .map(|(c, _)| c.repository.to_ascii_lowercase())
                .collect::<BTreeSet<_>>()
                .len();
            if strong >= 2 {
                break;
            }
            let worker_count = if left < std::time::Duration::from_secs(2) {
                1
            } else {
                MAX_INSPECTION_WORKERS
            };
            let wave: Vec<_> = pending.by_ref().take(worker_count).collect();
            if wave.is_empty() {
                break;
            }
            report.inspection_waves += 1;
            report.peak_workers = report.peak_workers.max(wave.len());
            report.inspected_repositories += wave.len();
            for (result, local, expired) in inspect_wave(wave, language, &joined, symbol, deadline)
            {
                for (reason, n) in local {
                    *counts.entry(reason).or_insert(0) += n;
                }
                report.incomplete |= expired;
                match result {
                    Ok(mut found) => ranked.append(&mut found),
                    Err(_) => {
                        report.inspection_failures += 1;
                        report.incomplete = true;
                    }
                }
            }
        }
    }
    report.uninspected_repositories = report
        .distinct_repositories
        .saturating_sub(report.inspected_repositories);
    report.incomplete |= report.uninspected_repositories > 0;
    report.exact_callable_candidates = ranked.iter().filter(|(_, r)| r.0 == 5).count();
    report.release_pinned_candidates = ranked
        .iter()
        .filter(|(c, _)| {
            c.description
                .contains("(release source pin; archive equivalence unverified)")
        })
        .count();
    ranked.sort_by_key(|(_, rank)| std::cmp::Reverse(*rank));
    let mut seen = BTreeSet::new();
    let mut first = vec![];
    let mut rest = vec![];
    for (c, _) in ranked {
        if seen.insert(c.repository.to_ascii_lowercase()) {
            first.push(c);
        } else {
            rest.push(c);
        }
    }
    first.extend(rest);
    first.truncate(6);
    report.candidates = first;
    // Budget was reserved before inspection, so a closure observation is
    // attempted even when every candidate is weak. No observation confers approval.
    if let Some(c) = report.candidates.first() {
        let allowance = Budget::remaining()
            .unwrap_or_default()
            .saturating_sub(reserve)
            .min(audit_reserve);
        if !allowance.is_zero() {
            let _closure = Budget::start(allowance);
            let mut obs = observe_local_closure(c);
            if let Some(map) = obs.as_object_mut() {
                map.insert("repository".into(), serde_json::json!(c.repository));
                map.insert("commit".into(), serde_json::json!(c.commit));
                map.insert("entrypoint".into(), serde_json::json!(c.entrypoint));
                map.insert(
                    "full_dependency_closure_verified".into(),
                    serde_json::json!(false),
                );
                map.insert("qualified".into(), serde_json::json!(false));
            }
            report.closure_observations.push(obs);
        } else {
            report.closure_observations.push(serde_json::json!({"repository":c.repository,"commit":c.commit,"entrypoint":c.entrypoint,"status":"blocked","reason":"reserved_budget_consumed","qualified":false,"full_dependency_closure_verified":false}));
        }
    }
    // Uninspected references are explicitly counted; bounded policy is not a global absence claim.
    Ok(report)
}

#[cfg(test)]
mod staged_acquisition_tests {
    use super::*;
    #[test]
    fn deduplicates_canonical_repositories_and_retains_origin_evidence() {
        let mut pool = BTreeMap::new();
        assert!(offer(
            &mut pool,
            "https://github.com/example/first",
            "registry",
            "first",
            None,
            None,
            &[]
        ));
        assert!(offer(
            &mut pool,
            "https://github.com/Example/First.git",
            "source",
            "first",
            Some(("index.js", "0123456789012345678901234567890123456789")),
            None,
            &[]
        ));
        assert_eq!(pool.len(), 1);
        assert_eq!(pool.values().next().unwrap().origins.len(), 2);
        assert!(!offer(
            &mut pool,
            "https://github.com/blocked/project",
            "registry",
            "",
            None,
            None,
            &["blocked".into()]
        ));
        assert!(!offer(
            &mut pool,
            "https://evil.example/example/project",
            "registry",
            "",
            None,
            None,
            &[]
        ));
    }
    #[test]
    fn repository_diversity_precedes_repeated_provider_hits() {
        let mut pool = BTreeMap::new();
        for name in ["aaa", "bbb"] {
            assert!(offer(
                &mut pool,
                &format!("https://github.com/example/{name}"),
                "repository",
                "hostname",
                None,
                None,
                &[]
            ));
        }
        assert!(offer(
            &mut pool,
            "https://github.com/example/ccc",
            "registry",
            "hostname",
            None,
            None,
            &[]
        ));
        let rows = ordered_references(pool, "hostname");
        assert_ne!(rows[0].repo.clone_url, rows[1].repo.clone_url);
        assert!(rows[..2].iter().any(|r| r.origins.contains("repository")));
        assert!(rows[..2].iter().any(|r| r.origins.contains("registry")));
    }
    #[test]
    fn invalid_query_never_transports() {
        assert!(
            discover_staged_process_git(
                "getResult",
                &["foo repo:private".into()],
                "Python",
                &[],
                &mut DiscoveryRejections::new()
            )
            .is_err()
        );
        assert!(
            discover_staged_process_git(
                "--help",
                &["foo".into()],
                "Python",
                &[],
                &mut DiscoveryRejections::new()
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod adaptive_acquisition_tests {
    use super::*;
    #[test]
    fn adaptive_workers_are_bounded_and_weighted() {
        use std::time::Duration;
        assert_eq!(MAX_INSPECTION_WORKERS, 3);
        assert_eq!(MAX_INSPECTION_REPOSITORIES, 12);
        let left = Duration::from_secs(10);
        assert!(worker_budget(left, true) > worker_budget(left, false));
        assert_eq!(
            worker_budget(Duration::from_millis(12), true),
            Duration::from_millis(12)
        );
    }
    #[test]
    fn exact_signature_priority_requires_both_types_and_no_conflict() {
        let _guard = scoped_entrypoint_contract(
            "Normalize URL",
            "text",
            "text",
            "normalized_url",
            "Normalize URL preserving path and query",
        );
        let intent = entrypoint_intent();
        let source = "def normalize_url(raw: str) -> str:\n    return raw.lower()\n";
        let mut hint = protocol_hint("Python", source);
        hint.unary_apis = inspect_unary_source("Python", "index.py", source);
        hint.static_behavior = composer_intelligence::inspect_static_behavior(
            composer_intelligence::SourceLanguage::Python,
            source,
        );
        assert_eq!(
            exact_callable_rank(intent.as_ref(), &hint, "normalize_url").0,
            5
        );
        assert!(exact_callable_rank(intent.as_ref(), &hint, "different_symbol").0 < 5);
        hint.unary_apis[0].output = "boolean".into();
        assert_eq!(
            exact_callable_rank(intent.as_ref(), &hint, "normalize_url").0,
            0
        );
        hint.unary_apis[0].output = "text".into();
        hint.static_behavior
            .flags
            .insert("ordering_transform".into());
        assert_eq!(
            exact_callable_rank(intent.as_ref(), &hint, "normalize_url").0,
            0
        );
    }
    #[test]
    fn concurrent_cache_is_scoped_and_reused() {
        let (_, stats) = with_public_discovery_cache(|| {
            let cache = PUBLIC_DISCOVERY_CACHE.with(|c| c.borrow().clone());
            let key = vec!["test-worker".into()];
            cached_metadata(key.clone(), || Ok(CachedMetadata::Present("value".into()))).unwrap();
            std::thread::scope(|scope| {
                let k = key.clone();
                scope.spawn(move||{
                    let prior=PUBLIC_DISCOVERY_CACHE.with(|c|c.replace(cache));
                    let _guard=CacheScope(prior);
                    assert!(matches!(cached_metadata(k,||panic!("cached key should not fetch")).unwrap(),CachedMetadata::Present(s) if s=="value"));
                }).join().unwrap();
            });
        });
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.stored, 1);
    }
}

#[cfg(test)]
mod semantic_stage_tests {
    use super::*;
    #[test]
    fn scope_screen_preserves_relevant_libraries() {
        let _scope = scoped_entrypoint_contract(
            "Extract hostname from URL",
            "text",
            "text",
            "hostname",
            "offline application",
        );
        let i = entrypoint_intent().unwrap();
        assert!(unrelated_application(
            &i,
            "sample-server",
            "A database server"
        ));
        assert!(!unrelated_application(
            &i,
            "hostname-parser",
            "Parse hostname for a server"
        ));
        assert!(!unrelated_application(&i, "unknown", ""));
    }
    #[test]
    fn local_edges_are_bounded_and_unsafe_targets_unresolved() {
        assert_eq!(
            local_import_candidates("Python", "pkg/main.py", "._data"),
            vec!["pkg/_data.py", "pkg/_data/__init__.py"]
        );
        assert_eq!(
            local_import_candidates("JavaScript", "src/main.js", "./table.json"),
            vec!["src/table.json"]
        );
        assert!(local_import_candidates("JavaScript", "src/main.js", "../../outside").is_empty());
        assert!(local_import_candidates("Python", "pkg/main.py", "..outside").is_empty());
        assert!(!known_inert_builtin("Python", "requests"));
        assert!(!known_inert_builtin("JavaScript", "fs"));
    }
}

#[cfg(test)]
mod acquisition12_import_tests {
    use super::*;
    #[test]
    fn package_absolute_and_relative_imports_are_bounded() {
        assert_eq!(
            local_import_candidates("Python", "pkg/main.py", "pkg.helpers"),
            vec!["pkg/helpers.py", "pkg/helpers/__init__.py"]
        );
        assert_eq!(
            local_import_candidates("Python", "src/pkg/main.py", "pkg.helpers"),
            vec!["src/pkg/helpers.py", "src/pkg/helpers/__init__.py"]
        );
        assert_eq!(
            local_import_candidates("Python", "pkg/sub/main.py", "..helpers"),
            vec!["pkg/helpers.py", "pkg/helpers/__init__.py"]
        );
        assert!(local_import_candidates("Python", "pkg/main.py", "..helpers").is_empty());
        assert!(local_import_candidates("Python", "pkg/main.py", "pkg.con").is_empty());
    }
}

#[cfg(test)]
mod acquisition13_collection_tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn slow_provider_does_not_starve_fast_or_partial_provider() {
        let routes = [
            ("source", "getValue"),
            ("registry", "value text"),
            ("repository", "value parser"),
        ];
        let _parent = Budget::start(Duration::from_millis(600));
        let results = collect_wave(&routes, Duration::from_millis(120), |origin, _| {
            if origin == "source" {
                while !Budget::exhausted() {
                    std::thread::sleep(Duration::from_millis(2));
                }
                return Err(VerifiedRustError::Dependency("fixture timeout".into()));
            }
            Ok(serde_json::json!({"items":[origin],"incomplete_results":origin=="repository"}))
        });
        assert_eq!(results.len(), 3);
        assert!(results[0].2.is_err() && results[0].4);
        assert_eq!(results[1].2.as_ref().unwrap()["items"][0], "registry");
        assert_eq!(results[2].2.as_ref().unwrap()["incomplete_results"], true);
        assert!(!results[1].4 && !results[2].4);
        assert!(Budget::remaining().unwrap() > Duration::from_millis(100));
    }
    #[test]
    fn provider_deadline_is_clamped_to_parent_and_restored() {
        let _parent = Budget::start(Duration::from_millis(200));
        let before = Budget::remaining().unwrap();
        let results = collect_wave(&[("registry", "value")], Duration::from_secs(10), |_, _| {
            Ok(Budget::remaining().unwrap())
        });
        assert!(results[0].2.as_ref().unwrap() <= &before);
        assert!(Budget::remaining().unwrap() <= before);
    }
    #[test]
    fn zero_deadline_does_not_invoke_transport() {
        let results = collect_wave(
            &[("registry", "value")],
            Duration::ZERO,
            |_, _| -> Result<(), VerifiedRustError> { panic!("transport must not start") },
        );
        assert!(results[0].2.is_err() && results[0].4);
    }
    #[test]
    fn failed_provider_keeps_successful_rows() {
        let results = collect_wave(
            &[("source", "value"), ("registry", "value")],
            Duration::from_secs(1),
            |origin, _| {
                if origin == "source" {
                    Err(VerifiedRustError::Dependency(
                        "fixture transport failure".into(),
                    ))
                } else {
                    Ok(vec!["retained"])
                }
            },
        );
        assert!(results[0].2.is_err());
        assert_eq!(results[1].2.as_ref().unwrap(), &vec!["retained"]);
    }
}

#[cfg(test)]
mod acquisition14_stage_tests {
    use super::*;
    #[test]
    fn corroborated_release_reference_outranks_generic_index_hit() {
        let mut pool = BTreeMap::new();
        assert!(offer(
            &mut pool,
            "https://github.com/example/generic",
            "source",
            "index.js",
            Some(("index.js", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")),
            None,
            &[]
        ));
        assert!(offer(
            &mut pool,
            "https://github.com/example/library",
            "registry",
            "hostname",
            None,
            None,
            &[]
        ));
        pool.values_mut()
            .find(|r| r.repo.name == "library")
            .unwrap()
            .release = Some(RegistryRelease {
            name: "library".into(),
            version: "1.0.0".into(),
        });
        assert_eq!(
            ordered_references(pool, "url hostname")[0].repo.name,
            "library"
        );
    }
    #[test]
    fn release_repository_metadata_and_integrity_are_strict() {
        assert_eq!(
            npm_repository_url(
                &serde_json::json!({"repository":"https://github.com/example/library"})
            ),
            Some("https://github.com/example/library")
        );
        assert_eq!(
            npm_repository_url(
                &serde_json::json!({"repository":{"url":"https://github.com/example/library"}})
            ),
            Some("https://github.com/example/library")
        );
        assert!(sha512_registry_integrity(&format!(
            "sha512-{}==",
            "A".repeat(86)
        )));
        assert!(!sha512_registry_integrity("sha512-unverified"));
        assert!(!sha512_registry_integrity(&format!(
            "sha512-{}==",
            "!".repeat(86)
        )));
    }
    #[test]
    fn local_module_resolution_never_crosses_repository_root() {
        assert_eq!(
            local_import_candidates("JavaScript", "src/lib/main.js", "../data.json"),
            vec!["src/data.json"]
        );
        assert_eq!(
            local_import_candidates("JavaScript", "src/main.js", "./helper.cjs"),
            vec!["src/helper.cjs"]
        );
        assert!(local_import_candidates("JavaScript", "src/main.js", "../../outside").is_empty());
        assert!(local_import_candidates("JavaScript", "src/main.js", "./con.js").is_empty());
    }
}
