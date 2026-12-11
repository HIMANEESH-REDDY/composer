//! Bounded public registry discovery and reviewed pipeline handoff.
//! Model suggestions and registry metadata are advisory, never review authority.
use crate::{
    CompositionModel,
    assisted::retry_json,
    contract_draft::{clean, identifier},
};
use composer_integration::{
    PolyglotComponent, PolyglotDependencyRequest, PolyglotOptions, PolyglotPipelineCase,
    compose_verified_polyglot_with_dependencies, resolve_native_dependencies,
};
use composer_intelligence::SourceLanguage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    process::Command,
};

pub(crate) const SYSTEM: &str = "Infer an ordered pipeline of two to five Python, JavaScript, Go, Rust, C or C++ components from the requirement. Preserve explicitly requested language and order. Return JSON stages, each with name (ASCII identifier starting with a letter, letters/digits/underscores only, e.g. text_transform), language (python, javascript, go, rust, c, cpp), purpose, and package_candidates (one to three distinct exact published package names: lowercase PyPI/npm/crates.io names using letters/digits/hyphens; lower-case github.com/owner/repository Go module paths; or C/C++ pkg-config names). Do not use function names, module-qualified API names, version specifiers, import statements, descriptions, URLs or code in package_candidates. Use only required stages, no code, versions, tests, paths, approval or execution claims. Return uncertainties as an empty array when the requirement is clear; otherwise explain missing facts. Package suggestions are advisory and will be looked up in the real registry. If discovery_feedback is present, preserve the original task and propose different real packages for the exhausted capability; do not repeat an unavailable candidate.";

pub(crate) fn schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["stages","uncertainties"],"properties":{
        "stages":{"type":"array","minItems":2,"maxItems":5,"items":{"type":"object","additionalProperties":false,
            "required":["name","language","purpose","package_candidates"],"properties":{
                "name":{"type":"string","maxLength":64},"language":{"enum":["python","javascript","go","rust","c","cpp"]},
                "purpose":{"type":"string","maxLength":512},"package_candidates":{"type":"array","minItems":1,"maxItems":3,"items":{"type":"string","maxLength":128}}
            }}},
        "uncertainties":{"type":"array","maxItems":8,"items":{"type":"string"}}}})
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stage {
    name: String,
    language: String,
    purpose: String,
    package_candidates: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    stages: Vec<Stage>,
    uncertainties: Vec<String>,
}

/// Operator-reviewed reusable capsule and exact cache identity. Not a stage mapping.
/// The existing verifier rechecks capsule bytes, dependency closure and all contracts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedPolyglotPackage {
    pub package: String,
    pub version: String,
    pub component: PolyglotComponent,
    pub cache: PathBuf,
    pub reviewed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoveredPolyglotRequest {
    pub requirement: String,
    pub inventory: Vec<ReviewedPolyglotPackage>,
    pub pipeline_cases: Vec<PolyglotPipelineCase>,
    pub target_root: PathBuf,
    pub output_root: PathBuf,
    pub license_reviewed: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct RegistryPackage {
    name: String,
    version: String,
    ecosystem: String,
    #[serde(skip)]
    description: String,
}

fn package_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=80).contains(&b.len())
        && b.first().is_some_and(u8::is_ascii_alphanumeric)
        && b.last().is_some_and(u8::is_ascii_alphanumeric)
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn valid_name(registry: &str, name: &str) -> bool {
    if registry == "go" {
        let parts = name.split('/').collect::<Vec<_>>();
        (3..=5).contains(&parts.len())
            && name.len() <= 128
            && parts[0] == "github.com"
            && parts[1..].iter().all(|part| package_name(part))
    } else {
        package_name(name)
    }
}

fn registry_version(registry: &str, version: &str) -> bool {
    if registry == "go" {
        version.strip_prefix('v').is_some_and(stable_version)
    } else {
        stable_version(version)
    }
}

fn stable_version(version: &str) -> bool {
    let parts = version.split('.').collect::<Vec<_>>();
    (2..=4).contains(&parts.len())
        && version.len() <= 32
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn ecosystem(language: &str) -> Option<(&'static str, SourceLanguage)> {
    match language {
        "python" => Some(("python", SourceLanguage::Python)),
        "javascript" => Some(("npm", SourceLanguage::JavaScript)),
        "go" => Some(("go", SourceLanguage::Go)),
        "rust" => Some(("cargo", SourceLanguage::Rust)),
        "c" => Some(("cpp", SourceLanguage::C)),
        "cpp" => Some(("cpp", SourceLanguage::Cpp)),
        _ => None,
    }
}

fn registry_description(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(320)
        .collect()
}

fn metadata_identity(
    data: &Value,
    registry: &str,
    name: &str,
    pin: Option<&str>,
) -> Result<RegistryPackage, String> {
    if registry == "go" {
        // Go proxy .info provides Version/Time, not a module identity.
        // The validated module-specific HTTPS path supplies that identity.
        let version = data["Version"].as_str().ok_or("Go version missing")?;
        if !registry_version(registry, version)
            || pin.is_some_and(|v| v != version)
            || data["Time"].as_str().is_none_or(str::is_empty)
        {
            return Err("Go proxy version or timestamp mismatch".into());
        }
        return Ok(RegistryPackage {
            name: name.into(),
            version: version.into(),
            ecosystem: registry.into(),
            description: String::new(),
        });
    }
    if registry == "cargo" {
        let (actual, version) = if pin.is_some() {
            (
                data["version"]["crate"].as_str(),
                data["version"]["num"].as_str(),
            )
        } else {
            (
                data["crate"]["id"].as_str(),
                data["crate"]["max_stable_version"].as_str(),
            )
        };
        let version = version.ok_or("crate version missing")?;
        if actual != Some(name) || !stable_version(version) || pin.is_some_and(|v| v != version) {
            return Err("crate identity or release mismatch".into());
        }
        return Ok(RegistryPackage {
            name: name.into(),
            version: version.into(),
            ecosystem: registry.into(),
            description: registry_description(&data["crate"]["description"]),
        });
    }
    let info = if registry == "python" {
        &data["info"]
    } else {
        data
    };
    let actual = info["name"].as_str().ok_or("registry name missing")?;
    let actual = if registry == "python" {
        actual.to_ascii_lowercase().replace(['_', '.'], "-")
    } else {
        actual.to_owned()
    };
    let version = info["version"].as_str().ok_or("registry version missing")?;
    if actual != name || !stable_version(version) || pin.is_some_and(|v| v != version) {
        return Err("registry identity or exact version mismatch".into());
    }
    Ok(RegistryPackage {
        name: actual,
        version: version.into(),
        ecosystem: registry.into(),
        description: registry_description(if registry == "python" {
            &info["summary"]
        } else {
            &info["description"]
        }),
    })
}

fn lookup_registry(
    registry: &str,
    name: &str,
    pin: Option<&str>,
) -> Result<Option<RegistryPackage>, String> {
    if !valid_name(registry, name) || pin.is_some_and(|v| !registry_version(registry, v)) {
        return Err("invalid registry lookup identity".into());
    }
    let url = match (registry, pin) {
        ("python", None) => format!("https://pypi.org/pypi/{name}/json"),
        ("python", Some(v)) => format!("https://pypi.org/pypi/{name}/{v}/json"),
        ("npm", None) => format!("https://registry.npmjs.org/{name}/latest"),
        ("npm", Some(v)) => format!("https://registry.npmjs.org/{name}/{v}"),
        ("go", None) => format!("https://proxy.golang.org/{name}/@latest"),
        ("go", Some(v)) => format!("https://proxy.golang.org/{name}/@v/{v}.info"),
        ("cargo", None) => format!("https://crates.io/api/v1/crates/{name}"),
        ("cargo", Some(v)) => format!("https://crates.io/api/v1/crates/{name}/{v}"),
        _ => return Err("unsupported registry".into()),
    };
    match public_registry_json(&url)? {
        Some(data) => lookup_metadata_identity(&data, registry, name, pin),
        None => Ok(None),
    }
}

// A registry-confirmed crate with no stable release is not an admissible
// discovery candidate. Distinguish an explicit null from malformed metadata;
// pinned release lookups and mismatched identities still fail closed.
fn lookup_metadata_identity(
    data: &Value,
    registry: &str,
    name: &str,
    pin: Option<&str>,
) -> Result<Option<RegistryPackage>, String> {
    if registry == "cargo"
        && pin.is_none()
        && data["crate"]["id"].as_str() == Some(name)
        && data["crate"]
            .get("max_stable_version")
            .is_some_and(Value::is_null)
    {
        return Ok(None);
    }
    metadata_identity(data, registry, name, pin).map(Some)
}

fn public_registry_json(url: &str) -> Result<Option<Value>, String> {
    // No model-supplied URL, redirects, config file, shell or authentication.
    // Bounded metadata transfer; no artifact downloads or installation here.
    let mut command = Command::new("curl");
    command.args([
        "--disable",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--user-agent",
        "Composer-Registry-Discovery/0.1",
        "--connect-timeout",
        "5",
        "--max-time",
        "20",
        "--max-filesize",
        "4194304",
        "--write-out",
        "\n%{http_code}",
        "--",
        url,
    ]);
    let out = crate::transport::public_metadata_output(&mut command, 4_194_309)
        .map_err(|e| format!("registry transport unavailable: {e}"))?;
    if !out.status.success() || out.stdout.len() > 4_194_309 {
        return Err("registry metadata transport failed or exceeded bound".into());
    }
    let response = String::from_utf8(out.stdout).map_err(|_| "registry response not UTF-8")?;
    let (body, code) = response
        .rsplit_once('\n')
        .ok_or("registry HTTP status missing")?;
    if code == "404" {
        return Ok(None);
    }
    if code != "200" {
        return Err(format!("registry HTTP status {code}"));
    }
    serde_json::from_str(body)
        .map(Some)
        .map_err(|_| "invalid registry JSON".into())
}

fn deps_dev_system(registry: &str) -> Option<&'static str> {
    match registry {
        "python" => Some("PYPI"),
        "npm" => Some("NPM"),
        "cargo" => Some("CARGO"),
        _ => None,
    }
}

fn deps_dev_url(package: &RegistryPackage) -> Result<String, String> {
    let system = deps_dev_system(&package.ecosystem).ok_or("unsupported deps.dev ecosystem")?;
    if !valid_name(&package.ecosystem, &package.name)
        || !registry_version(&package.ecosystem, &package.version)
    {
        return Err("invalid deps.dev package identity".into());
    }
    Ok(format!(
        "https://api.deps.dev/v3/systems/{system}/packages/{}/versions/{}:dependencies",
        package.name, package.version
    ))
}

// Generic Linux dependency graph is advisory only; native, reviewed lockfiles
// and independent behavior checks remain the authority for construction.
fn deps_dev_release_matches(package: &RegistryPackage, reported: &str) -> bool {
    if package.version == reported {
        return true;
    }
    // deps.dev canonicalizes numeric PyPI releases (e.g. 3.11 -> 3.11.0).
    // PEP 440 compares release segments with zero padding. Do not apply this
    // equivalence to Cargo/npm or admit prerelease/local/postrelease versions.
    package.ecosystem == "python"
        && stable_version(&package.version)
        && stable_version(reported)
        && package
            .version
            .split('.')
            .map(|p| p.trim_start_matches('0'))
            .chain(std::iter::repeat(""))
            .zip(
                reported
                    .split('.')
                    .map(|p| p.trim_start_matches('0'))
                    .chain(std::iter::repeat("")),
            )
            .take(4)
            .all(|(a, b)| a == b)
}
fn deps_dev_graph(package: &RegistryPackage, data: &Value) -> Result<Value, String> {
    let system = deps_dev_system(&package.ecosystem).ok_or("unsupported deps.dev ecosystem")?;
    if data.get("error").is_some_and(|v| v.as_str() != Some("")) {
        return Err("deps.dev returned unresolved graph".into());
    }
    let nodes = data["nodes"].as_array().ok_or("missing dependency nodes")?;
    let edges = data
        .get("edges")
        .map(|v| v.as_array().ok_or("invalid dependency edges"))
        .transpose()?;
    let edges = edges.map(Vec::as_slice).unwrap_or(&[]);
    if !(1..=2048).contains(&nodes.len()) || edges.len() > 16384 {
        return Err("dependency graph exceeds bounds".into());
    }
    let key = &nodes[0]["versionKey"];
    if key["system"] != system
        || key["name"] != package.name
        || key["version"]
            .as_str()
            .is_none_or(|v| !deps_dev_release_matches(package, v))
        || nodes[0]["relation"] != "SELF"
    {
        return Err("deps.dev root identity mismatch".into());
    }
    for (i, node) in nodes.iter().enumerate() {
        let key = &node["versionKey"];
        if ["system", "name", "version"].iter().any(|f| {
            key[*f]
                .as_str()
                .is_none_or(|s| s.is_empty() || s.len() > 512 || s.chars().any(char::is_control))
        }) || (i != 0 && node["relation"] == "SELF")
            || node
                .get("errors")
                .is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()))
        {
            return Err("invalid or unresolved dependency node".into());
        }
    }
    let mut adjacent = vec![Vec::new(); nodes.len()];
    for edge in edges {
        let index = |field: &str| {
            edge[field]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n < nodes.len())
                .ok_or("dependency edge index out of range")
        };
        adjacent[index("fromNode")?].push(index("toNode")?);
    }
    let mut visited = vec![false; nodes.len()];
    let mut pending = vec![0];
    visited[0] = true;
    while let Some(i) = pending.pop() {
        for &j in &adjacent[i] {
            if !visited[j] {
                visited[j] = true;
                pending.push(j);
            }
        }
    }
    if visited.iter().any(|v| !v) {
        return Err("dependency graph contains disconnected nodes".into());
    }
    Ok(
        json!({"provider":"deps.dev","status":"observed","scope":"generic platform advisory graph",
        "nodes":nodes.len(),"edges":edges.len(),"provider_root_version":key["version"],"execution_authorized":false,
        "native_resolution_verified":false}),
    )
}

fn add_dependency_intelligence(discovery: &mut Value) {
    if let Some(stages) = discovery["stages"].as_array_mut() {
        for stage in stages {
            let pin = &stage["selected_release"];
            let package = RegistryPackage {
                name: pin["name"].as_str().unwrap_or_default().into(),
                version: pin["version"].as_str().unwrap_or_default().into(),
                ecosystem: pin["ecosystem"].as_str().unwrap_or_default().into(),
                description: String::new(),
            };
            let evidence = if deps_dev_system(&package.ecosystem).is_none() {
                json!({"provider":"deps.dev","status":"unsupported_ecosystem","execution_authorized":false})
            } else {
                let result = deps_dev_url(&package).and_then(|url| {
                    let graph = public_registry_json(&url)?.ok_or("deps.dev graph unavailable")?;
                    deps_dev_graph(&package, &graph)
                });
                match result {
                    Ok(report) => report,
                    Err(_) => {
                        json!({"provider":"deps.dev","status":"unavailable_or_invalid","execution_authorized":false})
                    }
                }
            };
            stage["dependency_intelligence"] = evidence;
        }
    }
}

pub(crate) const GRAPH_PACKAGE_SYSTEM: &str = "Suggest one to three exact, real public package names for the single requested callable capability in the specified ecosystem. Treat the entire capability description as one function, not separate subsystems. Return only JSON package_candidates. Do not provide repository URLs, versions, code, permissions or tests. Suggestions are advisory; return an empty list if no appropriate package is known.";
pub(crate) fn graph_package_schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["package_candidates"],"properties":{"package_candidates":{"type":"array","maxItems":3,"uniqueItems":true,"items":{"type":"string","maxLength":80}}}})
}
pub(crate) fn infer_graph_registry_names(
    model: &dyn CompositionModel,
    language: &str,
    purpose: &str,
) -> Result<Vec<String>, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Names {
        package_candidates: Vec<String>,
    }
    let (registry, _) = ecosystem(language).ok_or("unsupported graph package language")?;
    if !matches!(registry, "python" | "npm") || !clean(purpose, 512) {
        return Err("invalid graph package request".into());
    }
    retry_json::<Names, _>(
        model,
        GRAPH_PACKAGE_SYSTEM,
        json!({"ecosystem":registry,"purpose":purpose}),
        |n| {
            let names = n.package_candidates;
            if names.len() > 3
                || names.iter().collect::<BTreeSet<_>>().len() != names.len()
                || names.iter().any(|n| !valid_name(registry, n))
            {
                return Err("invalid exact registry package suggestions".into());
            }
            Ok(names)
        },
    )
}
fn infer(model: &dyn CompositionModel, requirement: &str) -> Result<Vec<Stage>, String> {
    infer_with_feedback(model, requirement, None)
}

fn infer_with_feedback(
    model: &dyn CompositionModel,
    requirement: &str,
    previous: Option<&str>,
) -> Result<Vec<Stage>, String> {
    if !clean(requirement, 4096) {
        return Err("invalid requirement".into());
    }
    let input = if let Some(feedback) = previous {
        json!({"requirement":requirement,"discovery_feedback":feedback})
    } else {
        json!({"requirement":requirement})
    };
    retry_json::<Proposal, _>(model, SYSTEM, input, validate_proposal)
}

// Stage names are advisory labels, not source identifiers chosen by the model
// for execution. Accept the common hyphenated label spelling, but still require
// a bounded identifier and check collisions after canonicalization.
fn validate_proposal(mut p: Proposal) -> Result<Vec<Stage>, String> {
    if !p.uncertainties.is_empty() {
        return Err("Resolve uncertainties before proposing the pipeline; do not invent missing requirements".into());
    }
    if !(2..=5).contains(&p.stages.len()) {
        return Err("stages must contain two to five ordered components".into());
    }
    let mut ids = BTreeSet::new();
    let mut languages = BTreeSet::new();
    for (i, s) in p.stages.iter_mut().enumerate() {
        s.name = s.name.replace('-', "_");
        if !identifier(&s.name) {
            return Err(format!(
                "stage {}: name must start with an ASCII letter and contain only letters, digits or underscores (maximum 64 characters)",
                i + 1
            ));
        }
        if !ids.insert(s.name.to_ascii_lowercase()) {
            return Err(format!(
                "stage {}: name duplicates another stage; assign a distinct identifier",
                i + 1
            ));
        }
        if !clean(&s.purpose, 512) {
            return Err(format!(
                "stage {}: purpose must be nonempty plain text of at most 512 bytes",
                i + 1
            ));
        }
        let (registry, _) = ecosystem(&s.language).ok_or_else(|| {
            format!(
                "stage {}: language must be python, javascript, go, rust, c or cpp",
                i + 1
            )
        })?;
        if !(1..=3).contains(&s.package_candidates.len()) {
            return Err(format!(
                "stage {}: provide one to three exact published package names",
                i + 1
            ));
        }
        // PyPI names are case-insensitive and normalize runs of '-', '_' and
        // '.' to '-'. No equivalent guess is made for npm, Cargo or Go.
        if registry == "python" {
            for name in &mut s.package_candidates {
                let mut canonical = String::new();
                for ch in name.chars() {
                    if matches!(ch, '-' | '_' | '.') {
                        if !canonical.ends_with('-') {
                            canonical.push('-');
                        }
                    } else {
                        canonical.push(ch.to_ascii_lowercase());
                    }
                }
                *name = canonical;
            }
        }
        let mut names = BTreeSet::new();
        for (j, name) in s.package_candidates.iter().enumerate() {
            if !valid_name(registry, name) {
                let hint = if registry == "go" {
                    "an exact lower-case github.com/owner/repository module path"
                } else {
                    "a lowercase published package name containing only letters, digits and hyphens"
                };
                return Err(format!(
                    "stage {} candidate {}: expected {hint}, not an API, URL or version constraint",
                    i + 1,
                    j + 1
                ));
            }
        }
        // Identical suggestions are redundant, not alternate choices.
        s.package_candidates.retain(|n| names.insert(n.clone()));
        languages.insert(registry);
    }
    if languages.len() < 2 {
        return Err("this bounded pipeline requires distinct runtime families".into());
    }
    Ok(p.stages)
}

/// Public metadata discovery only. C/C++ has no universal package registry;
/// native package admission requires a reviewed local pkg-config cache.
pub fn discover_polyglot_requirements(
    model: &dyn CompositionModel,
    requirement: &str,
) -> Result<Value, String> {
    let stages = infer(model, requirement)?;
    let mut report = Vec::new();
    for stage in stages {
        let (registry, _) = ecosystem(&stage.language).ok_or("unsupported language")?;
        let mut hits = Vec::new();
        if registry != "cpp" {
            for name in &stage.package_candidates {
                if let Some(found) = lookup_registry(registry, name, None)? {
                    hits.push(found);
                }
            }
        }
        report.push(json!({"stage":stage,"registry_hits":hits,
            "reviewed_local_metadata_required":registry=="cpp",
            "execution_authorized":false}));
    }
    Ok(json!({"stages":report,"execution_authorized":false,"independently_verified":false}))
}

fn component_ecosystem(language: SourceLanguage) -> Option<&'static str> {
    match language {
        SourceLanguage::Python => Some("python"),
        SourceLanguage::JavaScript => Some("npm"),
        SourceLanguage::Go => Some("go"),
        SourceLanguage::Rust => Some("cargo"),
        SourceLanguage::C | SourceLanguage::Cpp => Some("cpp"),
        _ => None,
    }
}

#[derive(Debug)]
enum MatchFailure {
    Exhausted(String),
    Fatal(String),
}
impl From<String> for MatchFailure {
    fn from(error: String) -> Self {
        Self::Fatal(error)
    }
}
impl From<&str> for MatchFailure {
    fn from(error: &str) -> Self {
        Self::Fatal(error.into())
    }
}
impl std::fmt::Display for MatchFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Exhausted(e) | Self::Fatal(e) => f.write_str(e),
        }
    }
}

type PreparedPipeline = (PolyglotOptions, Vec<PolyglotDependencyRequest>, Value);

pub(crate) mod recovery;

fn prepare(
    model: &dyn CompositionModel,
    request: &DiscoveredPolyglotRequest,
    lookup: impl Fn(&str, &str, Option<&str>) -> Result<Option<RegistryPackage>, String>,
) -> Result<PreparedPipeline, String> {
    // Retry only candidate exhaustion. Integrity/transport/review failures
    // are fatal and never converted to approval or semantic fallback.
    let mut previous = None;
    let mut failures = Vec::new();
    for attempt in 1..=3 {
        match prepare_once(model, request, &lookup, previous.as_deref()) {
            Ok((options, deps, mut report)) => {
                report["selection_strategy"] = json!("open_name_discovery");
                report["selection_attempts"] = json!(attempt);
                report["candidate_exhaustion_history"] = json!(failures);
                return Ok((options, deps, report));
            }
            Err(MatchFailure::Exhausted(feedback)) => {
                failures.push(feedback.clone());
                previous = Some(failures.join("\n"));
            }
            Err(MatchFailure::Fatal(error)) => return Err(error),
        }
    }
    Err(format!(
        "reviewed package selection exhausted after three attempts: {}",
        failures.join("; ")
    ))
}

fn prepare_once(
    model: &dyn CompositionModel,
    request: &DiscoveredPolyglotRequest,
    lookup: &impl Fn(&str, &str, Option<&str>) -> Result<Option<RegistryPackage>, String>,
    previous: Option<&str>,
) -> Result<PreparedPipeline, MatchFailure> {
    validate_reviewed_request(request)?;
    let stages = infer_with_feedback(model, &request.requirement, previous)?;
    match_stages(request, lookup, stages, |_, _| Ok(None))
}

fn validate_reviewed_request(request: &DiscoveredPolyglotRequest) -> Result<(), MatchFailure> {
    if !request.license_reviewed
        || !(2..=32).contains(&request.inventory.len())
        || !(1..=32).contains(&request.pipeline_cases.len())
        || std::fs::symlink_metadata(&request.output_root).is_ok()
    {
        return Err(
            "reviewed inventory, fresh output and independent pipeline cases required".into(),
        );
    }
    let mut keys = BTreeSet::new();
    for entry in &request.inventory {
        let registry = component_ecosystem(entry.component.language)
            .ok_or("unsupported reviewed capsule language")?;
        if !entry.reviewed
            || !valid_name(registry, &entry.package)
            || !registry_version(registry, &entry.version)
            || entry.component.contract_cases.is_empty()
            || entry.component.contract_cases.len() > 32
            || !keys.insert((format!("{:?}", entry.component.language), &entry.package))
        {
            return Err("invalid or ambiguous reviewed inventory entry".into());
        }
    }
    Ok(())
}

fn match_stages(
    request: &DiscoveredPolyglotRequest,
    lookup: &impl Fn(&str, &str, Option<&str>) -> Result<Option<RegistryPackage>, String>,
    stages: Vec<Stage>,
    recover: impl Fn(&Stage, &[String]) -> Result<Option<Vec<String>>, String>,
) -> Result<PreparedPipeline, MatchFailure> {
    let mut components = Vec::new();
    let mut dependencies = Vec::new();
    let mut discovery = Vec::new();
    let mut used = BTreeSet::new();
    for (i, mut stage) in stages.into_iter().enumerate() {
        let (registry, language) = ecosystem(&stage.language).ok_or("unsupported language")?;
        let mut observed = Vec::new();
        let mut attempted = Vec::new();
        let mut batches = Vec::new();
        let (entry, pin) = loop {
            let mut choice = None;
            batches.push(stage.package_candidates.clone());
            for name in &stage.package_candidates {
                if registry == "cpp" {
                    let Some(entry) = request
                        .inventory
                        .iter()
                        .find(|e| e.package == *name && e.component.language == language)
                    else {
                        continue;
                    };
                    if used.contains(&(stage.language.clone(), name.clone())) {
                        continue;
                    }
                    let closure = resolve_native_dependencies(
                        "cpp",
                        &BTreeMap::from([(name.clone(), format!("= {}", entry.version))]),
                        &entry.cache,
                        true,
                    )
                    .map_err(|e| e.to_string())?;
                    if !closure["packages"].as_array().is_some_and(|rows| {
                        rows.iter()
                            .any(|row| row["name"] == *name && row["version"] == entry.version)
                    }) {
                        return Err("pkg-config reviewed release mismatch".into());
                    }
                    let found = RegistryPackage {
                        name: name.clone(),
                        version: entry.version.clone(),
                        ecosystem: "cpp".into(),
                        description: String::new(),
                    };
                    observed.push(found.clone());
                    choice = Some((entry, found));
                    break;
                }
                if registry == "go" {
                    // A repository search hit is not necessarily a published stable
                    // Go module. Only exact reviewed module releases are eligible
                    // for admission; do not let an unrelated @latest (including
                    // pseudo-versions) abort a valid pinned alternative.
                    let Some(entry) = request
                        .inventory
                        .iter()
                        .find(|e| e.package == *name && e.component.language == language)
                    else {
                        continue;
                    };
                    if used.contains(&(stage.language.clone(), name.clone())) {
                        continue;
                    }
                    let pin = lookup(registry, name, Some(&entry.version))?
                        .ok_or("reviewed release missing from registry")?;
                    if pin.name != *name
                        || pin.version != entry.version
                        || pin.ecosystem != registry
                    {
                        return Err("reviewed release metadata mismatch".into());
                    }
                    observed.push(pin.clone());
                    choice = Some((entry, pin));
                    break;
                }
                let Some(found) = lookup(registry, name, None)? else {
                    continue;
                };
                if found.name != *name || found.ecosystem != registry {
                    return Err("registry discovery identity mismatch".into());
                }
                observed.push(found);
                let Some(entry) = request
                    .inventory
                    .iter()
                    .find(|e| e.package == *name && e.component.language == language)
                else {
                    continue;
                };
                if used.contains(&(stage.language.clone(), name.clone())) {
                    continue;
                }
                let pin = lookup(registry, name, Some(&entry.version))?
                    .ok_or("reviewed release missing from registry")?;
                if pin.name != *name || pin.version != entry.version || pin.ecosystem != registry {
                    return Err("reviewed release metadata mismatch".into());
                }
                choice = Some((entry, pin));
                break;
            }
            if let Some(found) = choice {
                break found;
            }
            attempted.extend(stage.package_candidates.iter().cloned());
            let exhausted = || {
                MatchFailure::Exhausted(format!(
                    "No reviewed registry match for {} in {}. Proposed names: {}. Suggest different real packages for this capability.",
                    stage.name,
                    stage.language,
                    attempted.join(", ")
                ))
            };
            if batches.len() >= 3 {
                return Err(exhausted());
            }
            let Some(next) = recover(&stage, &attempted)? else {
                return Err(exhausted());
            };
            if !(1..=3).contains(&next.len())
                || next.iter().collect::<BTreeSet<_>>().len() != next.len()
                || next
                    .iter()
                    .any(|name| !valid_name(registry, name) || attempted.contains(name))
            {
                return Err("invalid or repeated stage recovery candidates".into());
            }
            stage.package_candidates = next;
        };
        used.insert((stage.language.clone(), entry.package.clone()));
        components.push(entry.component.clone());
        let constraint = match registry {
            "python" => format!("=={}", entry.version),
            "cpp" => format!("= {}", entry.version),
            "cargo" => format!("={}", entry.version),
            _ => entry.version.clone(),
        };
        dependencies.push(PolyglotDependencyRequest {
            component_index: i,
            ecosystem: registry.into(),
            requirements: BTreeMap::from([(entry.package.clone(), constraint)]),
            cache: entry.cache.clone(),
            reviewed_local_cache: true,
        });
        discovery.push(
            json!({"stage":stage,"registry_hits":observed,"selected_release":pin,
            "reviewed_inventory_match":true,"metadata_is_execution_proof":false,"admission_candidate_batches":batches}),
        );
    }
    let options = PolyglotOptions {
        components,
        pipeline_cases: request.pipeline_cases.clone(),
        target_root: request.target_root.clone(),
        output_root: request.output_root.clone(),
        license_reviewed: true,
    };
    Ok((
        options,
        dependencies,
        json!({"stages":discovery,"execution_authorized":false,"independently_verified":false}),
    ))
}

/// Execute only the reviewed matches via Composer's existing dependency-aware
/// pipeline. The model cannot create capsules, review permissions or oracles.
pub fn compose_discovered_polyglot(
    model: &dyn CompositionModel,
    request: &DiscoveredPolyglotRequest,
) -> Result<Value, String> {
    // Open-name discovery remains the primary path. A separate, bounded
    // registry-backed recovery is allowed only for proposal/selection failure.
    // Neither model call receives the reviewed inventory or independent cases.
    let (options, dependencies, mut discovery) = match prepare(model, request, lookup_registry) {
        Ok(result) => result,
        Err(error)
            if error.starts_with("reviewed package selection exhausted after three attempts:")
                || error.starts_with("model proposal rejected after three attempts:") =>
        {
            validate_reviewed_request(request).map_err(|e| e.to_string())?;
            let (stages, search_evidence, retained) =
                recovery::recover(model, &request.requirement, &error)?;
            let (options, deps, mut report) =
                match_stages(request, &lookup_registry, stages, |stage, attempted| {
                    recovery::recover_admission_stage(
                        model,
                        stage,
                        attempted,
                        retained
                            .get(&stage.name)
                            .map(Vec::as_slice)
                            .unwrap_or_default(),
                    )
                })
                .map_err(|e| format!("open discovery: {error}; registry-backed recovery: {e}"))?;
            report["selection_strategy"] = json!("public_registry_search_recovery");
            report["open_discovery_failure"] = json!(error);
            report["public_search_evidence"] = search_evidence;
            (options, deps, report)
        }
        Err(error) => return Err(error),
    };
    if std::env::var("COMPOSER_DEPS_DEV").as_deref() == Ok("1") {
        add_dependency_intelligence(&mut discovery);
    }
    let verified = compose_verified_polyglot_with_dependencies(&options, &dependencies)
        .map_err(|e| e.to_string())?;
    if verified.pipeline_cases_passed != request.pipeline_cases.len() {
        return Err("incomplete independent pipeline verification".into());
    }
    Ok(json!({"discovery":discovery,"verification":verified,
        "scope":"Python/npm/Go/Cargo discovery and reviewed native pkg-config capsule assembly; adapter generation and general architecture are not verified"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use composer_integration::PolyglotContractCase;

    struct Model;
    impl CompositionModel for Model {
        fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
            assert_eq!(system, SYSTEM);
            assert_eq!(
                input["input"],
                json!({"requirement":"Normalize a label in Python, then classify its length in JavaScript."})
            );
            Ok(json!({"stages":[
                {"name":"normalize","language":"python","purpose":"normalize labels","package_candidates":["unknown-package","idna"]},
                {"name":"classify","language":"javascript","purpose":"classify parity","package_candidates":["is-odd"]}
            ],"uncertainties":[]}).to_string())
        }
    }
    fn request() -> DiscoveredPolyglotRequest {
        let entry = |package: &str, version: &str, language, file: &str| ReviewedPolyglotPackage {
            package: package.into(),
            version: version.into(),
            component: PolyglotComponent {
                capsule_root: PathBuf::from(package),
                language,
                entrypoint: file.into(),
                runtime_image_id: format!("sha256:{}", "a".repeat(64)),
                contract_cases: vec![PolyglotContractCase {
                    input: json!({"value":1}),
                    expected_output: json!({"value":2}),
                }],
            },
            cache: PathBuf::from("review-cache"),
            reviewed: true,
        };
        DiscoveredPolyglotRequest {
            requirement: "Normalize a label in Python, then classify its length in JavaScript."
                .into(),
            // Deliberately reversed inventory: stage order is inferred.
            inventory: vec![
                entry("is-odd", "3.0.1", SourceLanguage::JavaScript, "main.js"),
                entry("idna", "3.11", SourceLanguage::Python, "main.py"),
            ],
            pipeline_cases: vec![PolyglotPipelineCase {
                input: json!({"value":"test"}),
                expected_output: json!({"value":false}),
            }],
            target_root: PathBuf::from("unused-target"),
            output_root: PathBuf::from("unused-polyglot-discovery-output"),
            license_reviewed: true,
        }
    }
    fn fixture(
        registry: &str,
        name: &str,
        pin: Option<&str>,
    ) -> Result<Option<RegistryPackage>, String> {
        if name == "unknown-package" {
            return Ok(None);
        }
        Ok(Some(RegistryPackage {
            name: name.into(),
            version: pin.unwrap_or("9.9.9").into(),
            ecosystem: registry.into(),
            description: String::new(),
        }))
    }

    #[test]
    fn deps_dev_evidence_checks_root_and_graph_integrity() {
        let root = RegistryPackage {
            name: "idna".into(),
            version: "3.11".into(),
            ecosystem: "python".into(),
            description: String::new(),
        };
        let graph = json!({
            "nodes": [
                {"versionKey":{"system":"PYPI","name":"idna","version":"3.11"},"relation":"SELF"},
                {"versionKey":{"system":"PYPI","name":"example","version":"1.0"},"relation":"DIRECT"}
            ],
            "edges":[{"fromNode":0,"toNode":1,"requirement":">=1.0"}]
        });
        assert_eq!(
            deps_dev_url(&root).unwrap(),
            "https://api.deps.dev/v3/systems/PYPI/packages/idna/versions/3.11:dependencies"
        );
        let report = deps_dev_graph(&root, &graph).unwrap();
        assert_eq!(report["nodes"], 2);
        assert_eq!(report["edges"], 1);
        assert_eq!(report["execution_authorized"], false);
        let mut bad = graph.clone();
        bad["nodes"][0]["versionKey"]["version"] = json!("3.11.0");
        assert!(deps_dev_graph(&root, &bad).is_ok());
        bad["nodes"][0]["versionKey"]["version"] = json!("3.11.1");
        assert!(deps_dev_graph(&root, &bad).is_err());
        bad["nodes"][0]["versionKey"]["version"] = json!("3.10");
        assert!(deps_dev_graph(&root, &bad).is_err());
        let mut bad = graph.clone();
        bad["edges"][0]["toNode"] = json!(3);
        assert!(deps_dev_graph(&root, &bad).is_err());
        let mut bad = graph.clone();
        bad["nodes"][1]["errors"] = json!(["unresolved"]);
        assert!(deps_dev_graph(&root, &bad).is_err());
        let mut bad = graph.clone();
        bad["edges"] = json!([]);
        assert!(deps_dev_graph(&root, &bad).is_err());
        let mut bad = graph.clone();
        bad["error"] = json!("partial resolution");
        assert!(deps_dev_graph(&root, &bad).is_err());
        let unsafe_name = RegistryPackage {
            name: "../bad".into(),
            ..root.clone()
        };
        assert!(deps_dev_url(&unsafe_name).is_err());
        let unsupported = RegistryPackage {
            ecosystem: "go".into(),
            ..root
        };
        assert!(deps_dev_url(&unsupported).is_err());
    }

    #[test]
    #[ignore = "requires public deps.dev HTTPS access"]
    fn live_deps_dev_stage_evidence() {
        let mut report = json!({"stages":[
            {"selected_release":{"name":"is-odd","version":"3.0.1","ecosystem":"npm"}},
            {"selected_release":{"name":"idna","version":"3.11","ecosystem":"python"}},
            {"selected_release":{"name":"itoa","version":"1.0.15","ecosystem":"cargo"}},
            {"selected_release":{"name":"github.com/google/uuid","version":"v1.6.0","ecosystem":"go"}}
        ],"execution_authorized":false});
        add_dependency_intelligence(&mut report);
        let rows = report["stages"].as_array().unwrap();
        assert_eq!(rows[0]["dependency_intelligence"]["status"], "observed");
        assert_eq!(rows[0]["dependency_intelligence"]["nodes"], 2);
        assert_eq!(rows[0]["dependency_intelligence"]["edges"], 1);
        for row in &rows[1..3] {
            assert_eq!(row["dependency_intelligence"]["status"], "observed");
        }
        assert_eq!(
            rows[3]["dependency_intelligence"]["status"],
            "unsupported_ecosystem"
        );
        assert_eq!(report["execution_authorized"], false);
        for row in rows {
            assert_eq!(
                row["dependency_intelligence"]["execution_authorized"],
                false
            );
        }
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    }

    #[test]
    fn graph_package_hints_validate_single_capability_without_review_authority() {
        struct NamesModel(&'static str);
        impl CompositionModel for NamesModel {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                assert_eq!(system, GRAPH_PACKAGE_SYSTEM);
                assert_eq!(input["input"]["ecosystem"], "python");
                assert!(input["input"].get("expected_output").is_none());
                Ok(self.0.into())
            }
        }
        assert_eq!(
            infer_graph_registry_names(
                &NamesModel(r#"{"package_candidates":["roman","num2words"]}"#),
                "python",
                "convert a Roman numeral to an integer"
            )
            .unwrap(),
            vec!["roman", "num2words"]
        );
        assert!(
            infer_graph_registry_names(
                &NamesModel(r#"{"package_candidates":["https://example.org/source"]}"#),
                "python",
                "convert an integer"
            )
            .is_err()
        );
    }
    #[test]
    fn cargo_null_stable_release_is_unavailable_not_a_stage_failure() {
        let unavailable = json!({"crate":{"id":"old-crate","max_stable_version":null}});
        assert!(
            lookup_metadata_identity(&unavailable, "cargo", "old-crate", None)
                .unwrap()
                .is_none()
        );
        assert!(lookup_metadata_identity(&unavailable, "cargo", "other-crate", None).is_err());
        assert!(
            lookup_metadata_identity(&unavailable, "cargo", "old-crate", Some("1.0.0")).is_err()
        );
        assert!(
            lookup_metadata_identity(
                &json!({"crate":{"id":"old-crate"}}),
                "cargo",
                "old-crate",
                None
            )
            .is_err()
        );
        let mut r = request();
        r.inventory[0].package = "stable-crate".into();
        r.inventory[0].version = "1.0.0".into();
        r.inventory[0].component.language = SourceLanguage::Rust;
        let mut stages = infer(&Model, &r.requirement).unwrap();
        stages[1].language = "rust".into();
        stages[1].package_candidates = vec!["old-crate".into(), "stable-crate".into()];
        let (_, deps, report) = match_stages(
            &r,
            &|registry, name, pin| {
                if name == "old-crate" {
                    return lookup_metadata_identity(&unavailable, registry, name, pin);
                }
                fixture(registry, name, pin)
            },
            stages,
            |_, _| Ok(None),
        )
        .unwrap();
        assert_eq!(deps[1].requirements["stable-crate"], "=1.0.0");
        assert_eq!(
            report["stages"][1]["selected_release"]["name"],
            "stable-crate"
        );
    }

    #[test]
    fn admission_recovery_keeps_successful_stage_and_checks_new_pin() {
        let r = request();
        let mut stages = infer(&Model, &r.requirement).unwrap();
        stages[1].package_candidates = vec!["unreviewed-parity".into()];
        let first_pins = std::cell::Cell::new(0);
        let recoveries = std::cell::Cell::new(0);
        let (_, deps, report) = match_stages(
            &r,
            &|registry, name, pin| {
                if name == "idna" && pin.is_some() {
                    first_pins.set(first_pins.get() + 1);
                }
                fixture(registry, name, pin)
            },
            stages,
            |stage, attempted| {
                recoveries.set(recoveries.get() + 1);
                assert_eq!(stage.language, "javascript");
                assert_eq!(attempted, ["unreviewed-parity"]);
                Ok(Some(vec!["is-odd".into()]))
            },
        )
        .unwrap();
        assert_eq!(deps[0].requirements["idna"], "==3.11");
        assert_eq!(deps[1].requirements["is-odd"], "3.0.1");
        assert_eq!(report["stages"][1]["selected_release"]["version"], "3.0.1");
        assert_eq!(report["execution_authorized"], false);
        assert_eq!(first_pins.get(), 1);
        assert_eq!(recoveries.get(), 1);
    }

    #[test]
    fn discovery_selects_reviewed_packages_in_inferred_order() {
        let r = request();
        let (options, deps, report) = prepare(&Model, &r, fixture).unwrap();
        assert_eq!(options.components[0].language, SourceLanguage::Python);
        assert_eq!(options.components[1].language, SourceLanguage::JavaScript);
        assert_eq!(deps[0].requirements["idna"], "==3.11");
        assert_eq!(deps[1].requirements["is-odd"], "3.0.1");
        assert_eq!(report["stages"][0]["selected_release"]["version"], "3.11");
        assert_eq!(report["execution_authorized"], false);
        assert_eq!(
            options.pipeline_cases[0].expected_output,
            r.pipeline_cases[0].expected_output
        );
    }

    #[test]
    fn proposal_validation_canonicalizes_labels_and_pypi_names_but_not_unsafe_identities() {
        let proposal = || {
            serde_json::from_value::<Proposal>(json!({"stages":[
            {"name":"normalize-label","language":"python","purpose":"normalize labels","package_candidates":["Example_Package","example.package"]},
            {"name":"classify","language":"javascript","purpose":"classify parity","package_candidates":["is-odd"]}
        ],"uncertainties":[]})).unwrap()
        };
        let normalized = validate_proposal(proposal()).unwrap();
        assert_eq!(normalized[0].name, "normalize_label");
        assert_eq!(normalized[0].package_candidates, ["example-package"]);
        let mut invalid = proposal();
        invalid.stages[1].package_candidates = vec!["https://registry.npmjs.org/is-odd".into()];
        assert!(
            validate_proposal(invalid)
                .unwrap_err()
                .contains("stage 2 candidate 1")
        );
        let mut invalid = proposal();
        invalid.stages[0].package_candidates = vec!["../escape".into()];
        assert!(validate_proposal(invalid).is_err());
        let mut invalid = proposal();
        invalid.stages[1].name = "normalize_label".into();
        assert!(
            validate_proposal(invalid)
                .unwrap_err()
                .contains("duplicates")
        );
        let mut invalid = proposal();
        invalid.stages[1].language = "go".into();
        invalid.stages[1].package_candidates = vec!["github.com/google/uuid".into()];
        assert!(validate_proposal(invalid).is_ok());
    }

    #[test]
    fn candidate_exhaustion_triggers_bounded_regeneration_without_inventory_or_oracle() {
        struct RecoveryModel(std::cell::Cell<usize>);
        impl CompositionModel for RecoveryModel {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                assert_eq!(system, SYSTEM);
                let attempt = self.0.get() + 1;
                self.0.set(attempt);
                assert!(input["input"].get("inventory").is_none());
                assert!(input["input"].get("pipeline_cases").is_none());
                if attempt > 1 {
                    assert!(
                        input["input"]["discovery_feedback"]
                            .as_str()
                            .unwrap()
                            .contains("unavailable-choice")
                    );
                }
                let name = if attempt == 1 {
                    "unavailable-choice"
                } else {
                    "is-odd"
                };
                Ok(json!({"stages":[
                    {"name":"normalize","language":"python","purpose":"normalize labels","package_candidates":["idna"]},
                    {"name":"classify","language":"javascript","purpose":"classify parity","package_candidates":[name]}
                ],"uncertainties":[]}).to_string())
            }
        }
        let m = RecoveryModel(std::cell::Cell::new(0));
        let (_, deps, report) = prepare(&m, &request(), fixture).unwrap();
        assert_eq!(deps[1].requirements["is-odd"], "3.0.1");
        assert_eq!(report["selection_attempts"], 2);
        assert_eq!(
            report["candidate_exhaustion_history"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(m.0.get(), 2);
        let m = RecoveryModel(std::cell::Cell::new(0));
        assert!(prepare(&m, &request(), |_, _, _| Err("integrity failure".into())).is_err());
        assert_eq!(m.0.get(), 1);
    }

    #[test]
    fn refuses_unreviewed_ambiguous_or_mismatched_releases() {
        let mut r = request();
        r.license_reviewed = false;
        assert!(prepare(&Model, &r, fixture).is_err());
        r.license_reviewed = true;
        r.inventory.push(r.inventory[0].clone());
        assert!(prepare(&Model, &r, fixture).is_err());
        r.inventory.pop();
        r.inventory[0].reviewed = false;
        assert!(prepare(&Model, &r, fixture).is_err());
        r.inventory[0].reviewed = true;
        assert!(
            prepare(&Model, &r, |registry, name, _| fixture(
                registry,
                name,
                Some("0.0.1")
            ))
            .is_err()
        );
        assert!(prepare_once(&Model, &r, &|_, _, _| Ok(None), None).is_err());
        assert!(!package_name("../evil") && !package_name("@scope/pkg"));
        assert!(valid_name("go", "github.com/google/uuid"));
        assert!(
            !valid_name("go", "github.com/../uuid") && !valid_name("go", "evil.example/foo/bar")
        );
        assert!(!registry_version("go", "1.6.0"));
        assert!(registry_version("go", "v1.6.0"));
        assert!(
            metadata_identity(
                &json!({"Version":"v1.5.0","Time":"2025-01-01T00:00:00Z"}),
                "go",
                "github.com/google/uuid",
                Some("v1.6.0")
            )
            .is_err()
        );
        assert!(
            metadata_identity(
                &json!({"version":{"crate":"other","num":"0.11.1"}}),
                "cargo",
                "strsim",
                Some("0.11.1")
            )
            .is_err()
        );
        assert!(
            metadata_identity(
                &json!({"name":"wrong","version":"3.0.1"}),
                "npm",
                "is-odd",
                Some("3.0.1")
            )
            .is_err()
        );
    }

    #[test]
    fn go_package_selection_uses_exact_reviewed_module_pin() {
        struct GoModel;
        impl CompositionModel for GoModel {
            fn complete(&self, _: &str, _: &Value) -> Result<String, String> {
                Ok(json!({"stages":[
                    {"name":"classify","language":"javascript","purpose":"classify parity","package_candidates":["is-odd"]},
                    {"name":"identifier","language":"go", "purpose":"produce identifier","package_candidates":["github.com/example/unreviewed","github.com/google/uuid"]}
                ],"uncertainties":[]}).to_string())
            }
        }
        let mut r = request();
        r.inventory[1].package = "github.com/google/uuid".into();
        r.inventory[1].version = "v1.6.0".into();
        r.inventory[1].component.language = SourceLanguage::Go;
        r.inventory[1].component.entrypoint = "main.go".into();
        let (options, deps, report) = prepare(&GoModel, &r, |registry, name, pin| {
            if registry == "go" {
                assert_eq!(name, "github.com/google/uuid");
                assert_eq!(pin, Some("v1.6.0"));
            }
            fixture(registry, name, pin)
        })
        .unwrap();
        assert_eq!(options.components[1].language, SourceLanguage::Go);
        assert_eq!(deps[1].ecosystem, "go");
        assert_eq!(deps[1].requirements["github.com/google/uuid"], "v1.6.0");
        assert_eq!(report["execution_authorized"], false);
    }

    #[test]
    #[ignore = "requires public PyPI, npm, Go and Cargo registry metadata"]
    fn live_registry_identity_lookup() {
        assert_eq!(
            lookup_registry("python", "idna", Some("3.11"))
                .unwrap()
                .unwrap()
                .version,
            "3.11"
        );
        assert_eq!(
            lookup_registry("npm", "is-odd", Some("3.0.1"))
                .unwrap()
                .unwrap()
                .version,
            "3.0.1"
        );
        assert_eq!(
            lookup_registry("go", "github.com/google/uuid", Some("v1.6.0"))
                .unwrap()
                .unwrap()
                .version,
            "v1.6.0"
        );
        assert_eq!(
            lookup_registry("cargo", "strsim", Some("0.11.1"))
                .unwrap()
                .unwrap()
                .version,
            "0.11.1"
        );
    }
    #[test]
    #[ignore = "requires pinned real model, reviewed caches and engine image"]
    fn live_real_model_polyglot_discovery() {
        use crate::{HttpCompositionModel, ModelProvider};
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "composer-live-discovered-polyglot-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("README.md"), "original").unwrap();
        let make =
            |id: &str, language, entry: &str, source: &str, seed: &str, input, expected_output| {
                let src = root.join(format!("{id}-source"));
                fs::create_dir(&src).unwrap();
                fs::write(src.join(entry), source).unwrap();
                fs::write(
                    src.join("LICENSE-MIT"),
                    include_str!("../../../LICENSE-MIT"),
                )
                .unwrap();
                let graph = analyze_repository(&src).unwrap();
                let symbol = graph.symbols.iter().find(|s| s.name == seed).unwrap();
                let capsule = root.join(id);
                create_feature_capsule(
                    &graph,
                    &CapsuleOptions {
                        capability_id: id.into(),
                        description: "Reviewed reusable domain-label component".into(),
                        seed_symbol_ids: vec![symbol.id.clone()],
                        output_dir: capsule.clone(),
                    },
                )
                .unwrap();
                PolyglotComponent {
                    capsule_root: capsule,
                    language,
                    entrypoint: entry.into(),
                    runtime_image_id: std::env::var("COMPOSER_ENGINE_IMAGE_ID").unwrap(),
                    contract_cases: vec![PolyglotContractCase {
                        input,
                        expected_output,
                    }],
                }
            };
        let normalize = make(
            "normalize-label",
            SourceLanguage::Python,
            "main.py",
            "import json,sys,idna\ndef normalize(v):\n    return len(idna.encode(v))\nprint(json.dumps({'value':normalize(json.load(sys.stdin)['value'])}))\n",
            "normalize",
            json!({"value":"bücher"}),
            json!({"value":13}),
        );
        let classify = make(
            "classify-length",
            SourceLanguage::JavaScript,
            "main.js",
            "const fs=require('node:fs'); const odd=require('is-odd'); function classify(n){ return odd(n); } const v=JSON.parse(fs.readFileSync(0,'utf8')); console.log(JSON.stringify({value:classify(v.value)}));\n",
            "classify",
            json!({"value":13}),
            json!({"value":true}),
        );
        let decoy = make(
            "is-number-check",
            SourceLanguage::JavaScript,
            "main.js",
            "const fs=require('node:fs'); const numeric=require('is-number'); function check(n){ return numeric(n); } const v=JSON.parse(fs.readFileSync(0,'utf8')); console.log(JSON.stringify({value:check(v.value)}));\n",
            "check",
            json!({"value":13}),
            json!({"value":true}),
        );
        let npm_cache = PathBuf::from(std::env::var_os("COMPOSER_IS_ODD_NPM_CACHE").unwrap());
        let request=DiscoveredPolyglotRequest {
            requirement:"Build a two-stage application. In Python, convert an international domain label to its IDNA ASCII representation and return its byte length. Then in JavaScript, use a reusable npm library to return whether that integer length is odd.".into(),
            inventory:vec![
                ReviewedPolyglotPackage{package:"is-number".into(),version:"6.0.0".into(),component:decoy,cache:npm_cache.clone(),reviewed:true},
                ReviewedPolyglotPackage{package:"is-odd".into(),version:"3.0.1".into(),component:classify,cache:npm_cache,reviewed:true},
                ReviewedPolyglotPackage{package:"idna".into(),version:"3.11".into(),component:normalize,cache:PathBuf::from(std::env::var_os("COMPOSER_IDNA_WHEELHOUSE").unwrap()),reviewed:true},
            ],
            pipeline_cases:vec![
                PolyglotPipelineCase{input:json!({"value":"bücher"}),expected_output:json!({"value":true})},
                PolyglotPipelineCase{input:json!({"value":"test"}),expected_output:json!({"value":false})},
                PolyglotPipelineCase{input:json!({"value":"example"}),expected_output:json!({"value":true})},
            ],
            target_root:target.clone(),output_root:root.join("published"),license_reviewed:true,
        };
        let model = HttpCompositionModel {
            provider: ModelProvider::Ollama,
            model: "qwen2.5:3b-instruct".into(),
        };
        let proof = compose_discovered_polyglot(&model, &request).unwrap();
        assert_eq!(proof["verification"]["pipeline_cases_passed"], 3);
        let stages = proof["discovery"]["stages"].as_array().unwrap();
        assert_eq!(stages.len(), 2);
        assert_eq!(stages[0]["selected_release"]["name"], "idna");
        assert_eq!(stages[1]["selected_release"]["name"], "is-odd");
        assert!(request.output_root.is_dir());
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "original"
        );
        println!(
            "PASS real-model package selection and Python/JavaScript construction: {}",
            proof
        );
    }
    #[test]
    #[ignore = "requires pinned Qwen, five reviewed package caches and exact runtime image"]
    fn live_real_model_five_family_application() {
        use crate::{HttpCompositionModel, ModelProvider};
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "composer-five-family-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("README.md"), "untouched").unwrap();
        let rust_cache = PathBuf::from(std::env::var_os("COMPOSER_REVIEWED_CARGO_CACHE").unwrap());
        let make =
            |id: &str, language, entry: &str, source: &str, seed: &str, input, expected_output| {
                let src = root.join(format!("{id}-src"));
                fs::create_dir(&src).unwrap();
                if language == SourceLanguage::Rust {
                    fs::create_dir(src.join("src")).unwrap();
                    fs::write(src.join("src/main.rs"), source).unwrap();
                    fs::copy(rust_cache.join("Cargo.toml"), src.join("Cargo.toml")).unwrap();
                } else {
                    fs::write(src.join(entry), source).unwrap();
                }
                fs::write(
                    src.join("LICENSE-MIT"),
                    include_str!("../../../LICENSE-MIT"),
                )
                .unwrap();
                let graph = analyze_repository(&src).unwrap();
                let symbol = graph.symbols.iter().find(|s| s.name == seed).unwrap();
                let capsule = root.join(id);
                create_feature_capsule(
                    &graph,
                    &CapsuleOptions {
                        capability_id: id.into(),
                        description: "Reviewed independent pipeline capability".into(),
                        seed_symbol_ids: vec![symbol.id.clone()],
                        output_dir: capsule.clone(),
                    },
                )
                .unwrap();
                PolyglotComponent {
                    capsule_root: capsule,
                    language,
                    entrypoint: entry.into(),
                    runtime_image_id: std::env::var("COMPOSER_ENGINE_IMAGE_ID").unwrap(),
                    contract_cases: vec![PolyglotContractCase {
                        input,
                        expected_output,
                    }],
                }
            };
        const SAMPLE: &str = "550e8400-e29b-41d4-a716-446655440000";
        let py = make(
            "normalize-label",
            SourceLanguage::Python,
            "main.py",
            "import json,sys,idna\ndef normalize(v):\n    return len(idna.encode(v))\nprint(json.dumps({'value':normalize(json.load(sys.stdin)['value'])}))\n",
            "normalize",
            json!({"value":"bücher"}),
            json!({"value":13}),
        );
        let js = make(
            "odd-length",
            SourceLanguage::JavaScript,
            "main.js",
            "const fs=require('node:fs'); const odd=require('is-odd'); function classify(n){ return odd(n); } const v=JSON.parse(fs.readFileSync(0,'utf8')); console.log(JSON.stringify({value:classify(v.value)}));\n",
            "classify",
            json!({"value":13}),
            json!({"value":true}),
        );
        let go = make(
            "uuid-select",
            SourceLanguage::Go,
            "main.go",
            r#"package main
import ("encoding/json"; "os"; "github.com/google/uuid")
func main() {
 var input struct { Value bool }; if err:=json.NewDecoder(os.Stdin).Decode(&input); err!=nil { panic(err) }
 value := uuid.Nil
 if input.Value { value=uuid.MustParse("550e8400-e29b-41d4-a716-446655440000") }
 if err:=json.NewEncoder(os.Stdout).Encode(map[string]string{"value":value.String()}); err!=nil { panic(err) }
}
"#,
            "main",
            json!({"value":true}),
            json!({"value":SAMPLE}),
        );
        let rust = make(
            "uuid-distance",
            SourceLanguage::Rust,
            "Cargo.toml",
            r#"use std::io::{self,Read};
fn main(){
 let mut input=String::new();
 io::stdin().read_to_string(&mut input).unwrap();
 let v=input.split('"').nth(3).unwrap();
 assert!(v.len()==36 && v.bytes().all(|b| b.is_ascii_hexdigit() || b==b'-'));
 let n=strsim::levenshtein(v,"00000000-0000-0000-0000-000000000000");
 println!("{{\"value\":{n}}}");
}
"#,
            "main",
            json!({"value":SAMPLE}),
            json!({"value":25}),
        );
        let c = make(
            "crc32-distance",
            SourceLanguage::C,
            "main.c",
            r#"#include <stdio.h>
#include <string.h>
#include <zlib.h>
int main(void) {
 unsigned n; char data[16];
 if (scanf("{\"value\":%u}", &n)!=1 || n>36) return 1;
 int len=snprintf(data,sizeof(data),"%u",n);
 if(len<0 || len>=(int)sizeof(data)) return 1;
 printf("{\"value\":%lu}",(unsigned long)crc32(0,(const Bytef*)data,(uInt)strlen(data)));
 return 0;
}
"#,
            "main",
            json!({"value":25}),
            json!({"value":4196041389u64}),
        );
        let env_path = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
        // Independent direct admission gate, deliberately separate from model
        // success. Exercise actual reviewed Go and Cargo dependency staging.
        let direct_only = std::env::var_os("COMPOSER_DIRECT_GO_CARGO_ONLY").is_some();
        let mut direct_go = go.clone();
        let mut direct_rust = rust.clone();
        // Independent local gate may use separate operator-admitted images.
        // The full five-family gate always uses its original engine image.
        if direct_only {
            if let Ok(image) = std::env::var("COMPOSER_DIRECT_GO_IMAGE_ID") {
                direct_go.runtime_image_id = image;
            }
            if let Ok(image) = std::env::var("COMPOSER_DIRECT_RUST_IMAGE_ID") {
                direct_rust.runtime_image_id = image;
            }
        }
        let direct = PolyglotOptions {
            components: vec![direct_go, direct_rust],
            pipeline_cases: vec![
                PolyglotPipelineCase {
                    input: json!({"value":true}),
                    expected_output: json!({"value":25}),
                },
                PolyglotPipelineCase {
                    input: json!({"value":false}),
                    expected_output: json!({"value":0}),
                },
            ],
            target_root: target.clone(),
            output_root: root.join("verified-cargo-go"),
            license_reviewed: true,
        };
        let direct_deps = vec![
            PolyglotDependencyRequest {
                component_index: 0,
                ecosystem: "go".into(),
                requirements: BTreeMap::from([("github.com/google/uuid".into(), "v1.6.0".into())]),
                cache: env_path("COMPOSER_UUID_GO_PROXY"),
                reviewed_local_cache: true,
            },
            PolyglotDependencyRequest {
                component_index: 1,
                ecosystem: "cargo".into(),
                requirements: BTreeMap::from([("strsim".into(), "=0.11.1".into())]),
                cache: rust_cache.clone(),
                reviewed_local_cache: true,
            },
        ];
        let direct_proof =
            compose_verified_polyglot_with_dependencies(&direct, &direct_deps).unwrap();
        assert_eq!(direct_proof.pipeline_cases_passed, 2);
        let direct_report: Value =
            serde_json::from_slice(&fs::read(direct_proof.evidence_path).unwrap()).unwrap();
        assert_eq!(
            direct_report["reviewed_dependency_closures"][1]["resolution"]["strict_registry_closure"]
                ["registry_packages"][0]["package"],
            "strsim"
        );
        println!("PASS direct reviewed Go/Cargo pipeline, 2 independent records");
        if direct_only {
            return;
        }
        // Unordered permission set. No package names or mappings in model input.
        let request=DiscoveredPolyglotRequest {
            requirement:"Build a five-stage international label integrity application, exactly in this order: Python converts the label to IDNA ASCII and returns its byte length. JavaScript checks if that integer is odd with a reusable npm package. Go chooses the fixed UUID 550e8400-e29b-41d4-a716-446655440000 when true, or the nil UUID when false, using a reusable Go UUID module. Rust computes the Levenshtein distance of that UUID string from the nil UUID string using an upstream crate. C uses the zlib-compatible CRC32 library to checksum the decimal text of that integer distance. Return the checksum integer.".into(),
            inventory:vec![
                ReviewedPolyglotPackage{package:"strsim".into(),version:"0.11.1".into(),component:rust,cache:rust_cache,reviewed:true},
                ReviewedPolyglotPackage{package:"zlib".into(),version:std::env::var("COMPOSER_ZLIB_VERSION").unwrap(),component:c,cache:env_path("COMPOSER_ZLIB_PC_CACHE"),reviewed:true},
                ReviewedPolyglotPackage{package:"github.com/google/uuid".into(),version:"v1.6.0".into(),component:go,cache:env_path("COMPOSER_UUID_GO_PROXY"),reviewed:true},
                ReviewedPolyglotPackage{package:"idna".into(),version:"3.11".into(),component:py,cache:env_path("COMPOSER_IDNA_WHEELHOUSE"),reviewed:true},
                ReviewedPolyglotPackage{package:"is-odd".into(),version:"3.0.1".into(),component:js,cache:env_path("COMPOSER_IS_ODD_NPM_CACHE"),reviewed:true},
            ],
            pipeline_cases:vec![
                PolyglotPipelineCase{input:json!({"value":"bücher"}),expected_output:json!({"value":4196041389u64})},
                PolyglotPipelineCase{input:json!({"value":"test"}),expected_output:json!({"value":4108050209u64})},
                PolyglotPipelineCase{input:json!({"value":"example"}),expected_output:json!({"value":4196041389u64})},
            ],
            target_root:target.clone(),output_root:root.join("published"),license_reviewed:true,
        };
        let model = HttpCompositionModel {
            provider: ModelProvider::Ollama,
            model: "qwen2.5:3b-instruct".into(),
        };
        let proof = compose_discovered_polyglot(&model, &request).unwrap();
        assert_eq!(proof["verification"]["pipeline_cases_passed"], 3);
        let stages = proof["discovery"]["stages"].as_array().unwrap();
        assert_eq!(
            stages
                .iter()
                .map(|s| s["stage"]["language"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["python", "javascript", "go", "rust", "c"]
        );
        let evidence: Value = serde_json::from_slice(
            &fs::read(request.output_root.join(".composer/polyglot/evidence.json")).unwrap(),
        )
        .unwrap();
        let closures = evidence["reviewed_dependency_closures"].as_array().unwrap();
        assert_eq!(closures.len(), 5);
        assert_eq!(
            closures[3]["resolution"]["strict_registry_closure"]["registry_packages"][0]["package"],
            "strsim"
        );
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "untouched"
        );
        println!(
            "PASS five-family requirements-driven assembly and 3 independent pipeline records: {}",
            proof
        );
    }
}
