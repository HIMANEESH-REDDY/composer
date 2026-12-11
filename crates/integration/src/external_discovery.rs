//! Read-only discovery using Cargo's existing crates.io search/info capabilities
//! and Composer's existing static Rust analyzer. Never builds upstream source.
//!
//! Results are *candidates*, not approved or proven source-to-release matches.
//! The caller must still review code/licenses, then run independent contracts
//! through the existing offline Docker recovery verifier.
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use composer_intelligence::{SymbolKind, analyze_repository};
use composer_repository::GitHubRepository;
use serde::{Deserialize, Serialize};

use crate::{UpstreamRecoveryCandidate, VerifiedRustError};

const MAX_SEARCH_RESULTS: usize = 20;
const MAX_INFO_REQUESTS: usize = 12;
const MAX_CANDIDATES: usize = 5;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(45);

// Only advisory discovery installs this deadline. Nested scopes cannot
// extend an outer deadline. Construction and other callers are unchanged.
thread_local! {
    static PUBLIC_METADATA_DEADLINE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}
#[must_use]
pub struct PublicMetadataBudget {
    previous: Option<Instant>,
    // Thread-local guard must not migrate between threads.
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl PublicMetadataBudget {
    pub fn start(duration: Duration) -> Self {
        let proposed = Instant::now() + duration.min(Duration::from_secs(120));
        let previous = PUBLIC_METADATA_DEADLINE.with(|cell| {
            let old = cell.get();
            cell.set(Some(old.map_or(proposed, |old| old.min(proposed))));
            old
        });
        Self {
            previous,
            _thread: std::marker::PhantomData,
        }
    }
    /// Remaining allowance of the current advisory scope, if any.
    pub fn remaining() -> Option<Duration> {
        PUBLIC_METADATA_DEADLINE.with(|cell| {
            cell.get()
                .map(|deadline| deadline.saturating_duration_since(Instant::now()))
        })
    }
    pub fn exhausted() -> bool {
        PUBLIC_METADATA_DEADLINE.with(|cell| cell.get().is_some_and(|d| Instant::now() >= d))
    }
}
impl Drop for PublicMetadataBudget {
    fn drop(&mut self) {
        PUBLIC_METADATA_DEADLINE.with(|cell| cell.set(self.previous));
    }
}
fn metadata_timeout(timeout: Duration) -> Duration {
    PUBLIC_METADATA_DEADLINE.with(|cell| {
        cell.get().map_or(timeout, |d| {
            timeout.min(d.saturating_duration_since(Instant::now()))
        })
    })
}

#[derive(Debug, Clone)]
pub struct ExternalDiscoveryOptions {
    /// Query for Cargo's crates.io search (not raw GitHub site search).
    pub query: String,
    /// Optional exact public function name; otherwise rank parsed scalar APIs by query.
    pub function_name: Option<String>,
    pub api_kind: String,
    /// Explicit owner exclusions, e.g. the user's own GitHub account.
    pub exclude_owners: Vec<String>,
    /// Pre-existing Cargo registry root, normally ~/.cargo/registry.
    pub registry_cache: PathBuf,
    pub max_candidates: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalDiscoveryResult {
    pub query: String,
    pub function_name: Option<String>,
    pub api_kind: String,
    pub selection_mode: String,
    pub candidates: Vec<UpstreamRecoveryCandidate>,
    pub inspected_packages: usize,
    pub rejected_packages: usize,
    pub provenance_limit: String,
}

const MAX_METADATA_BYTES: usize = 128 * 1024;

// Drain both pipes concurrently. Waiting for exit before reading can deadlock
// on a full OS pipe, even when the response is below our application limit.
// Read at most one byte beyond the cap; never allocate unbounded output.
fn read_metadata(mut pipe: impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.by_ref()
        .take((MAX_METADATA_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn bounded_command(
    command: &mut Command,
    operation: &str,
) -> Result<String, VerifiedRustError> {
    bounded_command_with_timeout(command, operation, COMMAND_TIMEOUT)
}

pub(crate) fn bounded_command_with_timeout(
    command: &mut Command,
    operation: &str,
    timeout: Duration,
) -> Result<String, VerifiedRustError> {
    let trace = std::env::var("COMPOSER_DISCOVERY_TRACE").as_deref() == Ok("1");
    let label = match operation {
        "public GitHub discovery" => "github_metadata",
        "public PyPI metadata" => "pypi_metadata",
        "public npm metadata" => "npm_metadata",
        "public crates.io index lookup" => "crates_index",
        "registry metadata" => "registry_metadata",
        _ => "other_metadata",
    };
    let start = Instant::now();
    let emit = |phase: &str, ok: Option<bool>| {
        if trace {
            use std::io::Write;
            let mut err = std::io::stderr().lock();
            let event = serde_json::json!({"phase":phase,"stage":label,"elapsed_ms":start.elapsed().as_millis(),"ok":ok});
            let _ = writeln!(err, "COMPOSER_METADATA_TRACE {event}");
            let _ = err.flush();
        }
    };
    emit("start", None);
    let timeout = metadata_timeout(timeout);
    let result = if timeout.is_zero() {
        Err(VerifiedRustError::Dependency(
            "public metadata slot budget exhausted".into(),
        ))
    } else {
        bounded_command_inner(command, operation, timeout)
    };
    emit("finish", Some(result.is_ok()));
    result
}

fn bounded_command_inner(
    command: &mut Command,
    operation: &str,
    timeout: Duration,
) -> Result<String, VerifiedRustError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| {
        VerifiedRustError::Dependency(format!("{operation}: executable unavailable: {error}"))
    })?;
    let stdout = child.stdout.take().expect("stdout was configured as piped");
    let stderr = child.stderr.take().expect("stderr was configured as piped");
    let (tx, rx) = mpsc::channel();
    let stdout_tx = tx.clone();
    thread::spawn(move || {
        let _ = stdout_tx.send((true, read_metadata(stdout)));
    });
    thread::spawn(move || {
        let _ = tx.send((false, read_metadata(stderr)));
    });
    let start = Instant::now();
    let result = (|| {
        let mut stdout = None;
        let mut stderr = None;
        let mut status = None;
        loop {
            while let Ok((is_stdout, bytes)) = rx.try_recv() {
                let bytes = bytes?;
                if bytes.len() > MAX_METADATA_BYTES {
                    return Err(VerifiedRustError::Unsafe(format!(
                        "{operation}: external metadata exceeds size limit"
                    )));
                }
                if is_stdout {
                    stdout = Some(bytes);
                } else {
                    stderr = Some(bytes);
                }
            }
            if status.is_none() {
                status = child.try_wait()?;
            }
            if status.is_some() && stdout.is_some() && stderr.is_some() {
                break;
            }
            if start.elapsed() >= timeout {
                return Err(VerifiedRustError::Dependency(format!(
                    "{operation}: external metadata command timed out"
                )));
            }
            thread::sleep(Duration::from_millis(20));
        }
        let status = status.expect("child completed");
        let stdout = stdout.expect("stdout received");
        let stderr = stderr.expect("stderr received");
        if !status.success() {
            return Err(VerifiedRustError::Dependency(format!(
                "{operation}: metadata request failed: {}",
                String::from_utf8_lossy(&stderr)
                    .chars()
                    .take(350)
                    .collect::<String>()
            )));
        }
        String::from_utf8(stdout).map_err(|_| {
            VerifiedRustError::Unsafe(format!("{operation}: non-UTF8 command response"))
        })
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

// A shared retry allowance prevents one slow registry from multiplying the
// existing per-discovery request bounds. Only online Cargo discovery uses it.
const REGISTRY_RETRY_LIMIT: usize = 2;
const REGISTRY_RETRY_BACKOFF: Duration = Duration::from_millis(250);

fn transient_registry_error(error: &VerifiedRustError) -> bool {
    let VerifiedRustError::Dependency(message) = error else {
        return false;
    };
    let message = message.to_ascii_lowercase();
    // These must never become retries or a route around security/configuration.
    if [
        "offline",
        "certificate",
        "ssl",
        "tls",
        "authentication",
        "unauthorized",
        "forbidden",
        "permission denied",
        "invalid registry",
        "executable unavailable",
    ]
    .iter()
    .any(|marker| message.contains(marker))
    {
        return false;
    }
    message.ends_with(": external metadata command timed out")
        || (message.contains(": metadata request failed:")
            && [
                "[28] timeout",
                "[7] could not connect",
                "[6] could not resolve host",
                "[56] failure when receiving data",
                "[55] failed sending data",
            ]
            .iter()
            .any(|marker| message.contains(marker)))
}

fn retry_registry_metadata(
    command: &mut Command,
    operation: &str,
    remaining: &mut usize,
    timeout: Duration,
    backoff: Duration,
) -> Result<String, VerifiedRustError> {
    loop {
        match bounded_command_with_timeout(command, operation, timeout) {
            Err(error) if *remaining > 0 && transient_registry_error(&error) => {
                *remaining -= 1;
                thread::sleep(backoff);
            }
            result => return result,
        }
    }
}

fn online_registry_metadata(
    command: &mut Command,
    operation: &str,
    remaining: &mut usize,
) -> Result<String, VerifiedRustError> {
    retry_registry_metadata(
        command,
        operation,
        remaining,
        COMMAND_TIMEOUT,
        REGISTRY_RETRY_BACKOFF,
    )
}

fn parse_search_packages(response: &str) -> Vec<String> {
    let mut found = BTreeSet::new();
    let mut result = Vec::new();
    for line in response.lines() {
        // Cargo documents output as: name = "version" # description.
        let Some((name, _)) = line.split_once(" = \"") else {
            continue;
        };
        let name = name.trim();
        if name.is_empty()
            || name.len() > 64
            || !name.bytes().next().is_some_and(|c| c.is_ascii_alphabetic())
            || !name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
            || !found.insert(name.to_owned())
        {
            continue;
        }
        result.push(name.to_owned());
    }
    result
}

fn info_field<'a>(info: &'a str, name: &str) -> Option<&'a str> {
    info.lines().find_map(|line| {
        line.trim()
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(':'))
            .map(str::trim)
    })
}

fn version_from_info(info: &str) -> Option<String> {
    let version = info_field(info, "version")?.split_whitespace().next()?;
    let parsed = semver::Version::parse(version).ok()?;
    if parsed.pre.is_empty() && parsed.to_string() == version {
        Some(version.into())
    } else {
        None
    }
}

pub(crate) fn registry_source_roots(
    registry: &Path,
    package: &str,
    version: &str,
) -> Option<Vec<PathBuf>> {
    let source_roots = registry.join("src");
    let roots = fs::read_dir(source_roots).ok()?;
    let mut candidates = Vec::new();
    for root in roots.flatten() {
        let name = root.file_name().to_string_lossy().into_owned();
        if !name.starts_with("index.crates.io-") || !root.file_type().ok()?.is_dir() {
            continue;
        }
        let crate_root = root.path().join(format!("{package}-{version}"));
        let meta = match fs::symlink_metadata(&crate_root) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        candidates.push(crate_root);
    }
    candidates.sort();
    Some(candidates)
}

fn public_symbol_from_sources(
    registry: &Path,
    package: &str,
    version: &str,
    function: &str,
) -> Option<String> {
    let candidates = registry_source_roots(registry, package, version)?;
    // A bounded static parse of extracted registry source. Never executes it.
    for root in candidates.into_iter().take(4) {
        let lib_file = root.join("src/lib.rs");
        let Ok(lib) = fs::read_to_string(&lib_file) else {
            continue;
        };
        let Ok(graph) = analyze_repository(&root) else {
            continue;
        };
        let mut matches = Vec::new();
        for symbol in &graph.symbols {
            if symbol.name != function || symbol.kind != SymbolKind::Function {
                continue;
            }
            let path = symbol.file_path.as_path();
            let exported_name = if path == Path::new("src/lib.rs") {
                Some(function.to_string())
            } else if let Some(stem) = path.file_stem().and_then(|name| name.to_str()) {
                let module = if stem == "mod" {
                    path.parent()?.file_name()?.to_str()?
                } else {
                    stem
                };
                if path.parent() == Some(Path::new("src"))
                    || path.parent()?.parent() == Some(Path::new("src"))
                {
                    if lib.contains(&format!("pub mod {module};"))
                        || lib.contains(&format!("pub mod {module} {{"))
                    {
                        Some(format!("{module}::{function}"))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            let Some(exported_name) = exported_name else {
                continue;
            };
            let Ok(text) = fs::read_to_string(root.join(path)) else {
                continue;
            };
            let Some(fragment) = text.get(symbol.start_byte..symbol.end_byte) else {
                continue;
            };
            if fragment.trim_start().starts_with("pub fn ")
                || fragment.trim_start().starts_with("pub async fn ")
            {
                matches.push(exported_name);
            }
        }
        // A crate may expose the same function name in several public
        // modules (e.g. textdistance::str::jaro and ::nstr::jaro).
        // Prefer the root export, then its conventional str:: API.
        // This is only candidate ranking: independent tests remain mandatory.
        matches.sort_by_key(|path| {
            (
                path.matches("::").count(),
                !path.starts_with("str::"),
                path.len(),
            )
        });
        matches.dedup();
        if let Some(best) = matches.into_iter().next() {
            return Some(best);
        }
    }
    None
}

/// Lexical ranking, not inferred semantics. Prefer maximum matched words
/// then minimum unmatched identifier words; never choose between different
/// equally ranked names. A reviewed behavioral contract remains the authority.
fn query_terms(value: &str) -> BTreeSet<String> {
    value
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.len() >= 3)
        .map(str::to_ascii_lowercase)
        .filter(|word| {
            !matches!(
                word.as_str(),
                "the"
                    | "and"
                    | "for"
                    | "with"
                    | "calculate"
                    | "compute"
                    | "function"
                    | "algorithm"
                    | "find"
                    | "implement"
            )
        })
        // Inflection variants are advisory only; exact typed contracts
        // still determine semantic correctness. Keep short terms unchanged.
        .map(|word| {
            for suffix in ["ing", "ed"] {
                if let Some(stem) = word.strip_suffix(suffix)
                    && stem.len() >= 5
                {
                    return stem.to_owned();
                }
            }
            word
        })
        .collect()
}

/// Advisory lexical overlap only, never evidence of semantic equivalence.
pub(crate) fn query_api_score(query: &str, path: &str) -> Option<(usize, usize)> {
    let requested = query_terms(query);
    let words = query_terms(path.rsplit("::").next()?);
    let overlap = requested.intersection(&words).count();
    (overlap > 0).then(|| (overlap, words.difference(&requested).count()))
}

fn rank_query_api(query: &str, paths: &[String]) -> Option<String> {
    let requested = query_terms(query);
    if requested.is_empty() {
        return None;
    }
    let mut ranked = paths
        .iter()
        .filter_map(|path| {
            let name = path.rsplit("::").next()?;
            let words = query_terms(name);
            let overlap = requested.intersection(&words).count();
            if overlap == 0 {
                return None;
            }
            Some((overlap, words.difference(&requested).count(), name, path))
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.cmp(&b.1))
            .then(a.3.matches("::").count().cmp(&b.3.matches("::").count()))
            .then(a.3.cmp(b.3))
    });
    let best = ranked.first()?;
    if ranked
        .iter()
        .any(|row| row.0 == best.0 && row.1 == best.1 && row.2 != best.2)
    {
        return None;
    }
    // Same identifier in multiple equally shallow modules is ambiguous too.
    if ranked
        .iter()
        .filter(|row| {
            row.0 == best.0
                && row.1 == best.1
                && row.3.matches("::").count() == best.3.matches("::").count()
        })
        .count()
        != 1
    {
        return None;
    }
    Some(best.3.to_string())
}

fn query_symbol_from_sources(
    registry: &Path,
    package: &str,
    version: &str,
    query: &str,
) -> Option<String> {
    let roots = registry_source_roots(registry, package, version)?;
    let mut matches = BTreeSet::new();
    for root in roots.into_iter().take(4) {
        let paths = crate::api_discovery::discover_public_scalar_paths(&root);
        if let Some(path) = rank_query_api(query, &paths) {
            matches.insert(path);
        }
    }
    (matches.len() == 1)
        .then(|| matches.into_iter().next())
        .flatten()
}

fn extended_symbol_from_sources(
    registry: &Path,
    package: &str,
    version: &str,
    query: &str,
    exact: Option<&str>,
    kind: &str,
) -> Option<String> {
    let roots = registry_source_roots(registry, package, version)?;
    let mut matches = BTreeSet::new();
    for root in roots.into_iter().take(4) {
        let paths = crate::api_discovery::discover_public_api_paths(&root, kind);
        let paths = paths
            .into_iter()
            .filter(|p| p.split("::").count() <= 4)
            .collect::<Vec<_>>();
        let choice = if let Some(name) = exact {
            let found = paths
                .iter()
                .filter(|p| p.rsplit("::").next() == Some(name))
                .collect::<Vec<_>>();
            (found.len() == 1).then(|| found[0].clone())
        } else {
            rank_query_api(query, &paths)
        };
        if let Some(path) = choice {
            matches.insert(path);
        }
    }
    (matches.len() == 1)
        .then(|| matches.into_iter().next())
        .flatten()
}

/// A reviewed exact release can be relevant even if the live registry
/// search is crowded or its public names are ambiguous. Inspect only an
/// explicitly approved API, then confirm package identity using Cargo's
/// offline metadata. Never execute code or upgrade the reviewed version.
pub(crate) fn cached_reviewed_api(
    registry: &Path,
    c: &UpstreamRecoveryCandidate,
    kind: &str,
) -> bool {
    let Some(roots) = registry_source_roots(registry, &c.package, &c.version_requirement) else {
        return false;
    };
    if roots.is_empty()
        || roots.len() > 4
        || !roots.iter().all(|root| {
            crate::api_discovery::discover_public_api_paths(root, kind).contains(&c.public_symbol)
        })
    {
        return false;
    }
    let mut command = Command::new("cargo");
    command.args([
        "info",
        &format!("{}@{}", c.package, c.version_requirement),
        "--offline",
        "--registry",
        "crates-io",
        "--color",
        "never",
    ]);
    let Ok(info) = bounded_command(&mut command, "offline exact Cargo metadata") else {
        return false;
    };
    info.lines()
        .find(|line| !line.trim().is_empty())
        .and_then(|line| line.split_whitespace().next())
        == Some(c.package.as_str())
        && version_from_info(&info).as_deref() == Some(c.version_requirement.as_str())
        && info_field(&info, "license")
            .is_some_and(|license| !license.is_empty() && license != "unknown")
        && info_field(&info, "repository")
            .and_then(|url| GitHubRepository::parse(url).ok())
            .is_some_and(|repo| repo.clone_url.trim_end_matches(".git") == c.upstream_repository)
}

fn repository_head_sha(github: &GitHubRepository) -> Option<String> {
    // Running Git in the caller's checkout can load checkout-local URL
    // rewrites, even if global and environment-injected config is blocked.
    // Resolve public GitHub metadata from a fresh, empty directory instead.
    let scratch =
        std::env::temp_dir().join(format!("composer-git-discovery-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&scratch).ok()?;
    let mut command = isolated_repository_head_command(github, &scratch);
    let result = bounded_command(&mut command, "git ls-remote");
    // Always remove the empty temporary directory, even on metadata failures.
    let _ = fs::remove_dir(&scratch);
    let response = result.ok()?;
    let sha = response.split_whitespace().next()?;
    if sha.len() == 40 && sha.bytes().all(|value| value.is_ascii_hexdigit()) {
        Some(sha.to_owned())
    } else {
        None
    }
}

/// Use the existing hardened Git command with an isolated working directory.
/// A caller's checkout-local .git/config must never rewrite public URL lookups.
fn isolated_repository_head_command(github: &GitHubRepository, scratch: &Path) -> Command {
    let mut command = composer_repository::hardened_git_command();
    command
        .current_dir(scratch)
        // Do not ascend into a caller-controlled parent repository, even
        // when the TEMP directory itself is nested inside a Git checkout.
        .env(
            "GIT_CEILING_DIRECTORIES",
            scratch.parent().unwrap_or(scratch),
        )
        .args(["-c", "protocol.ext.allow=never", "ls-remote", "--"])
        .arg(&github.clone_url)
        .arg("HEAD");
    command
}

/// Search for existing capabilities by delegating to Cargo search/info.
/// The shortlist can be serialized directly into recover-external-rust-crate's
/// candidates JSON; it must still be independently reviewed before execution.
pub fn discover_external_rust(
    options: &ExternalDiscoveryOptions,
) -> Result<ExternalDiscoveryResult, VerifiedRustError> {
    if options.query.trim().len() < 2
        || options.query.len() > 64
        || !options
            .query
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b' '))
        || options.function_name.as_ref().is_some_and(|name| {
            name.is_empty()
                || name.len() > 80
                || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
        || !matches!(options.api_kind.as_str(), "scalar" | "generic" | "macro")
        || !(1..=MAX_CANDIDATES).contains(&options.max_candidates)
        || options.exclude_owners.len() > 20
    {
        return Err(VerifiedRustError::Unsafe(
            "invalid capability query/function name or discovery bounds".into(),
        ));
    }
    let registry_meta = fs::symlink_metadata(&options.registry_cache)?;
    if !registry_meta.is_dir() || registry_meta.file_type().is_symlink() {
        return Err(VerifiedRustError::Unsafe(
            "Cargo registry cache must be a regular directory".into(),
        ));
    }
    let mut search = Command::new("cargo");
    search
        .args(["search", options.query.trim(), "--limit"])
        .arg(MAX_SEARCH_RESULTS.to_string())
        .args(["--registry", "crates-io", "--color", "never"]);
    let mut retry_budget = REGISTRY_RETRY_LIMIT;
    let hits = parse_search_packages(&online_registry_metadata(
        &mut search,
        "cargo search",
        &mut retry_budget,
    )?);
    let mut candidates = Vec::new();
    let mut inspected = 0usize;
    let mut rejected = 0usize;
    let excluded = options
        .exclude_owners
        .iter()
        .map(|owner| owner.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let mut seen_repos = BTreeSet::new();
    for package in hits.into_iter().take(MAX_INFO_REQUESTS) {
        if candidates.len() >= options.max_candidates {
            break;
        }
        inspected += 1;
        let mut info = Command::new("cargo");
        info.args([
            "info",
            &package,
            "--registry",
            "crates-io",
            "--color",
            "never",
        ]);
        let details = match online_registry_metadata(&mut info, "cargo info", &mut retry_budget) {
            Ok(details) => details,
            Err(_) => {
                rejected += 1;
                continue;
            }
        };
        let Some(version) = version_from_info(&details) else {
            rejected += 1;
            continue;
        };
        let Some(repo) =
            info_field(&details, "repository").and_then(|url| GitHubRepository::parse(url).ok())
        else {
            rejected += 1;
            continue;
        };
        if excluded.contains(&repo.owner.to_ascii_lowercase())
            || seen_repos.contains(&repo.clone_url)
            || info_field(&details, "license").is_none_or(|text| text == "unknown")
        {
            rejected += 1;
            continue;
        }
        let symbol = if options.api_kind != "scalar" {
            extended_symbol_from_sources(
                &options.registry_cache,
                &package,
                &version,
                &options.query,
                options.function_name.as_deref(),
                &options.api_kind,
            )
        } else {
            match options.function_name.as_deref() {
                Some(function) => public_symbol_from_sources(
                    &options.registry_cache,
                    &package,
                    &version,
                    function,
                ),
                None => query_symbol_from_sources(
                    &options.registry_cache,
                    &package,
                    &version,
                    &options.query,
                ),
            }
        };
        let Some(public_symbol) = symbol else {
            rejected += 1;
            continue;
        };
        let Some(sha) = repository_head_sha(&repo) else {
            rejected += 1;
            continue;
        };
        seen_repos.insert(repo.clone_url.clone());
        candidates.push(UpstreamRecoveryCandidate {
            package,
            version_requirement: version,
            public_symbol,
            upstream_repository: repo.clone_url.trim_end_matches(".git").to_owned(),
            upstream_commit: sha,
        });
    }
    Ok(ExternalDiscoveryResult {
        query: options.query.clone(),
        function_name: options.function_name.clone(),
        api_kind: options.api_kind.clone(),
        selection_mode: if options.api_kind != "scalar" { "extended_api_suggestions_require_compiler_and_review" } else if options.function_name.is_some() { "exact_function_name" } else { "query_ranked_scalar_api_suggestions_not_semantic_proof" }.into(),
        candidates,
        inspected_packages: inspected,
        rejected_packages: rejected,
        provenance_limit: "Registry package version and extracted source were inspected without code execution. GitHub SHA is current HEAD, NOT a verified match to the published crates.io archive. Candidate selection requires source/license review and Docker behavioral tests.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_budget_slow_child_fixture() {
        if std::env::var_os("COMPOSER_METADATA_SLOW_CHILD_FIXTURE").is_some() {
            thread::sleep(Duration::from_secs(5));
        }
    }

    #[test]
    fn metadata_budget_interrupts_blocking_child() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "external_discovery::tests::metadata_budget_slow_child_fixture",
                "--nocapture",
            ])
            .env("COMPOSER_METADATA_SLOW_CHILD_FIXTURE", "1");
        let start = Instant::now();
        let _budget = PublicMetadataBudget::start(Duration::from_millis(150));
        let err = bounded_command(&mut command, "fixture").unwrap_err();
        assert!(err.to_string().contains("timed out"));
        assert!(start.elapsed() < Duration::from_secs(3));
        assert!(PublicMetadataBudget::exhausted());
    }

    #[test]
    fn public_metadata_budget_caps_calls_and_resets_between_slots() {
        assert_eq!(
            metadata_timeout(Duration::from_secs(45)),
            Duration::from_secs(45)
        );
        {
            let _budget = PublicMetadataBudget::start(Duration::from_millis(40));
            assert!(metadata_timeout(Duration::from_secs(45)) <= Duration::from_millis(40));
            {
                let _nested = PublicMetadataBudget::start(Duration::from_secs(120));
                assert!(metadata_timeout(Duration::from_secs(45)) <= Duration::from_millis(40));
            }
            thread::sleep(Duration::from_millis(60));
            assert!(PublicMetadataBudget::exhausted());
            let err = bounded_command(
                &mut Command::new("composer-nonexistent-test-executable"),
                "fixture",
            )
            .unwrap_err();
            assert!(err.to_string().contains("slot budget exhausted"));
        }
        assert!(!PublicMetadataBudget::exhausted());
        let _next = PublicMetadataBudget::start(Duration::from_secs(1));
        assert!(!PublicMetadataBudget::exhausted());
    }

    #[test]
    fn discovery_uses_isolated_git_metadata_command() {
        use std::ffi::OsStr;
        let github = GitHubRepository::parse("https://github.com/example/project").unwrap();
        let directory = std::env::temp_dir().join(format!(
            "composer-discovery-command-test-{}",
            uuid::Uuid::new_v4()
        ));
        let command = isolated_repository_head_command(&github, &directory);
        assert_eq!(command.get_current_dir(), Some(directory.as_path()));
        let args = command
            .get_args()
            .map(|item| item.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-c", "protocol.ext.allow=never"])
        );
        assert!(args.ends_with(&[
            "ls-remote".to_string(),
            "--".to_string(),
            "https://github.com/example/project.git".to_string(),
            "HEAD".to_string(),
        ]));
        let transport = command
            .get_envs()
            .find(|(name, _)| *name == OsStr::new("GIT_ALLOW_PROTOCOL"))
            .and_then(|(_, value)| value);
        assert_eq!(transport, Some(OsStr::new("https")));
        let ceiling = command
            .get_envs()
            .find(|(name, _)| *name == OsStr::new("GIT_CEILING_DIRECTORIES"))
            .and_then(|(_, value)| value);
        assert_eq!(ceiling, directory.parent().map(Path::as_os_str));
        for name in ["GIT_CONFIG_COUNT", "GIT_CONFIG_PARAMETERS", "GIT_DIR"] {
            assert!(
                command
                    .get_envs()
                    .any(|(key, value)| { key == OsStr::new(name) && value.is_none() })
            );
        }
    }

    #[test]
    fn metadata_reader_stops_at_limit_plus_one() {
        let input = vec![b'x'; MAX_METADATA_BYTES * 2];
        assert_eq!(
            read_metadata(input.as_slice()).unwrap().len(),
            MAX_METADATA_BYTES + 1
        );
    }

    #[test]
    fn metadata_output_fixture() {
        if let Ok(size) = std::env::var("COMPOSER_METADATA_TEST_BYTES") {
            let size: usize = size.parse().unwrap();
            use std::io::Write;
            std::io::stdout().write_all(&vec![b'x'; size]).unwrap();
            std::io::stderr().write_all(&vec![b'y'; size]).unwrap();
        }
    }

    #[test]
    fn metadata_subprocess_drains_both_pipes_and_rejects_oversize() {
        let fixture = |size: usize| {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.args([
                "--exact",
                "external_discovery::tests::metadata_output_fixture",
                "--nocapture",
            ])
            .env("COMPOSER_METADATA_TEST_BYTES", size.to_string());
            cmd
        };
        let output = bounded_command(&mut fixture(64 * 1024), "fixture").unwrap();
        assert!(output.contains(&"x".repeat(64 * 1024)));
        let err = bounded_command(&mut fixture(MAX_METADATA_BYTES + 1), "fixture").unwrap_err();
        assert!(matches!(err, VerifiedRustError::Unsafe(_)));
    }

    #[test]
    fn registry_retry_classification_is_narrow() {
        for failure in [
            "cargo search: metadata request failed: error: failed to retrieve search results\nCaused by:\n  [28] Timeout was reached (Operation too slow. Less than 10 bytes/sec transferred the last 30 seconds)",
            "cargo info: external metadata command timed out",
            "cargo search: metadata request failed: [6] Could not resolve host",
        ] {
            assert!(transient_registry_error(&VerifiedRustError::Dependency(
                failure.into()
            )));
        }
        for failure in [
            "cargo search: metadata request failed: --offline prevents HTTP requests",
            "cargo search: metadata request failed: certificate error [28] Timeout",
            "cargo search: metadata request failed: unauthorized [28] Timeout",
            "cargo info: executable unavailable",
            "cargo info: metadata request failed: package not found",
        ] {
            assert!(!transient_registry_error(&VerifiedRustError::Dependency(
                failure.into()
            )));
        }
        assert!(!transient_registry_error(&VerifiedRustError::Unsafe(
            "cargo search: metadata request failed: [28] Timeout".into()
        )));
    }

    #[test]
    fn registry_retry_child_fixture() {
        let Ok(path) = std::env::var("COMPOSER_REGISTRY_RETRY_FIXTURE") else {
            return;
        };
        let count = fs::read_to_string(&path)
            .ok()
            .and_then(|x| x.parse::<usize>().ok())
            .unwrap_or(0);
        fs::write(path, (count + 1).to_string()).unwrap();
        match std::env::var("COMPOSER_REGISTRY_RETRY_MODE")
            .unwrap()
            .as_str()
        {
            "recover" if count == 0 => {
                eprintln!("[28] Timeout was reached (Operation too slow)");
                std::process::exit(101);
            }
            "recover" => println!("owned-example = \"1.0.0\" # local fixture"),
            "timeout" => {
                eprintln!("[28] Timeout was reached (Operation too slow)");
                std::process::exit(101);
            }
            "offline" => {
                eprintln!("--offline prevents HTTP requests");
                std::process::exit(101);
            }
            _ => panic!("unknown test fixture mode"),
        }
    }

    #[test]
    fn registry_metadata_retry_recovers_and_exhausts_shared_budget() {
        let dir =
            std::env::temp_dir().join(format!("composer-registry-retry-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let fixture = |mode: &str, name: &str| {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.args([
                "--exact",
                "external_discovery::tests::registry_retry_child_fixture",
                "--nocapture",
            ])
            .env("COMPOSER_REGISTRY_RETRY_FIXTURE", dir.join(name))
            .env("COMPOSER_REGISTRY_RETRY_MODE", mode);
            cmd
        };
        let mut budget = REGISTRY_RETRY_LIMIT;
        let timeout = Duration::from_secs(5);
        let backoff = Duration::ZERO;
        let output = retry_registry_metadata(
            &mut fixture("recover", "recover"),
            "cargo search",
            &mut budget,
            timeout,
            backoff,
        )
        .unwrap();
        assert_eq!(parse_search_packages(&output), ["owned-example"]);
        assert_eq!(fs::read_to_string(dir.join("recover")).unwrap(), "2");
        assert_eq!(budget, 1);
        let error = retry_registry_metadata(
            &mut fixture("timeout", "exhaust"),
            "cargo info",
            &mut budget,
            timeout,
            backoff,
        )
        .unwrap_err();
        assert!(transient_registry_error(&error));
        assert_eq!(fs::read_to_string(dir.join("exhaust")).unwrap(), "2");
        assert_eq!(budget, 0);
        let mut fresh = REGISTRY_RETRY_LIMIT;
        let error = retry_registry_metadata(
            &mut fixture("offline", "offline"),
            "cargo search",
            &mut fresh,
            timeout,
            backoff,
        )
        .unwrap_err();
        assert!(!transient_registry_error(&error));
        assert_eq!(fs::read_to_string(dir.join("offline")).unwrap(), "1");
        assert_eq!(fresh, REGISTRY_RETRY_LIMIT);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn query_ranking_requires_unique_name_evidence() {
        let paths = ["jaro", "jaro_winkler", "math::distance", "distance_fast"].map(str::to_owned);
        assert_eq!(
            rank_query_api("calculate jaro similarity", &paths).as_deref(),
            Some("jaro")
        );
        assert_eq!(
            rank_query_api("jaro winkler similarity", &paths).as_deref(),
            Some("jaro_winkler")
        );
        assert!(rank_query_api("unrelated trajectory", &paths).is_none());
        let mirroring = ["is_mirroring"].map(str::to_owned);
        assert_eq!(
            rank_query_api("unicode bidi mirrored property", &mirroring).as_deref(),
            Some("is_mirroring")
        );
        assert_eq!(
            query_api_score("unicode bidi mirrored property", "is_mirroring"),
            Some((1, 0))
        );
        let ambiguous = ["edit_distance", "hamming_distance"].map(str::to_owned);
        assert!(rank_query_api("calculate distance", &ambiguous).is_none());
        let ambiguous_paths = ["a::distance", "b::distance"].map(str::to_owned);
        assert!(rank_query_api("distance", &ambiguous_paths).is_none());
    }

    #[test]
    fn query_discovery_walks_only_reachable_public_modules() {
        let dir =
            std::env::temp_dir().join(format!("composer-query-discovery-{}", uuid::Uuid::new_v4()));
        let root = dir.join("src/index.crates.io-test/example-1.2.3");
        let src = root.join("src");
        fs::create_dir_all(src.join("outer")).unwrap();
        fs::write(
            src.join("lib.rs"),
            r#"
            pub mod outer;
            mod hidden;
            #[cfg(test)] pub mod tests;
            // pub mod ghost;
            pub mod inline { pub fn count_words(s: &str) -> usize { s.len() } }
            pub fn unfinished() -> u64 { todo!() }
            pub(crate) fn internal() -> u64 { 1 }
        "#,
        )
        .unwrap();
        fs::write(src.join("outer.rs"), "pub mod inner;").unwrap();
        fs::write(
            src.join("outer/inner.rs"),
            "pub fn edit_distance(a: &str, b: &str) -> usize { a.len() + b.len() }",
        )
        .unwrap();
        for name in ["hidden", "tests", "ghost"] {
            fs::write(
                src.join(format!("{name}.rs")),
                "pub fn edit_distance(a: &str, b: &str) -> usize { a.len() + b.len() }",
            )
            .unwrap();
        }
        let paths = crate::api_discovery::discover_public_scalar_paths(&root);
        assert_eq!(
            paths,
            ["inline::count_words", "outer::inner::edit_distance"]
        );
        assert_eq!(
            query_symbol_from_sources(&dir, "example", "1.2.3", "calculate edit distance")
                .as_deref(),
            Some("outer::inner::edit_distance")
        );
        assert!(query_symbol_from_sources(&dir, "example", "1.2.3", "internal").is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn extended_discovery_reports_generic_and_exported_macros_only() {
        let root =
            std::env::temp_dir().join(format!("composer-extended-api-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/lib.rs"),
            r#"
            pub fn equal<T: PartialEq>(a: T, b: T) -> bool { a == b }
            fn private<T>(a: T) -> T { a }
            pub fn unfinished<T>(a: T) -> T { todo!() }
            #[macro_export] macro_rules! bytes { () => { [1u8] }; }
            macro_rules! private_bytes { () => { [2u8] }; }
            #[cfg(test)] #[macro_export] macro_rules! testing { () => { 0 }; }
        "#,
        )
        .unwrap();
        assert_eq!(
            crate::api_discovery::discover_public_api_paths(&root, "generic"),
            ["equal"]
        );
        assert_eq!(
            crate::api_discovery::discover_public_api_paths(&root, "macro"),
            ["bytes"]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cargo_search_output_parses_exact_safe_names() {
        let output = "strsim = \"0.11.1\" # string similarity\ntextdistance = \"1.1.1\" # many algorithms\nstrsim = \"0.11.1\"\nnot safe = \"1.2.3\"\n";
        assert_eq!(parse_search_packages(output), ["strsim", "textdistance"]);
    }

    #[test]
    fn cargo_info_and_semver_are_pinned_without_latest_alias() {
        let info = "strsim #text\nversion: 0.11.1 (latest 0.12.0)\nlicense: MIT\nrepository: https://github.com/rapidfuzz/strsim-rs\n";
        assert_eq!(version_from_info(info).as_deref(), Some("0.11.1"));
        assert_eq!(info_field(info, "license"), Some("MIT"));
        assert!(version_from_info("version: ^0.11").is_none());
        assert!(version_from_info("version: 1.0.0-beta.2").is_none());
    }

    #[test]
    fn detects_public_api_path_using_existing_source_analyzer() {
        let dir = std::env::temp_dir().join(format!("composer-discovery-{}", uuid::Uuid::new_v4()));
        let crate_dir = dir.join("src/index.crates.io-test/example-1.2.3/src");
        fs::create_dir_all(&crate_dir).unwrap();
        fs::write(
            crate_dir.join("lib.rs"),
            "pub mod metrics;\npub fn direct(a: i32) -> i32 { a }\n// pub fn fake() {}\n",
        )
        .unwrap();
        fs::write(
            crate_dir.join("metrics.rs"),
            "pub fn jaro(a: &str, b: &str) -> f64 { if a == b {1.0} else {0.0} }\n",
        )
        .unwrap();
        assert_eq!(
            public_symbol_from_sources(&dir, "example", "1.2.3", "jaro").as_deref(),
            Some("metrics::jaro")
        );
        assert_eq!(
            public_symbol_from_sources(&dir, "example", "1.2.3", "direct").as_deref(),
            Some("direct")
        );
        assert!(public_symbol_from_sources(&dir, "example", "1.2.3", "fake").is_none());
        // Multiple legitimate public paths are ranked, never considered
        // semantic proof, and the conventional string API is preferred.
        fs::write(crate_dir.join("lib.rs"), "pub mod nstr;\npub mod str;\n").unwrap();
        fs::write(
            crate_dir.join("str.rs"),
            "pub fn jaro(a: &str, b: &str) -> f64 { if a == b {1.0} else {0.0} }\n",
        )
        .unwrap();
        fs::write(
            crate_dir.join("nstr.rs"),
            "pub fn jaro(a: &str, b: &str) -> f64 { if a == b {1.0} else {0.0} }\n",
        )
        .unwrap();
        assert_eq!(
            public_symbol_from_sources(&dir, "example", "1.2.3", "jaro").as_deref(),
            Some("str::jaro"),
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
