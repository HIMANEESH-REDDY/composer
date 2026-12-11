//! Safe acquisition and basic inventory of external Git repositories.
//!
//! This crate does not execute repository code. It only clones source and reads
//! Git metadata and recognized manifest filenames.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;
use uuid::Uuid;

mod bundle_budget;
mod git_process;

const MAX_INVENTORY_FILES: usize = 20_000;
const MAX_INVENTORY_DEPTH: usize = 6;
// Git for Windows helpers can fail before MAX_PATH even with core.longpaths.
// 194 UTF-16 units is a conservative bound verified by the real Git fixture.
#[cfg(windows)]
const MAX_CHECKOUT_PATH_UNITS: usize = 194;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubRepository {
    pub owner: String,
    pub name: String,
    pub clone_url: String,
}

impl GitHubRepository {
    /// Parse a repository URL, accepting only canonical HTTPS github.com URLs.
    pub fn parse(input: &str) -> Result<Self, RepositoryError> {
        let parsed = Url::parse(input).map_err(|_| RepositoryError::InvalidGitHubUrl)?;

        if parsed.scheme() != "https"
            || parsed.host_str() != Some("github.com")
            || parsed.port().is_some()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err(RepositoryError::InvalidGitHubUrl);
        }

        let segments: Vec<&str> = parsed
            .path_segments()
            .ok_or(RepositoryError::InvalidGitHubUrl)?
            .filter(|segment| !segment.is_empty())
            .collect();

        if segments.len() != 2 {
            return Err(RepositoryError::InvalidGitHubUrl);
        }

        let owner = segments[0];
        let raw_name = segments[1];
        let name = raw_name.strip_suffix(".git").unwrap_or(raw_name);

        if !is_valid_owner(owner) || !is_valid_repository_name(name) {
            return Err(RepositoryError::InvalidGitHubUrl);
        }

        Ok(Self {
            owner: owner.to_owned(),
            name: name.to_owned(),
            clone_url: format!("https://github.com/{owner}/{name}.git"),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryInspection {
    pub repository_url: String,
    pub owner: String,
    pub name: String,
    pub commit_sha: String,
    /// Git tree object ID for the checked-out commit.
    pub tree_sha: String,
    pub checkout_path: PathBuf,
    pub manifest_files: Vec<String>,
    pub detected_languages: Vec<String>,
    pub inventory_truncated: bool,
}

#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("expected an HTTPS GitHub repository URL such as https://github.com/owner/repository")]
    InvalidGitHubUrl,
    #[error("could not create repository workspace: {0}")]
    WorkspaceIo(#[from] std::io::Error),
    #[error("Git is unavailable or could not be started: {0}")]
    GitUnavailable(std::io::Error),
    #[error(
        "Git checkout path requires {actual} UTF-16 units (budget {max}); use a short acquisition workspace"
    )]
    CheckoutPathTooLong { actual: usize, max: usize },
    #[error("Git clone failed: {0}")]
    CloneFailed(String),
    #[error("Git command '{command}' failed: {stderr}")]
    GitMetadataFailed {
        command: &'static str,
        stderr: String,
    },
}

/// Clone and inspect a public GitHub repository without executing project code.
///
/// The destination is always a newly generated child of the workspace root;
/// user input is never used as a filesystem path.
pub fn acquire_and_inspect(
    repository_url: &str,
    workspace_root: &Path,
) -> Result<RepositoryInspection, RepositoryError> {
    acquire_and_inspect_revision(repository_url, workspace_root, None)
}

fn git_workspace_path(path: &Path) -> Result<PathBuf, RepositoryError> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use std::path::{Component, Prefix};
        if matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::VerbatimDisk(_)))
        {
            // Git for Windows rejects the canonical extended drive prefix in
            // clone destinations. Convert only an existing directory that
            // resolves to the identical canonical target, never arbitrary text.
            let plain = PathBuf::from(std::ffi::OsString::from_wide(
                &path.as_os_str().encode_wide().skip(4).collect::<Vec<_>>(),
            ));
            if !plain.is_absolute() || plain.canonicalize()? != path.canonicalize()? {
                return Err(RepositoryError::CloneFailed(
                    "Git-compatible workspace does not resolve to the canonical directory".into(),
                ));
            }
            return Ok(plain);
        }
    }
    Ok(path.to_path_buf())
}

/// Owns a short-lived source checkout outside the publication transaction.
/// The inspection is borrowed so callers cannot accidentally serialize a
/// temporary path as a persistent acquisition result.
#[derive(Debug)]
pub struct ScopedRepositoryInspection {
    inspection: RepositoryInspection,
    workspace: PathBuf,
}

impl std::ops::Deref for ScopedRepositoryInspection {
    type Target = RepositoryInspection;
    fn deref(&self) -> &Self::Target {
        &self.inspection
    }
}

impl ScopedRepositoryInspection {
    /// Explicit cleanup on success; failure prevents publication.
    pub fn close(self) -> Result<(), RepositoryError> {
        fs::remove_dir_all(&self.workspace)?;
        Ok(())
    }
}

impl Drop for ScopedRepositoryInspection {
    fn drop(&mut self) {
        // remove_dir_all does not traverse directory symlinks. This path is an
        // exclusively created child of the canonical OS temp directory.
        let _ = fs::remove_dir_all(&self.workspace);
    }
}

/// Acquire a pinned public source for static analysis in a bounded OS scratch
/// directory. All Git transport, revision and inventory policies are shared
/// with the persistent acquisition API. No source code is executed.
pub fn acquire_scoped_revision(
    repository_url: &str,
    revision: &str,
) -> Result<ScopedRepositoryInspection, RepositoryError> {
    GitHubRepository::parse(repository_url)?;
    let base = git_workspace_path(&std::env::temp_dir().canonicalize()?)?;
    let workspace = base.join(format!("cg-{}", Uuid::new_v4().simple()));
    // Reserve a unique directory before cloning; never reuse another checkout.
    fs::create_dir(&workspace)?;
    match acquire_and_inspect_revision(repository_url, &workspace, Some(revision)) {
        Ok(inspection) => Ok(ScopedRepositoryInspection {
            inspection,
            workspace,
        }),
        Err(error) => {
            // Report cleanup failure rather than silently leaving a checkout.
            fs::remove_dir_all(&workspace)?;
            Err(error)
        }
    }
}

fn validate_checkout_budget(path: &Path) -> Result<(), RepositoryError> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let actual = path.as_os_str().encode_wide().count();
        if actual > MAX_CHECKOUT_PATH_UNITS {
            return Err(RepositoryError::CheckoutPathTooLong {
                actual,
                max: MAX_CHECKOUT_PATH_UNITS,
            });
        }
    }
    #[cfg(not(windows))]
    let _ = path;
    Ok(())
}

// Git can remove a failed clone destination itself. An already absent
// checkout is clean; every other cleanup failure must stop recovery.
fn cleanup_failed_checkout(path: &Path) -> Result<(), RepositoryError> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

// Git reports transport failures through stderr, not curl's process exit code.
// Require the explicit RPC/curl diagnostic and a bounded transient code set.
fn transient_acquisition_error(error: &RepositoryError) -> bool {
    let detail = match error {
        RepositoryError::CloneFailed(detail) => detail,
        RepositoryError::GitMetadataFailed {
            command: "fetch pinned commit",
            stderr,
        } => stderr,
        _ => return false,
    };
    detail.lines().any(|line| {
        let Some(after) = line.trim_start().strip_prefix("error: RPC failed; curl ") else {
            return false;
        };
        let code = after
            .split_ascii_whitespace()
            .next()
            .and_then(|code| code.parse::<u8>().ok());
        matches!(code, Some(5 | 6 | 7 | 18 | 28 | 52 | 55 | 56))
    })
}

fn recover_pinned_acquisition<T>(
    pinned: bool,
    mut attempt: impl FnMut() -> Result<T, RepositoryError>,
    delay: impl FnOnce(),
) -> Result<T, RepositoryError> {
    let result = attempt();
    if pinned && result.as_ref().is_err_and(transient_acquisition_error) {
        // The previous attempt has already cleaned up its exclusively owned
        // checkout. Re-enter with the same URL and pin, never a fallback HEAD.
        delay();
        attempt()
    } else {
        result
    }
}

/// Acquire a public repository, optionally at an exact 40-hex commit.
/// A pinned acquisition permits one fresh attempt on a transient Git RPC error.
pub fn acquire_and_inspect_revision(
    repository_url: &str,
    workspace_root: &Path,
    revision: Option<&str>,
) -> Result<RepositoryInspection, RepositoryError> {
    recover_pinned_acquisition(
        revision.is_some(),
        || acquire_revision_once(repository_url, workspace_root, revision),
        || std::thread::sleep(std::time::Duration::from_secs(1)),
    )
}

fn acquire_revision_once(
    repository_url: &str,
    workspace_root: &Path,
    revision: Option<&str>,
) -> Result<RepositoryInspection, RepositoryError> {
    if revision.is_some_and(|s| s.len() != 40 || !s.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err(RepositoryError::CloneFailed(
            "revision must be an exact 40-hex commit".into(),
        ));
    }
    let repository = GitHubRepository::parse(repository_url)?;
    fs::create_dir_all(workspace_root)?;
    let workspace_root = git_workspace_path(&workspace_root.canonicalize()?)?;
    // Repository names are provenance, not filesystem names. A fixed-size
    // UUID prevents a long or Windows-reserved repository name consuming the
    // path budget. Reserve the destination before any Git operation.
    let checkout_path = workspace_root.join(format!("r-{}", Uuid::new_v4().simple()));
    validate_checkout_budget(&checkout_path)?;
    fs::create_dir(&checkout_path)?;

    let mut clone_command = hardened_git_command();
    clone_command
        .args([
            "-c",
            "http.lowSpeedLimit=1024",
            "-c",
            "http.lowSpeedTime=30",
            "-c",
            "http.followRedirects=false",
        ])
        .args([
            "-c",
            "protocol.ext.allow=never",
            "clone",
            "--depth",
            "1",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
        ])
        .arg(&repository.clone_url)
        .arg(&checkout_path);
    let clone_output = git_process::run(
        &mut clone_command,
        std::time::Duration::from_secs(180),
        git_process::MAX_STDOUT,
    );
    let clone_output = match clone_output {
        Ok(output) => output,
        Err(error) => {
            cleanup_failed_checkout(&checkout_path)?;
            return Err(RepositoryError::GitUnavailable(error));
        }
    };

    if !clone_output.status.success() {
        let detail = output_detail(&clone_output);
        cleanup_failed_checkout(&checkout_path)?;
        return Err(RepositoryError::CloneFailed(detail));
    }

    let result = (|| {
        if let Some(pin) = revision {
            // Fetch and detach only at an exact object ID; never silently use HEAD.
            git_output(
                &checkout_path,
                &[
                    "-c",
                    "http.lowSpeedLimit=1024",
                    "-c",
                    "http.lowSpeedTime=30",
                    "-c",
                    "http.followRedirects=false",
                    "fetch",
                    "--depth=1",
                    "--no-tags",
                    "origin",
                    pin,
                ],
                "fetch pinned commit",
            )?;
            git_output(
                &checkout_path,
                &["checkout", "--detach", pin],
                "checkout pinned commit",
            )?;
        }
        let commit_sha = git_output(
            &checkout_path,
            &["rev-parse", "--verify", "HEAD^{commit}"],
            "rev-parse",
        )?;
        if revision.is_some_and(|pin| !commit_sha.eq_ignore_ascii_case(pin)) {
            return Err(RepositoryError::CloneFailed(
                "checked-out commit does not match requested pin".into(),
            ));
        }
        let tree_sha = git_output(
            &checkout_path,
            &["rev-parse", "--verify", "HEAD^{tree}"],
            "rev-parse",
        )?;

        let (manifest_files, detected_languages, inventory_truncated) =
            inventory_manifests(&checkout_path)?;

        Ok(RepositoryInspection {
            repository_url: repository.clone_url,
            owner: repository.owner,
            name: repository.name,
            commit_sha,
            tree_sha,
            checkout_path: checkout_path.clone(),
            manifest_files,
            detected_languages,
            inventory_truncated,
        })
    })();
    if result.is_err() {
        // A failed cleanup is not a retryable transport error.
        cleanup_failed_checkout(&checkout_path)?;
    }
    result
}

/// Import an explicitly supplied offline Git bundle for static inspection.
/// The caller must bind the bundle's byte digest and its source review to an
/// execution authorization separately. This API never grants execution rights,
/// never falls back to network and never accepts a mutable local repository.
pub fn acquire_scoped_bundle(
    repository_url: &str,
    revision: &str,
    expected_tree: &str,
    expected_sha256: &str,
    bundle: &Path,
) -> Result<ScopedRepositoryInspection, RepositoryError> {
    const MAX_BUNDLE_BYTES: u64 = 64 * 1024 * 1024;
    let valid_oid = |value: &str| value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid_oid(revision) || !valid_oid(expected_tree) {
        return Err(RepositoryError::CloneFailed(
            "bundle requires exact commit and tree IDs".into(),
        ));
    }
    let repository = GitHubRepository::parse(repository_url)?;
    let meta = fs::symlink_metadata(bundle)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_BUNDLE_BYTES {
        return Err(RepositoryError::CloneFailed(
            "expected bounded regular Git bundle".into(),
        ));
    }
    let base = git_workspace_path(&std::env::temp_dir().canonicalize()?)?;
    let workspace = base.join(format!("cg-{}", Uuid::new_v4().simple()));
    fs::create_dir(&workspace)?;
    let result = (|| {
        use std::io::{Read, Write};
        // Snapshot bytes into private scratch. Import only the snapshot, not
        // a mutable caller checkout or caller-controlled Git configuration.
        let snapshot = workspace.join("source.bundle");
        let input = fs::File::open(bundle)?;
        let mut bytes = Vec::new();
        input.take(MAX_BUNDLE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BUNDLE_BYTES
            || !(bytes.starts_with(b"# v2 git bundle\n") || bytes.starts_with(b"# v3 git bundle\n"))
        {
            return Err(RepositoryError::CloneFailed(
                "invalid or oversized Git bundle".into(),
            ));
        }
        use sha2::{Digest, Sha256};
        if format!("{:x}", Sha256::digest(&bytes)) != expected_sha256 {
            return Err(RepositoryError::CloneFailed(
                "offline bundle SHA-256 mismatch".into(),
            ));
        }
        let declared_objects = bundle_budget::check_pack_header(&bytes)
            .map_err(|message| RepositoryError::CloneFailed(message.into()))?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&snapshot)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        drop(bytes);
        let checkout = workspace.join(format!("r-{}", Uuid::new_v4().simple()));
        validate_checkout_budget(&checkout)?;
        fs::create_dir(&checkout)?;
        git_output(
            &checkout,
            &["init", "--quiet", "--template=", "--object-format=sha1"],
            "init bundle checkout",
        )?;
        // Unbundle reads a data file through Git's object importer; it does
        // not invoke file transport, remotes, hooks or an existing repository.
        let snapshot_text = snapshot
            .to_str()
            .ok_or_else(|| RepositoryError::CloneFailed("bundle path is not UTF-8".into()))?;
        git_output(
            &checkout,
            &[
                "-c",
                "fetch.fsckObjects=true",
                "bundle",
                "unbundle",
                snapshot_text,
            ],
            "import offline bundle",
        )?;
        // Git has already imported the objects. This is a logical-size
        // admission check before fsck and checkout, not a cap on resources
        // consumed by the importer or the inventory command itself.
        let objects = git_output(
            &checkout,
            &[
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname) %(objecttype) %(objectsize)",
            ],
            "inventory offline objects",
        )?;
        bundle_budget::check_object_inventory(&objects, declared_objects)
            .map_err(|message| RepositoryError::CloneFailed(message.into()))?;
        let commit = git_output(
            &checkout,
            &["rev-parse", "--verify", &format!("{revision}^{{commit}}")],
            "verify bundle commit",
        )?;
        let tree = git_output(
            &checkout,
            &["rev-parse", "--verify", &format!("{revision}^{{tree}}")],
            "verify bundle tree",
        )?;
        if !commit.eq_ignore_ascii_case(revision) || !tree.eq_ignore_ascii_case(expected_tree) {
            return Err(RepositoryError::CloneFailed(
                "offline bundle commit or tree mismatch".into(),
            ));
        }
        // Validate objects and reachability before any checkout. Incomplete,
        // corrupt and prerequisite-dependent bundles fail closed.
        git_output(
            &checkout,
            &["fsck", "--strict", "--no-reflogs", revision],
            "verify offline objects",
        )?;
        bundle_budget::check_checkout_tree(&checkout, revision)?;
        git_output(
            &checkout,
            &[
                "config",
                "--local",
                "remote.origin.url",
                &repository.clone_url,
            ],
            "record reviewed origin",
        )?;
        git_output(
            &checkout,
            &["checkout", "--detach", revision],
            "checkout offline commit",
        )?;
        let actual = git_output(
            &checkout,
            &["rev-parse", "--verify", "HEAD^{commit}"],
            "verify offline checkout",
        )?;
        if !actual.eq_ignore_ascii_case(revision) {
            return Err(RepositoryError::CloneFailed(
                "offline checkout pin mismatch".into(),
            ));
        }
        fs::remove_file(snapshot)?;
        let (manifest_files, detected_languages, inventory_truncated) =
            inventory_manifests(&checkout)?;
        Ok(RepositoryInspection {
            repository_url: repository.clone_url,
            owner: repository.owner,
            name: repository.name,
            commit_sha: actual,
            tree_sha: tree,
            checkout_path: checkout,
            manifest_files,
            detected_languages,
            inventory_truncated,
        })
    })();
    match result {
        Ok(inspection) => Ok(ScopedRepositoryInspection {
            inspection,
            workspace,
        }),
        Err(error) => {
            cleanup_failed_checkout(&workspace)?;
            Err(error)
        }
    }
}

/// Construct host Git with inherited/global configuration and hook-style helpers disabled.
/// Callers reading an unrelated URL should also run outside an untrusted checkout
/// to avoid local `.git/config` settings inherited from the current directory.
pub fn hardened_git_command() -> Command {
    let mut command = Command::new("git");
    // Highest-precedence native Git options block checkout-local fsmonitor
    // execution and unnecessary index caching in all host Git invocations.
    command.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.untrackedCache=false",
    ]);
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "https")
        // Do not permit inherited Git config/environment to inject host
        // filters, templates or external helper execution at clone time.
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_EXTERNAL_DIFF")
        .env_remove("GIT_TEMPLATE_DIR")
        // Parent-process worktree/object-directory overrides must not redirect
        // a reviewed source checkout to another untrusted repository.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_CEILING_DIRECTORIES")
        .env_remove("GIT_SSH")
        .env_remove("GIT_SSH_COMMAND");

    #[cfg(windows)]
    {
        // Git for Windows needs an explicit opt-in for pack and checkout paths
        // that exceed MAX_PATH. Keep it process-local: global config stays disabled.
        command.args(["-c", "core.longpaths=true"]);
        command.env("GIT_CONFIG_GLOBAL", "NUL");
    }

    #[cfg(not(windows))]
    command.env("GIT_CONFIG_GLOBAL", "/dev/null");

    command
}

fn git_output(
    repository_path: &Path,
    arguments: &[&str],
    command_name: &'static str,
) -> Result<String, RepositoryError> {
    let mut command = hardened_git_command();
    command.arg("-C").arg(repository_path).args(arguments);
    let output = git_process::run(
        &mut command,
        std::time::Duration::from_secs(120),
        git_process::MAX_STDOUT,
    )
    .map_err(RepositoryError::GitUnavailable)?;

    if !output.status.success() {
        return Err(RepositoryError::GitMetadataFailed {
            command: command_name,
            stderr: output_detail(&output),
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn output_detail(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if stderr.is_empty() {
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    } else {
        stderr
    }
}

fn is_valid_owner(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 39
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
}

fn is_valid_repository_name(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value.len() <= 100
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

fn inventory_manifests(
    repository_root: &Path,
) -> Result<(Vec<String>, Vec<String>, bool), RepositoryError> {
    let mut manifests = Vec::new();
    let mut visited_files = 0usize;
    let mut truncated = false;

    walk_manifests(
        repository_root,
        repository_root,
        0,
        &mut visited_files,
        &mut manifests,
        &mut truncated,
    )?;

    manifests.sort();

    let mut languages = Vec::new();
    for manifest in &manifests {
        let file_name = Path::new(manifest)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default();

        let language = match file_name {
            "Cargo.toml" => Some("rust"),
            "package.json" => Some("javascript"),
            "tsconfig.json" => Some("typescript"),
            "pyproject.toml" | "requirements.txt" => Some("python"),
            "go.mod" => Some("go"),
            "pom.xml" | "build.gradle" | "build.gradle.kts" => Some("java"),
            "composer.json" => Some("php"),
            "Gemfile" => Some("ruby"),
            "mix.exs" => Some("elixir"),
            _ if file_name.ends_with(".csproj") => Some("csharp"),
            _ => None,
        };

        if let Some(language) = language
            && !languages.iter().any(|existing| existing == language)
        {
            languages.push(language.to_owned());
        }
    }

    languages.sort();
    Ok((manifests, languages, truncated))
}

fn walk_manifests(
    root: &Path,
    current: &Path,
    depth: usize,
    visited_files: &mut usize,
    manifests: &mut Vec<String>,
    truncated: &mut bool,
) -> Result<(), RepositoryError> {
    if depth > MAX_INVENTORY_DEPTH {
        *truncated = true;
        return Ok(());
    }
    if *visited_files > MAX_INVENTORY_FILES {
        return Ok(());
    }

    let mut entries = fs::read_dir(current)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let file_type = entry.file_type()?;
        let name = entry.file_name();
        let name = name.to_string_lossy();

        if file_type.is_symlink() || name == ".git" || should_skip_directory(&name) {
            continue;
        }

        let path = entry.path();
        if file_type.is_dir() {
            walk_manifests(root, &path, depth + 1, visited_files, manifests, truncated)?;
            if *visited_files > MAX_INVENTORY_FILES {
                break;
            }
        } else if file_type.is_file() {
            *visited_files += 1;
            if *visited_files > MAX_INVENTORY_FILES {
                *truncated = true;
                break;
            }

            if is_manifest_name(&name) {
                let relative = path
                    .strip_prefix(root)
                    .expect("walked path is within repository root")
                    .to_string_lossy()
                    .replace('\\', "/");
                manifests.push(relative);
            }
        }
    }

    Ok(())
}

fn should_skip_directory(name: &str) -> bool {
    matches!(
        name,
        "node_modules" | "vendor" | "target" | "dist" | ".next" | ".venv" | "__pycache__"
    )
}

fn is_manifest_name(name: &str) -> bool {
    matches!(
        name,
        "Cargo.toml"
            | "package.json"
            | "tsconfig.json"
            | "pyproject.toml"
            | "requirements.txt"
            | "go.mod"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
            | "composer.json"
            | "Gemfile"
            | "mix.exs"
    ) || name.ends_with(".csproj")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn canonical_native_stage_workspace_uses_git_compatible_disk_path() {
        let root = std::env::temp_dir().join(format!("composer-git-path-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let canonical = root.canonicalize().unwrap();
        let compatible = git_workspace_path(&canonical).unwrap();
        let canonical_same = compatible.canonicalize().unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(canonical_same, canonical);
        assert!(
            matches!(compatible.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_))),
            "{compatible:?}"
        );
    }

    // Exact approved public source; opt-in because this exercises live Git HTTPS.
    #[cfg(windows)]
    #[test]
    #[ignore = "requires live public GitHub HTTPS"]
    fn live_deep_windows_checkout_verifies_pinned_revision() {
        let root = std::env::temp_dir().join(format!("composer-keep-{}", Uuid::new_v4()));
        // Match H8: 194 UTF-16 code units before the .git/objects/pack suffix.
        use std::os::windows::ffi::OsStrExt;
        let prefix_len = root.as_os_str().encode_wide().count();
        let checkout_suffix =
            "jstransformer-escape-html-00000000-0000-0000-0000-000000000000".len();
        let padding = 194usize
            .checked_sub(prefix_len + checkout_suffix + 2)
            .expect("short test temp root");
        let workspace = root.join("x".repeat(padding));
        fs::create_dir_all(&workspace).unwrap();
        let canonical = workspace.canonicalize().unwrap();
        let result = acquire_and_inspect_revision(
            "https://github.com/jstransformers/jstransformer-escape-html.git",
            &canonical,
            Some("0f03a5e07c889b5543442b22e214e0fb50174ae6"),
        );
        fs::remove_dir_all(&root).unwrap();
        let inspected = result.expect("deep checkout must acquire the exact pinned source");
        assert_eq!(
            inspected.commit_sha,
            "0f03a5e07c889b5543442b22e214e0fb50174ae6"
        );
        assert_eq!(
            inspected.tree_sha,
            "e637d641318a444ceb772c0544953e4c57ab2a3c"
        );
        assert!(!inspected.inventory_truncated);
    }

    // No network is required: the path budget is checked before spawning Git.
    #[cfg(windows)]
    #[test]
    fn deep_persistent_acquisition_is_refused_before_git() {
        use std::os::windows::ffi::OsStrExt;
        let root = std::env::temp_dir().join(format!("composer-path-red-{}", Uuid::new_v4()));
        let suffix = "gcd-calculator-00000000-0000-0000-0000-000000000000";
        let count = root.as_os_str().encode_wide().count();
        let padding = 252usize.checked_sub(count + suffix.len() + 2).unwrap();
        let workspace = root.join("x".repeat(padding));
        fs::create_dir_all(&workspace).unwrap();
        let result = acquire_and_inspect_revision(
            "https://github.com/NitroBrain/gcd-calculator.git",
            &workspace.canonicalize().unwrap(),
            Some("892bcc0189c97f77c231faae8b6401d76864f1b9"),
        );
        let cleanup = fs::remove_dir_all(&root);
        assert!(cleanup.is_ok(), "fixture cleanup failed: {cleanup:?}");
        assert!(
            matches!(result, Err(RepositoryError::CheckoutPathTooLong { .. })),
            "deep persistent workspace must fail before Git: {result:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires live public GitHub HTTPS; static acquisition only"]
    fn live_scoped_pinned_acquisitions_are_unique_and_cleaned() {
        use std::os::windows::ffi::OsStrExt;
        const PY: &str = "https://github.com/NitroBrain/gcd-calculator.git";
        const PY_PIN: &str = "892bcc0189c97f77c231faae8b6401d76864f1b9";
        const JS: &str = "https://github.com/trekhleb/javascript-algorithms.git";
        const JS_PIN: &str = "85293e3e2b88f4d2ce330d956b139cf628aa1e82";
        let (first, second) = std::thread::scope(|scope| {
            let a = scope.spawn(|| acquire_scoped_revision(PY, PY_PIN).unwrap());
            let b = scope.spawn(|| acquire_scoped_revision(PY, PY_PIN).unwrap());
            (a.join().unwrap(), b.join().unwrap())
        });
        let first_path = first.checkout_path.clone();
        let second_path = second.checkout_path.clone();
        assert_ne!(first_path, second_path);
        for acquired in [&first, &second] {
            assert_eq!(acquired.commit_sha, PY_PIN);
            assert_eq!(
                acquired.tree_sha,
                "45e87d592f6b5fffee64d62042b67aa8ef423047"
            );
            assert!(!acquired.inventory_truncated);
            assert!(
                acquired.checkout_path.as_os_str().encode_wide().count() <= MAX_CHECKOUT_PATH_UNITS
            );
            let bytes = fs::read(acquired.checkout_path.join("src/gcd_calculator/gcd.py")).unwrap();
            let blob = git_output(
                &acquired.checkout_path,
                &["hash-object", "src/gcd_calculator/gcd.py"],
                "hash fixture",
            )
            .unwrap();
            let expected = git_output(
                &acquired.checkout_path,
                &["rev-parse", "HEAD:src/gcd_calculator/gcd.py"],
                "blob identity",
            )
            .unwrap();
            assert_eq!(blob, expected);
            assert!(!bytes.is_empty());
            println!(
                "PYTHON_PIN {} TREE {} PATH_UNITS {} BLOB {}",
                acquired.commit_sha,
                acquired.tree_sha,
                acquired.checkout_path.as_os_str().encode_wide().count(),
                blob
            );
        }
        first.close().unwrap();
        assert!(!first_path.parent().unwrap().exists());
        assert!(second_path.is_dir());
        drop(second);
        assert!(!second_path.parent().unwrap().exists());

        let js = acquire_scoped_revision(JS, JS_PIN).unwrap();
        let js_path = js.checkout_path.clone();
        assert_eq!(js.commit_sha, JS_PIN);
        assert!(!js.inventory_truncated);
        let entry = "src/algorithms/math/is-power-of-two/isPowerOfTwo.js";
        let blob = git_output(&js_path, &["hash-object", entry], "hash fixture").unwrap();
        let expected = git_output(
            &js_path,
            &["rev-parse", &format!("HEAD:{entry}")],
            "blob identity",
        )
        .unwrap();
        assert_eq!(blob, expected);
        println!(
            "JAVASCRIPT_PIN {} TREE {} PATH_UNITS {} BLOB {}",
            js.commit_sha,
            js.tree_sha,
            js_path.as_os_str().encode_wide().count(),
            blob
        );
        js.close().unwrap();
        assert!(!js_path.parent().unwrap().exists());
        println!("THREE_SCOPED_ACQUISITIONS_AND_CLEANUP_VERIFIED");
    }

    #[test]
    #[ignore = "requires public GitHub HTTPS; deliberately fails pinned fetch, no source execution"]
    fn live_failed_pinned_fetch_leaves_no_scoped_workspace() {
        // Run alone in a dedicated process with a private temp root supplied
        // by the harness. The clone succeeds, then the impossible pin fails.
        let root = std::env::temp_dir();
        assert!(root.join("composer-cleanup-test-marker").is_file());
        let inventory = || {
            fs::read_dir(&root)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect::<std::collections::BTreeSet<_>>()
        };
        let before = inventory();
        let result = acquire_scoped_revision(
            "https://github.com/NitroBrain/gcd-calculator.git",
            "0000000000000000000000000000000000000000",
        );
        assert!(
            matches!(
                &result,
                Err(RepositoryError::GitMetadataFailed {
                    command: "fetch pinned commit",
                    ..
                })
            ),
            "expected pinned fetch failure after clone: {result:?}"
        );
        assert_eq!(inventory(), before, "failed fetch leaked a workspace");
        println!("FAILED_PINNED_FETCH_CLEANUP_VERIFIED");
    }

    #[test]
    fn failed_checkout_cleanup_accepts_absent_and_removes_partial_tree() {
        let root = std::env::temp_dir().join(format!("composer-cleanup-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let checkout = root.join("partial");
        cleanup_failed_checkout(&checkout).unwrap();
        fs::create_dir(&checkout).unwrap();
        fs::write(checkout.join("partial-pack"), b"fixture").unwrap();
        cleanup_failed_checkout(&checkout).unwrap();
        assert!(!checkout.exists());
        cleanup_failed_checkout(&checkout).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn exact_revision_acquisition_recovers_observed_rpc_timeout_once() {
        let mut attempts = 0;
        let mut delays = 0;
        let result = recover_pinned_acquisition(
            true,
            || {
                attempts += 1;
                if attempts == 1 {
                    Err(RepositoryError::CloneFailed(
                        "Cloning into 'scratch'...\nerror: RPC failed; curl 28 Failed to connect to github.com:443 after 21280 ms: Could not connect to server\nfatal: expected flush after ref listing".into(),
                    ))
                } else {
                    Ok("fresh exact revision")
                }
            },
            || delays += 1,
        );
        assert_eq!(result.unwrap(), "fresh exact revision");
        assert_eq!((attempts, delays), (2, 1));
    }

    #[test]
    fn pinned_fetch_transport_recovery_is_bounded() {
        let mut attempts = 0;
        let result = recover_pinned_acquisition(
            true,
            || {
                attempts += 1;
                Err::<(), _>(RepositoryError::GitMetadataFailed {
                    command: "fetch pinned commit",
                    stderr: "error: RPC failed; curl 56 Recv failure".into(),
                })
            },
            || {},
        );
        assert!(matches!(
            result,
            Err(RepositoryError::GitMetadataFailed { .. })
        ));
        assert_eq!(attempts, 2);
    }

    #[test]
    fn acquisition_recovery_refuses_unpinned_and_permanent_failures() {
        for (pinned, detail) in [
            (false, "error: RPC failed; curl 28 Operation timed out"),
            (true, "error: RPC failed; curl 60 SSL certificate problem"),
            (true, "error: RPC failed; curl 22 HTTP 401"),
            (true, "fatal: repository not found"),
            (true, "checked-out commit does not match requested pin"),
            (
                true,
                "remote: error: RPC failed; curl 28 Operation timed out",
            ),
        ] {
            let mut attempts = 0;
            let result = recover_pinned_acquisition(
                pinned,
                || {
                    attempts += 1;
                    Err::<(), _>(RepositoryError::CloneFailed(detail.into()))
                },
                || panic!("nonretryable failure"),
            );
            assert!(result.is_err());
            assert_eq!(attempts, 1, "{detail}");
        }
        let mut attempts = 0;
        let result = recover_pinned_acquisition(
            true,
            || {
                attempts += 1;
                Err::<(), _>(RepositoryError::WorkspaceIo(std::io::Error::other(
                    "cleanup failed",
                )))
            },
            || panic!("cleanup failure cannot retry"),
        );
        assert!(result.is_err());
        assert_eq!(attempts, 1);
    }

    #[test]
    fn offline_bundle_import_verifies_exact_tree_and_cleans_scratch() {
        let base = std::env::temp_dir().join(format!("composer-bundle-{}", Uuid::new_v4()));
        fs::create_dir(&base).unwrap();
        let fixture = base.join("authored");
        fs::create_dir(&fixture).unwrap();
        git_output(
            &fixture,
            &["init", "--quiet", "--template="],
            "fixture init",
        )
        .unwrap();
        fs::write(fixture.join("package.json"), br#"{"name":"owned-fixture"}"#).unwrap();
        fs::write(fixture.join("index.js"), b"// first-party static fixture\n").unwrap();
        git_output(
            &fixture,
            &["add", "--", "package.json", "index.js"],
            "fixture add",
        )
        .unwrap();
        git_output(
            &fixture,
            &[
                "-c",
                "user.name=Composer Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "owned static fixture",
            ],
            "fixture commit",
        )
        .unwrap();
        let pin = git_output(&fixture, &["rev-parse", "HEAD"], "fixture pin").unwrap();
        let tree = git_output(&fixture, &["rev-parse", "HEAD^{tree}"], "fixture tree").unwrap();
        let bundle = base.join("source.bundle");
        git_output(
            &fixture,
            &["bundle", "create", bundle.to_str().unwrap(), "HEAD"],
            "fixture bundle",
        )
        .unwrap();
        let url = "https://github.com/example/owned-fixture.git";
        use sha2::{Digest, Sha256};
        let digest = format!("{:x}", Sha256::digest(fs::read(&bundle).unwrap()));
        assert!(acquire_scoped_bundle(url, &pin, &tree, &"0".repeat(64), &bundle).is_err());
        let acquired = acquire_scoped_bundle(url, &pin, &tree, &digest, &bundle).unwrap();
        assert_eq!(acquired.commit_sha, pin);
        assert_eq!(acquired.tree_sha, tree);
        assert_eq!(acquired.repository_url, url);
        assert_eq!(acquired.manifest_files, ["package.json"]);
        assert_eq!(
            fs::read(acquired.checkout_path.join("index.js")).unwrap(),
            b"// first-party static fixture\n"
        );
        let scratch = acquired.checkout_path.parent().unwrap().to_path_buf();
        acquired.close().unwrap();
        assert!(!scratch.exists());
        assert!(acquire_scoped_bundle(url, &pin, &"0".repeat(40), &digest, &bundle).is_err());
        assert!(acquire_scoped_bundle(url, &"0".repeat(40), &tree, &digest, &bundle).is_err());
        assert!(
            acquire_scoped_bundle(
                "https://example.invalid/repo",
                &pin,
                &tree,
                &digest,
                &bundle
            )
            .is_err()
        );
        // A matching digest is not sufficient for admitting excessive pack
        // counts. Refuse the header before invoking Git's object importer.
        let mut excessive = fs::read(&bundle).unwrap();
        let pack = excessive.windows(2).position(|p| p == b"\n\n").unwrap() + 2;
        excessive[pack + 8..pack + 12].copy_from_slice(&100_001_u32.to_be_bytes());
        let excessive_path = base.join("excessive.bundle");
        let excessive_digest = format!("{:x}", Sha256::digest(&excessive));
        fs::write(&excessive_path, excessive).unwrap();
        let failure = acquire_scoped_bundle(url, &pin, &tree, &excessive_digest, &excessive_path)
            .expect_err("excessive object count must fail before import");
        assert!(matches!(failure, RepositoryError::CloneFailed(ref detail)
            if detail == "offline bundle pack object count exceeds budget"));
        let corrupt = base.join("corrupt.bundle");
        let mut bytes = fs::read(&bundle).unwrap();
        bytes.truncate(bytes.len() - 12);
        fs::write(&corrupt, bytes).unwrap();
        let corrupt_digest = format!("{:x}", Sha256::digest(fs::read(&corrupt).unwrap()));
        assert!(acquire_scoped_bundle(url, &pin, &tree, &digest, &corrupt).is_err());
        assert!(acquire_scoped_bundle(url, &pin, &tree, &corrupt_digest, &corrupt).is_err());
        assert!(acquire_scoped_bundle(url, &pin, &tree, &digest, &fixture).is_err());
        // A real, authored large blob must be refused even when all Git and
        // bundle identities are valid. No application source is executed.
        let large = fs::File::create(fixture.join("large.bin")).unwrap();
        large.set_len(bundle_budget::MAX_OBJECT_BYTES + 1).unwrap();
        drop(large);
        git_output(&fixture, &["add", "--", "large.bin"], "add large fixture").unwrap();
        git_output(
            &fixture,
            &[
                "-c",
                "user.name=Composer Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "owned large fixture",
            ],
            "commit large fixture",
        )
        .unwrap();
        let large_pin = git_output(&fixture, &["rev-parse", "HEAD"], "large pin").unwrap();
        let large_tree = git_output(&fixture, &["rev-parse", "HEAD^{tree}"], "large tree").unwrap();
        let large_bundle = base.join("large.bundle");
        git_output(
            &fixture,
            &["bundle", "create", large_bundle.to_str().unwrap(), "HEAD"],
            "large bundle",
        )
        .unwrap();
        let large_digest = format!("{:x}", Sha256::digest(fs::read(&large_bundle).unwrap()));
        let failure =
            acquire_scoped_bundle(url, &large_pin, &large_tree, &large_digest, &large_bundle)
                .expect_err("oversized logical object must fail before checkout");
        assert!(matches!(failure, RepositoryError::CloneFailed(ref detail)
            if detail == "offline Git object exceeds logical size budget"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn repeated_blob_paths_refused_before_offline_checkout() {
        use sha2::{Digest, Sha256};
        let base =
            std::env::temp_dir().join(format!("composer-checkout-budget-{}", Uuid::new_v4()));
        fs::create_dir(&base).unwrap();
        let fixture = base.join("owned");
        fs::create_dir(&fixture).unwrap();
        git_output(
            &fixture,
            &["init", "--quiet", "--template=", "--object-format=sha1"],
            "fixture init",
        )
        .unwrap();
        let file = fs::File::create(fixture.join("owned.bin")).unwrap();
        file.set_len(bundle_budget::MAX_OBJECT_BYTES).unwrap();
        drop(file);
        let oid = git_output(
            &fixture,
            &["hash-object", "-w", "owned.bin"],
            "fixture blob",
        )
        .unwrap();
        // Populate only the authored index: no expanded duplicate files are
        // written to disk, and no source is executed.
        for i in 0..17 {
            let entry = format!("100644,{oid},copy-{i}.bin");
            git_output(
                &fixture,
                &["update-index", "--add", "--cacheinfo", &entry],
                "fixture index",
            )
            .unwrap();
        }
        git_output(
            &fixture,
            &[
                "-c",
                "user.name=Composer Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "owned repeated blob fixture",
            ],
            "fixture commit",
        )
        .unwrap();
        let pin = git_output(&fixture, &["rev-parse", "HEAD"], "fixture pin").unwrap();
        let tree = git_output(&fixture, &["rev-parse", "HEAD^{tree}"], "fixture tree").unwrap();
        let bundle = base.join("source.bundle");
        git_output(
            &fixture,
            &["bundle", "create", bundle.to_str().unwrap(), "HEAD"],
            "fixture bundle",
        )
        .unwrap();
        let digest = format!("{:x}", Sha256::digest(fs::read(&bundle).unwrap()));
        let error = acquire_scoped_bundle(
            "https://github.com/example/owned-fixture.git",
            &pin,
            &tree,
            &digest,
            &bundle,
        )
        .expect_err("checkout expansion must be refused");
        assert!(
            matches!(error, RepositoryError::CloneFailed(ref detail)
            if detail == "offline checkout exceeds aggregate blob size budget"),
            "{error:?}"
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn hardened_git_command_blocks_inherited_host_execution_settings() {
        use std::ffi::OsStr;
        let command = hardened_git_command();
        for name in [
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_PARAMETERS",
            "GIT_EXTERNAL_DIFF",
            "GIT_TEMPLATE_DIR",
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_COMMON_DIR",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_CEILING_DIRECTORIES",
            "GIT_SSH_COMMAND",
        ] {
            let entry = command
                .get_envs()
                .find(|(key, _)| *key == OsStr::new(name))
                .unwrap_or_else(|| panic!("{name} has no explicit environment policy"));
            assert!(entry.1.is_none(), "{name} was not removed");
        }
        let allow = command
            .get_envs()
            .find(|(key, _)| *key == OsStr::new("GIT_ALLOW_PROTOCOL"))
            .and_then(|(_, value)| value);
        assert_eq!(allow, Some(OsStr::new("https")));
        let args = command
            .get_args()
            .map(|item| item.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-c", "core.fsmonitor=false"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-c", "core.untrackedCache=false"])
        );
    }

    #[test]
    fn host_git_metadata_overrides_checkout_fsmonitor_cross_platform() {
        let base = std::env::temp_dir().join(format!("composer-host-git-{}", Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        let init = Command::new("git")
            .arg("-C")
            .arg(&base)
            .args(["init", "-q"])
            .output()
            .unwrap();
        assert!(init.status.success());
        let config = Command::new("git")
            .arg("-C")
            .arg(&base)
            .args(["config", "core.fsmonitor", "true"])
            .output()
            .unwrap();
        assert!(config.status.success());
        let checked = hardened_git_command()
            .arg("-C")
            .arg(&base)
            .args(["config", "--get", "core.fsmonitor"])
            .output()
            .unwrap();
        assert!(checked.status.success());
        assert_eq!(String::from_utf8_lossy(&checked.stdout).trim(), "false");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn parses_canonical_github_https_url() {
        let repository = GitHubRepository::parse("https://github.com/example/project.git")
            .expect("URL should be accepted");

        assert_eq!(repository.owner, "example");
        assert_eq!(repository.name, "project");
        assert_eq!(
            repository.clone_url,
            "https://github.com/example/project.git"
        );
    }

    #[test]
    fn normalizes_trailing_slash() {
        let repository = GitHubRepository::parse("https://github.com/example/project/")
            .expect("URL should be accepted");

        assert_eq!(
            repository.clone_url,
            "https://github.com/example/project.git"
        );
    }

    #[test]
    fn rejects_non_github_hosts() {
        assert!(matches!(
            GitHubRepository::parse("https://gitlab.com/example/project"),
            Err(RepositoryError::InvalidGitHubUrl)
        ));
    }

    #[test]
    fn rejects_nested_repository_paths() {
        assert!(matches!(
            GitHubRepository::parse("https://github.com/example/project/tree/main"),
            Err(RepositoryError::InvalidGitHubUrl)
        ));
    }

    #[test]
    fn rejects_non_https_and_authenticated_urls() {
        for url in [
            "http://github.com/example/project",
            "ssh://git@github.com/example/project.git",
            "https://user@github.com/example/project",
        ] {
            assert!(matches!(
                GitHubRepository::parse(url),
                Err(RepositoryError::InvalidGitHubUrl)
            ));
        }
    }

    #[test]
    fn inventory_reports_depth_limit_and_continues_other_branches() {
        let root = std::env::temp_dir().join(format!("composer-inventory-{}", Uuid::new_v4()));
        let mut deep = root.join("a-deep");
        for _ in 0..MAX_INVENTORY_DEPTH {
            deep.push("nested");
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("Cargo.toml"), "").unwrap();
        let shallow = root.join("z-shallow");
        fs::create_dir_all(&shallow).unwrap();
        fs::write(shallow.join("package.json"), "{}").unwrap();
        let result = inventory_manifests(&root);
        fs::remove_dir_all(&root).unwrap();
        let (manifests, languages, truncated) = result.unwrap();
        assert!(truncated);
        assert_eq!(manifests, ["z-shallow/package.json"]);
        assert_eq!(languages, ["javascript"]);
    }

    #[test]
    fn recognizes_supported_manifest_names() {
        for manifest in [
            "Cargo.toml",
            "package.json",
            "pyproject.toml",
            "go.mod",
            "project.csproj",
        ] {
            assert!(
                is_manifest_name(manifest),
                "{manifest} should be recognized"
            );
        }
    }

    #[test]
    fn skips_generated_and_dependency_directories() {
        assert!(should_skip_directory("node_modules"));
        assert!(should_skip_directory("target"));
        assert!(!should_skip_directory("src"));
    }
}
