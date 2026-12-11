//! Reuse an independent GitHub Rust library through Cargo's native pinned
//! Git dependency resolver. No algorithm rewriting, no host-side build.
//! Cargo caches must be provisioned beforehand using cargo fetch; the source
//! is executed only by Composer's existing isolated offline Docker verifier.
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
    time::Instant,
};

use composer_repository::GitHubRepository;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    VerifiedRustError,
    reviewed::validate_contract_test,
    verified::{
        copy_bounded_target_with_workspace_member, docker_build_with_git_cache,
        inspect_local_image_id, nonroot_container_user,
    },
};

const GIT_EVIDENCE: &str = "composer-upstream-git-evidence.json";

const RUSTLS_PUBLIC_FIXTURE_COMMIT: &str = "bd95fd9bdfe9d6e42b62d38e9e6ef38ac0f10608";
const RUSTLS_PUBLIC_FIXTURE_TREE: &str = "b42c258742023dde0c447979ee72349f92c2006c";

/// Allow only the already-public certificate and binary test fixtures of the
/// exact frozen Rustls checkout. No untracked or modified user data is copied.
fn copy_pinned_rustls_test_fixtures(
    original: &Path,
    staged: &Path,
) -> Result<&'static str, VerifiedRustError> {
    // Reuse the existing hardened Git reader; do not invoke host-side
    // fsmonitor/filter helpers from untrusted checkout-local Git configuration.
    reject_host_git_filter_commands(original)?;
    let git = |args: &[&str]| git_read(original, args);
    let head = git(&["rev-parse", "HEAD"])?;
    if head != RUSTLS_PUBLIC_FIXTURE_COMMIT {
        return Err(VerifiedRustError::Unsafe(
            "Rustls fixture import requires its exact frozen Git commit".into(),
        ));
    }
    let tree = git(&["rev-parse", "HEAD:test-ca"])?;
    if tree.as_str() != RUSTLS_PUBLIC_FIXTURE_TREE {
        return Err(VerifiedRustError::Unsafe(
            "Rustls test CA tree differs from reviewed public Git objects".into(),
        ));
    }
    let changed = git(&[
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--",
        "test-ca",
        "rustls/src/testdata",
        "rustls/tests/data",
        "fuzz/corpus/message",
    ])?;
    if !changed.is_empty() {
        return Err(VerifiedRustError::Unsafe(
            "modified or untracked pinned Rustls test fixtures are not allowed".into(),
        ));
    }
    let source_dir = original.join("test-ca");
    let source_meta = fs::symlink_metadata(&source_dir)?;
    if !source_meta.is_dir() || source_meta.file_type().is_symlink() {
        return Err(VerifiedRustError::Unsafe(
            "Rustls test CA root is unsafe".into(),
        ));
    }
    let canonical_dir = source_dir.canonicalize()?;
    let entries = git(&["ls-tree", "-r", "-z", "HEAD", "--", "test-ca"])?;
    let mut count = 0_usize;
    let mut total = 0_u64;
    for entry in entries
        .as_bytes()
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let record = std::str::from_utf8(entry)
            .map_err(|_| VerifiedRustError::Unsafe("non-UTF8 Rustls fixture path".into()))?;
        let (object, path) = record
            .split_once('\t')
            .ok_or_else(|| VerifiedRustError::Unsafe("invalid Git fixture tree record".into()))?;
        if !object.starts_with("100644 blob ") {
            return Err(VerifiedRustError::Unsafe(
                "symlink or executable in reviewed Rustls fixture tree".into(),
            ));
        }
        let relative = Path::new(path);
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
            || !path.starts_with("test-ca/")
            || !matches!(
                relative.extension().and_then(|ext| ext.to_str()),
                Some("cert" | "chain" | "der" | "fullchain" | "key" | "md" | "pem")
            )
        {
            return Err(VerifiedRustError::Unsafe(
                "unexpected test CA fixture path or file extension".into(),
            ));
        }
        let source = original.join(relative);
        let meta = fs::symlink_metadata(&source)?;
        if !meta.is_file()
            || meta.file_type().is_symlink()
            || !source.canonicalize()?.starts_with(&canonical_dir)
        {
            return Err(VerifiedRustError::Unsafe(
                "Rustls public fixture is no longer a regular tracked file".into(),
            ));
        }
        // Do not trust index flags such as assume-unchanged as evidence that
        // checkout bytes match the reviewed Git tree object.
        if git(&["hash-object", "--no-filters", "--", path])?
            != object.trim_start_matches("100644 blob ")
        {
            return Err(VerifiedRustError::Unsafe(
                "Rustls public test fixture bytes differ from pinned Git blob".into(),
            ));
        }
        count += 1;
        total += meta.len();
        if count > 200 || total > 512 * 1024 {
            return Err(VerifiedRustError::Unsafe(
                "public test CA fixture count or total size exceeded".into(),
            ));
        }
        let destination = staged.join(relative);
        fs::create_dir_all(destination.parent().ok_or_else(|| {
            VerifiedRustError::Unsafe("Rustls fixture destination missing parent".into())
        })?)?;
        fs::copy(source, destination)?;
    }
    if count < 100 {
        return Err(VerifiedRustError::Unsafe(
            "reviewed Rustls test CA fixture set was incomplete".into(),
        ));
    }

    // Rustls' full-scope tests use pinned binary vectors and a checked-in
    // fuzz corpus. The generic copier still excludes arbitrary binary files;
    // only these three reviewed Git trees are eligible for staging.
    for (directory, expected_tree, expected_count, max_files, max_bytes) in [
        (
            "rustls/src/testdata",
            "303a8ed419e6d11d6afdb804872a3365f980a12a",
            19_usize,
            24_usize,
            64 * 1024_u64,
        ),
        (
            "rustls/tests/data",
            "618385f9ab2292bf918fcb610afd3016165db536",
            3_usize,
            24_usize,
            64 * 1024_u64,
        ),
        (
            "fuzz/corpus/message",
            "de92d93a709629828d1fdb21f58df11588216ada",
            502_usize,
            512_usize,
            1024 * 1024_u64,
        ),
    ] {
        let tree_ref = format!("HEAD:{directory}");
        let actual_tree = git(&["rev-parse", &tree_ref])?;
        if actual_tree.as_str() != expected_tree {
            return Err(VerifiedRustError::Unsafe(
                "Rustls binary fixture tree differs from reviewed public Git objects".into(),
            ));
        }
        let source_dir = original.join(directory);
        let source_meta = fs::symlink_metadata(&source_dir)?;
        if !source_meta.is_dir() || source_meta.file_type().is_symlink() {
            return Err(VerifiedRustError::Unsafe(
                "Rustls binary fixture directory is unsafe".into(),
            ));
        }
        let canonical_dir = source_dir.canonicalize()?;
        let entries = git(&["ls-tree", "-r", "-z", "HEAD", "--", directory])?;
        let mut fixture_count = 0_usize;
        let mut fixture_bytes = 0_u64;
        for entry in entries
            .as_bytes()
            .split(|&byte| byte == 0)
            .filter(|entry| !entry.is_empty())
        {
            let record = std::str::from_utf8(entry)
                .map_err(|_| VerifiedRustError::Unsafe("non-UTF8 Rustls fixture path".into()))?;
            let (object, path) = record.split_once('\t').ok_or_else(|| {
                VerifiedRustError::Unsafe("invalid Rustls fixture Git tree record".into())
            })?;
            let relative = Path::new(path);
            if !object.starts_with("100644 blob ")
                || !path.starts_with(&format!("{directory}/"))
                || relative
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
                || !matches!(
                    relative.extension().and_then(|ext| ext.to_str()),
                    Some("bin" | "der")
                )
            {
                return Err(VerifiedRustError::Unsafe(
                    "unreviewed, executable, or unsafe Rustls binary fixture".into(),
                ));
            }
            let source = original.join(relative);
            let meta = fs::symlink_metadata(&source)?;
            if !meta.is_file()
                || meta.file_type().is_symlink()
                || !source.canonicalize()?.starts_with(&canonical_dir)
            {
                return Err(VerifiedRustError::Unsafe(
                    "Rustls binary fixture is not a regular tracked file".into(),
                ));
            }
            // Match actual bytes to the exact tracked blob, even if Git's
            // index was manipulated to hide a modified fuzz input.
            if git(&["hash-object", "--no-filters", "--", path])?
                != object.trim_start_matches("100644 blob ")
            {
                return Err(VerifiedRustError::Unsafe(
                    "Rustls public binary bytes differ from pinned Git blob".into(),
                ));
            }
            fixture_count += 1;
            fixture_bytes += meta.len();
            if fixture_count > max_files || fixture_bytes > max_bytes {
                return Err(VerifiedRustError::Unsafe(
                    "Rustls binary fixture count or size exceeded".into(),
                ));
            }
            let destination = staged.join(relative);
            if destination.exists() {
                return Err(VerifiedRustError::Unsafe(
                    "Rustls binary fixture would overwrite a staged file".into(),
                ));
            }
            fs::create_dir_all(destination.parent().ok_or_else(|| {
                VerifiedRustError::Unsafe("Rustls binary fixture destination missing parent".into())
            })?)?;
            fs::copy(source, destination)?;
        }
        if fixture_count != expected_count {
            return Err(VerifiedRustError::Unsafe(
                "reviewed Rustls binary fixture set is incomplete".into(),
            ));
        }
    }
    Ok(RUSTLS_PUBLIC_FIXTURE_TREE)
}

#[derive(Debug, Clone)]
pub struct UpstreamGitOptions {
    pub target_root: PathBuf,
    pub output_root: PathBuf,
    /// Clone of an independently reviewed GitHub Rust repository.
    pub upstream_checkout: PathBuf,
    pub upstream_repository: String,
    /// Exact, independently reviewed 40-hex Git commit.
    pub upstream_commit: String,
    /// Package name declared in the upstream Git Cargo.toml.
    pub package: String,
    /// Existing upstream public API path relative to crate root.
    pub public_symbol: String,
    /// Target-facing name used in target-owned contract tests.
    pub target_alias: String,
    /// Optional independently reviewed target API signature; typed glue only.
    pub target_signature: Option<String>,
    /// Infer only a top-level public fn(&str[, &str...]) -> String from the pinned checkout.
    pub infer_owned_string_signature: bool,
    pub contract_test: PathBuf,
    pub registry_cache: PathBuf,
    /// Cargo's pre-fetched git/ directory only (never entire Cargo home).
    pub git_cache: PathBuf,
    pub license_reviewed: bool,
    /// Optional trusted OpenPGP signer fingerprint (40 or 64 hex).
    /// Requiring it rejects unsigned or untrusted upstream commits.
    pub required_signer_fingerprint: Option<String>,
    /// Explicitly test all library and integration tests, excluding third-party
    /// benchmarks/examples/binaries. Never automatically lower verification.
    pub contract_focused: bool,
    /// Opt-in: add a library facade to a genuine binary-only Cargo package.
    /// Reuses reviewed upstream Rust; does not modify original src/main.rs.
    pub allow_binary_library_adapter: bool,
    /// Explicit relative member dir under an existing virtual Cargo workspace.
    pub target_member_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpstreamGitResult {
    pub output_root: PathBuf,
    pub package: String,
    pub public_symbol: String,
    pub target_alias: String,
    pub target_signature: Option<String>,
    pub inferred_owned_string_signature: bool,
    pub upstream_repository: String,
    pub upstream_commit: String,
    pub lockfile_git_commit_verified: bool,
    pub source_checkout_commit_verified: bool,
    pub source_license_sha256: String,
    /// Immutable Git tree object of the independently reviewed upstream commit.
    pub reviewed_source_tree_oid: String,
    /// Blob object ID independently checked against the clean checkout.
    pub reviewed_manifest_blob_oid: String,
    pub reviewed_license_blob_oid: String,
    pub source_git_objects_verified: bool,
    /// True only when an explicitly required signature was verified by Git.
    pub source_commit_signature_verified: bool,
    pub verified_signer_fingerprint: Option<String>,
    pub original_target_unchanged: bool,
    pub offline_tests_passed: bool,
    /// Explicit verification scope; not equivalent to passing --all-targets.
    pub verification_scope: String,
    pub evidence_path: PathBuf,
    pub elapsed_seconds: f64,
}

/// Exact workspace member directories are copied through the existing
/// bounded, symlink-safe snapshot. Cargo glob patterns and traversal refuse
/// integration rather than silently omitting members.
pub(crate) fn workspace_member_roots(
    cargo: &toml::Value,
) -> Result<Vec<String>, VerifiedRustError> {
    let Some(workspace) = cargo.get("workspace") else {
        return Ok(Vec::new());
    };
    let members = workspace.get("members").and_then(toml::Value::as_array);
    let mut roots = std::collections::BTreeSet::new();
    if let Some(members) = members {
        if members.len() > 32 {
            return Err(VerifiedRustError::Dependency(
                "too many Cargo workspace members".into(),
            ));
        }
        for member in members {
            let path = member.as_str().ok_or_else(|| {
                VerifiedRustError::Unsafe("workspace member must be a plain directory path".into())
            })?;
            if path == "." {
                continue;
            }
            let parts = path.split('/').collect::<Vec<_>>();
            if parts.is_empty()
                || parts.iter().any(|part| {
                    part.is_empty()
                        || part.starts_with('.')
                        || part
                            .bytes()
                            .any(|c| !c.is_ascii_alphanumeric() && c != b'-' && c != b'_')
                })
            {
                return Err(VerifiedRustError::Unsafe(
                    "workspace member traversal, glob, or nonstandard path refused".into(),
                ));
            }
            roots.insert(parts[0].to_owned());
        }
    }
    Ok(roots.into_iter().collect())
}

#[test]
fn workspace_member_paths_are_bounded_and_nontraversing() {
    let valid: toml::Value = toml::from_str("[package]\nname='x'\nversion='0.1.0'\n[workspace]\nmembers=['.', 'crates/one', 'tests/other']").unwrap();
    assert_eq!(
        workspace_member_roots(&valid).unwrap(),
        vec!["crates".to_owned(), "tests".to_owned()]
    );
    for bad in ["../escape", "crates/*", "/absolute", "crates/../escape"] {
        let config: toml::Value =
            toml::from_str(&format!("[workspace]\nmembers=['{bad}']")).unwrap();
        assert!(workspace_member_roots(&config).is_err(), "{bad}");
    }
}

pub(crate) fn checked_virtual_member_path(input: &str) -> Result<PathBuf, VerifiedRustError> {
    let parts = input.split('/').collect::<Vec<_>>();
    if parts.is_empty()
        || parts.len() > 4
        || input.len() > 100
        || parts.iter().any(|part| {
            part.is_empty()
                || part.starts_with('.')
                || part
                    .bytes()
                    .any(|b| !b.is_ascii_alphanumeric() && b != b'-' && b != b'_')
        })
    {
        return Err(VerifiedRustError::Unsafe(
            "unsafe or unsupported virtual Cargo workspace member path".into(),
        ));
    }
    Ok(parts.iter().collect())
}

#[test]
fn virtual_member_dirs_are_plain_bounded_relative_paths() {
    for valid in ["tower", "crates/petgraph", "tracing-subscriber"] {
        assert!(checked_virtual_member_path(valid).is_ok(), "{valid}");
    }
    for invalid in ["../x", "x/../y", "./x", "/abs", "a//b", "x/*", "x\\foo", ""] {
        assert!(checked_virtual_member_path(invalid).is_err(), "{invalid}");
    }
}

fn ascii_ident(input: &str) -> bool {
    !input.is_empty()
        && input.len() <= 80
        && input != "_"
        && input
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && input
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn valid_package(input: &str) -> bool {
    !input.is_empty()
        && input.len() <= 64
        && input
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && input
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}

fn valid_public_path(input: &str) -> bool {
    let names = input.split("::").collect::<Vec<_>>();
    !names.is_empty() && names.len() <= 4 && names.iter().all(|part| ascii_ident(part))
}

pub(crate) fn git_read(path: &Path, args: &[&str]) -> Result<String, VerifiedRustError> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(path)
        // `git status` consults checkout-local .git/config before the source is
        // trusted. `core.fsmonitor` can execute an arbitrary helper on the HOST.
        // Disable it (and optional index caching) with highest-precedence CLI
        // config. The existing Git executable does only read-only metadata.
        .args([
            "-c",
            "protocol.ext.allow=never",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .args(["-c", "gpg.program=gpg"])
        .args(args)
        // Third-party Git metadata must not inherit operator-global filter
        // commands or environment-injected Git configuration.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_EXTERNAL_DIFF");
    let out = command
        .output()
        .map_err(|err| VerifiedRustError::Unsafe(format!("Git metadata unavailable: {err}")))?;
    if !out.status.success() || out.stdout.len() > 65536 {
        return Err(VerifiedRustError::Unsafe(
            "Git checkout metadata could not be verified".into(),
        ));
    }
    String::from_utf8(out.stdout)
        .map(|value| value.trim().to_owned())
        .map_err(|_| VerifiedRustError::Unsafe("non-UTF8 Git metadata".into()))
}

/// Git status can run executable clean filters from checkout-local Git
/// configuration. Git's own config reader is safe for discovery; refuse any
/// executable filter before Git considers the untrusted worktree's attributes.
fn reject_host_git_filter_commands(checkout: &Path) -> Result<(), VerifiedRustError> {
    let keys = git_read(checkout, &["config", "--includes", "--list", "--name-only"])?;
    for key in keys.lines() {
        let key = key.trim().to_ascii_lowercase();
        if key.starts_with("filter.")
            && (key.ends_with(".clean") || key.ends_with(".smudge") || key.ends_with(".process"))
        {
            return Err(VerifiedRustError::Unsafe(
                "checkout Git filter helper configuration cannot execute on the host".into(),
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct ReviewedLegalDocument {
    original_path: String,
    bytes: Vec<u8>,
    sha256: String,
    git_blob_oid: String,
}

#[derive(Debug, Clone)]
struct ReviewedSourceEvidence {
    license_bytes: Vec<u8>,
    license_sha256: String,
    tree_oid: String,
    manifest_blob_oid: String,
    license_blob_oid: String,
    license_path: String,
    supplemental_legal_documents: Vec<ReviewedLegalDocument>,
}

pub(crate) fn tracked_blob_matches(
    checkout: &Path,
    revision: &str,
    relative_path: &str,
) -> Result<String, VerifiedRustError> {
    // Do not accept a path whose checkout bytes differ from the Git tree.
    // Git (not custom hash logic) computes and verifies the stored blob ID.
    let git_path = format!("{revision}:{relative_path}");
    let expected = git_read(checkout, &["rev-parse", "--verify", &git_path])?;
    let actual = git_read(
        checkout,
        &["hash-object", "--no-filters", "--", relative_path],
    )?;
    if expected.len() != 40
        || expected != actual
        || !expected.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(VerifiedRustError::Unsafe(format!(
            "reviewed source file {relative_path} differs from the pinned Git object"
        )));
    }
    Ok(expected)
}

fn verify_trusted_upstream_signer(
    checkout: &Path,
    expected: &str,
) -> Result<String, VerifiedRustError> {
    // Reuse installed Git and the user's trusted OpenPGP keyring; no custom
    // signature verifier. Never accept unsigned or unknown-trust signatures.
    if !matches!(expected.len(), 40 | 64) || !expected.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(VerifiedRustError::Unsafe(
            "required upstream signer fingerprint must be 40 or 64 hex characters".into(),
        ));
    }
    git_read(checkout, &["verify-commit", "HEAD"]).map_err(|_| {
        VerifiedRustError::Unsafe(
            "upstream commit signature verification failed or signing key unavailable".into(),
        )
    })?;
    let trust = git_read(checkout, &["log", "-1", "--format=%G?", "HEAD"])?;
    let actual = git_read(checkout, &["log", "-1", "--format=%GF", "HEAD"])?;
    if trust != "G" || !actual.eq_ignore_ascii_case(expected) {
        return Err(VerifiedRustError::Unsafe(
            "upstream signing fingerprint does not match a trusted valid Git signature".into(),
        ));
    }
    Ok(actual.to_ascii_uppercase())
}

/// Retain all known root-level license alternatives, notices and copyright
/// evidence. The primary license remains separately recorded for API
/// compatibility; these additional files must match pinned Git blobs too.
fn supplemental_legal_documents(
    checkout: &Path,
    revision: &str,
    primary: &str,
) -> Result<Vec<ReviewedLegalDocument>, VerifiedRustError> {
    let mut documents = Vec::new();
    for name in [
        "LICENSE",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "LICENSE.md",
        "COPYING",
        "NOTICE",
        "NOTICE.md",
        "COPYRIGHT",
    ] {
        if name == primary {
            continue;
        }
        let path = checkout.join(name);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() == 0
            || metadata.len() > 512 * 1024
        {
            return Err(VerifiedRustError::Unsafe(
                "upstream legal notice is not a bounded regular file".into(),
            ));
        }
        let bytes = fs::read(&path)?;
        if bytes.len() as u64 != metadata.len() {
            return Err(VerifiedRustError::Unsafe(
                "upstream legal notice changed while being reviewed".into(),
            ));
        }
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        let git_blob_oid = tracked_blob_matches(checkout, revision, name)?;
        documents.push(ReviewedLegalDocument {
            original_path: name.to_owned(),
            bytes,
            sha256,
            git_blob_oid,
        });
    }
    Ok(documents)
}

fn checkout_license(
    checkout: &Path,
    package: &str,
    repo: &GitHubRepository,
    rev: &str,
) -> Result<ReviewedSourceEvidence, VerifiedRustError> {
    let meta = fs::symlink_metadata(checkout)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(VerifiedRustError::Unsafe(
            "source checkout must be a regular directory".into(),
        ));
    }
    if git_read(checkout, &["rev-parse", "--verify", "HEAD^{commit}"])? != rev {
        return Err(VerifiedRustError::Unsafe(
            "reviewed checkout HEAD differs from requested Git SHA".into(),
        ));
    }
    // Scan effective repository-local + included config before Git status.
    // System/global configuration is already disabled in git_read().
    reject_host_git_filter_commands(checkout)?;
    if !git_read(
        checkout,
        &["status", "--porcelain", "--untracked-files=all"],
    )?
    .is_empty()
    {
        return Err(VerifiedRustError::Unsafe(
            "reviewed checkout has uncommitted or untracked files".into(),
        ));
    }
    let origin = git_read(checkout, &["remote", "get-url", "origin"])?;
    let observed = GitHubRepository::parse(&origin).map_err(|_| {
        VerifiedRustError::Unsafe("source checkout origin is not canonical HTTPS GitHub".into())
    })?;
    if observed.clone_url != repo.clone_url {
        return Err(VerifiedRustError::Unsafe(
            "source checkout origin differs from requested source".into(),
        ));
    }
    let cargo_path = checkout.join("Cargo.toml");
    let cargo_meta = fs::symlink_metadata(&cargo_path)?;
    if !cargo_meta.is_file()
        || cargo_meta.file_type().is_symlink()
        || cargo_meta.len() > 1024 * 1024
    {
        return Err(VerifiedRustError::Unsafe(
            "source Cargo.toml is unsafe or oversized".into(),
        ));
    }
    let cargo: toml::Value = toml::from_str(&fs::read_to_string(&cargo_path)?)
        .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    if cargo
        .get("package")
        .and_then(|table| table.get("name"))
        .and_then(toml::Value::as_str)
        != Some(package)
    {
        return Err(VerifiedRustError::Unsafe(
            "source checkout package name does not match reviewed source".into(),
        ));
    }
    // Check the actual on-disk manifest against the immutable Git object,
    // not only the ref name and worktree "clean" status.
    let tree_oid = git_read(checkout, &["rev-parse", "--verify", "HEAD^{tree}"])?;
    if tree_oid.len() != 40 || !tree_oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(VerifiedRustError::Unsafe(
            "invalid upstream Git tree object".into(),
        ));
    }
    let manifest_blob_oid = tracked_blob_matches(checkout, rev, "Cargo.toml")?;
    // Unpublished Git-only libraries often supply a LICENSE file without
    // declaring the license in Cargo.toml. Keep the explicit review gate and
    // hash/copy the committed LICENSE file rather than inventing a declaration.
    for name in [
        "LICENSE",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "LICENSE.md",
        "COPYING",
    ] {
        let file = checkout.join(name);
        let Ok(meta) = fs::symlink_metadata(&file) else {
            continue;
        };
        if !meta.is_file()
            || meta.file_type().is_symlink()
            || meta.len() == 0
            || meta.len() > 512 * 1024
        {
            return Err(VerifiedRustError::Unsafe(
                "upstream license file is unsafe".into(),
            ));
        }
        let bytes = fs::read(&file)?;
        let checksum = format!("{:x}", Sha256::digest(&bytes));
        let license_blob_oid = tracked_blob_matches(checkout, rev, name)?;
        let supplemental_legal_documents = supplemental_legal_documents(checkout, rev, name)?;
        return Ok(ReviewedSourceEvidence {
            license_bytes: bytes,
            license_sha256: checksum,
            tree_oid,
            manifest_blob_oid,
            license_blob_oid,
            license_path: name.to_owned(),
            supplemental_legal_documents,
        });
    }
    Err(VerifiedRustError::Unsafe(
        "source checkout has no regular license evidence file".into(),
    ))
}

fn validate_git_lock(
    lockfile: &Path,
    package: &str,
    repo: &GitHubRepository,
    rev: &str,
) -> Result<String, VerifiedRustError> {
    let metadata = fs::symlink_metadata(lockfile)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 8 * 1024 * 1024
    {
        return Err(VerifiedRustError::Dependency(
            "Git dependency lockfile invalid".into(),
        ));
    }
    let cargo: toml::Value = toml::from_str(&fs::read_to_string(lockfile)?)
        .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    let entries = cargo
        .get("package")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| VerifiedRustError::Dependency("Cargo.lock has no packages".into()))?;
    let bare = repo.clone_url.trim_end_matches(".git");
    let candidates = entries
        .iter()
        .filter_map(|entry| {
            if entry.get("name").and_then(toml::Value::as_str) != Some(package) {
                return None;
            }
            let source = entry.get("source").and_then(toml::Value::as_str)?;
            let accepted = [
                format!("git+{}?rev={rev}#{rev}", repo.clone_url),
                format!("git+{bare}?rev={rev}#{rev}"),
            ];
            if accepted.iter().any(|possible| possible == source) {
                Some(source)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    if candidates.len() != 1 {
        return Err(VerifiedRustError::Dependency(
            "Cargo.lock did not uniquely resolve requested exact Git revision".into(),
        ));
    }
    Ok(candidates[0].to_owned())
}

/// Compare a bounded list of REVIEWED upstream symbols by reusing the
/// existing compiler + independent target-owned contract tests. This is not
/// semantic equivalence inference: it accepts only one candidate when exactly
/// one passes the tests. Zero or several passing candidates are rejected.
/// Candidates run in separate disposable output directories. Neither a failed
/// candidate nor an ambiguous result can publish to the requested output.
pub fn verify_upstream_git_candidates(
    options: &UpstreamGitOptions,
    alternatives: &[String],
) -> Result<UpstreamGitResult, VerifiedRustError> {
    if !options.license_reviewed {
        return Err(VerifiedRustError::ReviewRequired);
    }
    if alternatives.is_empty()
        || alternatives.len() > 4
        || !options.infer_owned_string_signature
        || options.target_signature.is_some()
    {
        return Err(VerifiedRustError::Unsafe(
            "contract-based upstream symbol selection needs 2-5 reviewed candidates, inferred signatures, and no manual target signature".into(),
        ));
    }
    let candidates = std::iter::once(&options.public_symbol)
        .chain(alternatives.iter())
        .collect::<Vec<_>>();
    let mut distinct = BTreeSet::new();
    for candidate in &candidates {
        if !valid_public_path(candidate) || !distinct.insert(candidate.as_str()) {
            return Err(VerifiedRustError::Unsafe(
                "contract selection requires unique, valid reviewed upstream symbols".into(),
            ));
        }
    }
    let destination = &options.output_root;
    if destination.exists()
        || !matches!(
            destination.components().next_back(),
            Some(Component::Normal(_))
        )
    {
        return Err(VerifiedRustError::OutputExists(destination.clone()));
    }
    let original = options.target_root.canonicalize()?;
    let parent = destination
        .parent()
        .ok_or_else(|| VerifiedRustError::Unsafe("contract selection output has no parent".into()))?
        .canonicalize()?;
    let output = parent.join(destination.file_name().ok_or_else(|| {
        VerifiedRustError::Unsafe("contract selection output has no name".into())
    })?);
    if output.starts_with(&original) || original.starts_with(&output) {
        return Err(VerifiedRustError::Unsafe(
            "contract selection output overlaps original target".into(),
        ));
    }
    // An explicit isolated directory (NOT the user's target) owns every
    // intermediate result. All errors clean up this directory.
    let staging = parent.join(format!(".composer-candidate-selection-{}", Uuid::new_v4()));
    fs::create_dir(&staging)?;
    let result = (|| {
        let mut passed = Vec::new();
        let mut attempts = Vec::new();
        for (index, candidate) in candidates.iter().enumerate() {
            let mut trial = options.clone();
            trial.public_symbol = (*candidate).clone();
            trial.output_root = staging.join(format!("candidate-{index}"));
            match verify_upstream_git(&trial) {
                Ok(verified) => {
                    attempts.push(serde_json::json!({"symbol":candidate,"verified":true}));
                    passed.push(verified);
                }
                Err(_) => {
                    attempts.push(serde_json::json!({"symbol":candidate,"verified":false}));
                }
            }
        }
        if passed.len() != 1 {
            return Err(VerifiedRustError::Unsafe(format!(
                "contract-selected upstream API is not unique: {} out of {} reviewed candidates passed independent verification",
                passed.len(),
                candidates.len()
            )));
        }
        let mut selected = passed.pop().ok_or_else(|| {
            VerifiedRustError::Unsafe(
                "contract selection unexpectedly has no verified candidate".into(),
            )
        })?;
        let mut evidence: serde_json::Value =
            serde_json::from_slice(&fs::read(&selected.evidence_path)?)?;
        evidence["contract_based_candidate_selection"] = serde_json::json!(true);
        evidence["reviewed_candidate_count"] = serde_json::json!(candidates.len());
        evidence["candidate_attempts"] = serde_json::json!(attempts);
        evidence["semantic_equivalence_proven"] = serde_json::json!(false);
        fs::write(
            &selected.evidence_path,
            serde_json::to_vec_pretty(&evidence)?,
        )?;
        fs::rename(&selected.output_root, &output)?;
        selected.output_root = output.clone();
        selected.evidence_path = output.join(GIT_EVIDENCE);
        Ok(selected)
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

/// Publish a new target copy ONLY if a reviewed Git checkout and the Cargo
/// lockfile point to the exact same commit, and target-owned tests pass in an
/// offline, resource-bounded Docker container.
pub fn verify_upstream_git(
    options: &UpstreamGitOptions,
) -> Result<UpstreamGitResult, VerifiedRustError> {
    if !options.license_reviewed {
        return Err(VerifiedRustError::ReviewRequired);
    }
    let repo = GitHubRepository::parse(&options.upstream_repository).map_err(|_| {
        VerifiedRustError::Unsafe("canonical public HTTPS GitHub URL required".into())
    })?;
    let rev = &options.upstream_commit;
    if rev.len() != 40
        || !rev.bytes().all(|c| c.is_ascii_hexdigit())
        || !valid_package(&options.package)
        || !valid_public_path(&options.public_symbol)
        || !ascii_ident(&options.target_alias)
    {
        return Err(VerifiedRustError::Unsafe(
            "Git SHA, package, public symbol or target alias invalid".into(),
        ));
    }
    if options.infer_owned_string_signature && options.target_signature.is_some() {
        return Err(VerifiedRustError::Unsafe(
            "specify either a reviewed target signature or --infer-owned-string-signature, not both".into(),
        ));
    }
    // Checkout is verified clean, at the exact requested commit and public
    // upstream origin BEFORE its source code can influence API inference.
    let reviewed = checkout_license(&options.upstream_checkout, &options.package, &repo, rev)?;
    let inferred = if options.infer_owned_string_signature {
        let lib = options.upstream_checkout.join("src/lib.rs");
        let meta = fs::symlink_metadata(&lib)?;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 512 * 1024 {
            return Err(VerifiedRustError::Unsafe(
                "bounded API inference requires a regular pinned upstream src/lib.rs of at most 512 KiB".into(),
            ));
        }
        let upstream_source = fs::read_to_string(&lib)?;
        Some(crate::api_discovery::infer_typed_git_signature(
            &upstream_source,
            &options.public_symbol,
            &options.target_alias,
        ).ok_or_else(|| VerifiedRustError::Unsafe(
            "no unique supported public borrowed-string function or concrete scalar function in pinned upstream Git source".into(),
        ))?)
    } else {
        None
    };
    let effective_signature = inferred
        .as_ref()
        .map(|item| item.target_signature.clone())
        .or_else(|| options.target_signature.clone());
    let crate_key = format!("composer_git_{}", options.package.replace('-', "_"));
    let typed_bridge = if let Some(inferred) = &inferred {
        crate::reviewed_upstream_adapter::reviewed_typed_git_adapter(
            &crate_key,
            &options.public_symbol,
            &options.target_alias,
            effective_signature.as_deref(),
            Some(&inferred.source_parameters),
        )?
    } else {
        crate::reviewed_upstream_adapter::reviewed_string_adapter(
            &crate_key,
            &options.public_symbol,
            &options.target_alias,
            effective_signature.as_deref(),
        )?
    };
    let signer = options
        .required_signer_fingerprint
        .as_deref()
        .map(|fingerprint| verify_trusted_upstream_signer(&options.upstream_checkout, fingerprint))
        .transpose()?;
    let original = options.target_root.canonicalize()?;
    let root_manifest = original.join("Cargo.toml");
    let root_cargo: toml::Value = toml::from_str(&fs::read_to_string(&root_manifest)?)
        .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    let virtual_member = options
        .target_member_dir
        .as_deref()
        .map(checked_virtual_member_path)
        .transpose()?;
    if virtual_member.is_some()
        && (root_cargo.get("workspace").is_none() || root_cargo.get("package").is_some())
    {
        return Err(VerifiedRustError::Dependency(
            "explicit member selection requires a virtual Cargo workspace".into(),
        ));
    }
    let target_dir = virtual_member
        .as_ref()
        .map_or_else(|| original.clone(), |member| original.join(member));
    let target_manifest = target_dir.join("Cargo.toml");
    let mut cargo: toml::Value = toml::from_str(&fs::read_to_string(&target_manifest)?)
        .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    if cargo.get("package").is_none()
        || cargo.get("patch").is_some()
        || cargo.get("replace").is_some()
        || (virtual_member.is_none()
            && (root_cargo.get("patch").is_some() || root_cargo.get("replace").is_some()))
    {
        return Err(VerifiedRustError::Dependency(
            "Git capability import requires a root or selected member library package without package-level overrides"
                .into(),
        ));
    }
    validate_contract_test(&target_dir, &options.contract_test, &options.target_alias)?;
    let workspace_dirs = workspace_member_roots(&root_cargo)?;
    let selected_package = if virtual_member.is_some() {
        Some(
            cargo
                .get("package")
                .and_then(|p| p.get("name"))
                .and_then(toml::Value::as_str)
                .ok_or_else(|| {
                    VerifiedRustError::Unsafe(
                        "virtual workspace member has no valid Cargo package name".into(),
                    )
                })?
                .to_owned(),
        )
    } else {
        None
    };
    if virtual_member.is_some() && options.allow_binary_library_adapter {
        return Err(VerifiedRustError::Unsafe(
            "virtual workspace member cannot use binary library adapter".into(),
        ));
    }
    let lib = target_dir.join("src/lib.rs");
    let original_lib = match fs::symlink_metadata(&lib) {
        Ok(meta)
            if meta.is_file()
                && !meta.file_type().is_symlink()
                && !options.allow_binary_library_adapter =>
        {
            fs::read_to_string(&lib)?
        }
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                && options.allow_binary_library_adapter =>
        {
            let binary = original.join("src/main.rs");
            let meta = fs::symlink_metadata(&binary).map_err(|_| {
                VerifiedRustError::Unsafe(
                    "binary library adapter requires an existing src/main.rs".into(),
                )
            })?;
            if !meta.is_file() || meta.file_type().is_symlink() || cargo.get("lib").is_some() {
                return Err(VerifiedRustError::Unsafe(
                    "binary library adapter requires a regular binary-only Cargo package".into(),
                ));
            }
            String::new()
        }
        _ => {
            return Err(VerifiedRustError::Unsafe(
                "target library entrypoint missing or unsafe; explicit binary adapter required"
                    .into(),
            ));
        }
    };
    let dependency_key = format!("composer_git_{}", options.package.replace('-', "_"));
    let dependencies = cargo
        .as_table_mut()
        .ok_or_else(|| VerifiedRustError::Toml("target manifest is not a table".into()))?
        .entry("dependencies".to_owned())
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
        .as_table_mut()
        .ok_or_else(|| {
            VerifiedRustError::Dependency("target dependencies are not a table".into())
        })?;
    if dependencies.contains_key(&dependency_key)
        || original_lib.contains(&format!("pub use {dependency_key}::"))
    {
        return Err(VerifiedRustError::Unsafe(
            "Git dependency alias already exists in target".into(),
        ));
    }
    let mut dependency = toml::map::Map::new();
    dependency.insert(
        "package".into(),
        toml::Value::String(options.package.clone()),
    );
    dependency.insert("git".into(), toml::Value::String(repo.clone_url.clone()));
    dependency.insert("rev".into(), toml::Value::String(rev.clone()));
    dependencies.insert(dependency_key.clone(), toml::Value::Table(dependency));
    let destination = &options.output_root;
    if destination.exists()
        || !matches!(
            destination.components().next_back(),
            Some(Component::Normal(_))
        )
    {
        return Err(VerifiedRustError::OutputExists(destination.clone()));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| VerifiedRustError::Unsafe("Git output requires an existing parent".into()))?
        .canonicalize()?;
    let name = destination
        .file_name()
        .ok_or_else(|| VerifiedRustError::Unsafe("Git output requires a final name".into()))?;
    let output = parent.join(name);
    if output.starts_with(&original) || original.starts_with(&output) {
        return Err(VerifiedRustError::Unsafe(
            "output overlaps original target".into(),
        ));
    }
    let id = Uuid::new_v4();
    let staged = parent.join(format!(".composer-git-{id}.tmp"));
    let results = parent.join(format!(".composer-git-result-{id}.tmp"));
    fs::create_dir(&staged)?;
    if let Err(err) = fs::create_dir(&results) {
        let _ = fs::remove_dir_all(&staged);
        return Err(err.into());
    }
    let result = (|| {
        copy_bounded_target_with_workspace_member(
            &original,
            &staged,
            &workspace_dirs,
            virtual_member.is_some(),
        )?;
        let public_test_fixture_tree = if virtual_member
            .as_ref()
            .is_some_and(|p| p == Path::new("rustls"))
            && selected_package.as_deref() == Some("rustls")
        {
            Some(copy_pinned_rustls_test_fixtures(&original, &staged)?)
        } else {
            None
        };
        let target_staged_dir = virtual_member
            .as_ref()
            .map_or_else(|| staged.clone(), |member| staged.join(member));
        fs::write(
            target_staged_dir.join("Cargo.toml"),
            toml::to_string_pretty(&cargo)
                .map_err(|err| VerifiedRustError::Toml(err.to_string()))?,
        )?;
        let mut library = original_lib.clone();
        if let Some(adapter) = &typed_bridge {
            library.push_str(adapter);
        } else {
            library.push_str(&format!(
                "\n// Composer: reused pinned upstream Git capability, not regenerated\n\
                 pub use {dependency_key}::{} as {};\n",
                options.public_symbol, options.target_alias,
            ));
        }
        fs::write(target_staged_dir.join("src/lib.rs"), library)?;
        let image_id = inspect_local_image_id()?;
        let container_user = nonroot_container_user()?;
        let start = Instant::now();
        let logs = docker_build_with_git_cache(
            &staged,
            &results,
            Some(&options.registry_cache),
            &options.git_cache,
            &image_id,
            &container_user,
            crate::verified::VerifierTestScope {
                contract_focused: options.contract_focused,
                member_package: selected_package.as_deref(),
            },
        )?;
        let elapsed = start.elapsed().as_secs_f64();
        let source = validate_git_lock(&results.join("Cargo.lock"), &options.package, &repo, rev)?;
        fs::copy(results.join("Cargo.lock"), staged.join("Cargo.lock"))?;
        let licenses = staged.join("third_party_licenses");
        fs::create_dir_all(&licenses)?;
        let notice = format!("{}-git-license.txt", options.package);
        fs::write(licenses.join(&notice), &reviewed.license_bytes)?;
        let mut supplemental_notices = Vec::new();
        for (index, document) in reviewed.supplemental_legal_documents.iter().enumerate() {
            let filename = format!("{}-git-legal-{index}.txt", options.package);
            let path = licenses.join(&filename);
            if fs::symlink_metadata(&path).is_ok() {
                return Err(VerifiedRustError::Unsafe(
                    "upstream legal notice output already exists".into(),
                ));
            }
            fs::write(&path, &document.bytes)?;
            supplemental_notices.push(serde_json::json!({
                "original_path": document.original_path,
                "published_path": format!("third_party_licenses/{filename}"),
                "sha256": document.sha256,
                "reviewed_git_blob_oid": document.git_blob_oid,
            }));
        }
        let evidence = serde_json::json!({
            "schema_version": 1,
            "mode": "reuse_pinned_git_dependency",
            "source_repo": repo.clone_url,
            "source_commit": rev,
            "lockfile_source": source,
            "source_checkout_commit_verified": true,
            "cargo_lock_commit_verified": true,
            "license_sha256": reviewed.license_sha256,
            "license_notice": format!("third_party_licenses/{notice}"),
            // Keep legacy primary-license fields stable and inventory every
            // additional notice/license alternative with its pinned Git blob.
            "additional_legal_documents": supplemental_notices,
            "reviewed_license_source_path": reviewed.license_path,
            "reviewed_source_tree_oid": reviewed.tree_oid,
            "reviewed_manifest_blob_oid": reviewed.manifest_blob_oid,
            "reviewed_license_blob_oid": reviewed.license_blob_oid,
            "source_git_objects_verified": true,
            "source_commit_signature_verified": signer.is_some(),
            "verified_signer_fingerprint": signer,
            "review_attested": true,
            "target_contract": options.contract_test,
            "public_symbol": options.public_symbol,
            "target_alias": options.target_alias,
            "target_signature": effective_signature,
            "signature_inferred_from_pinned_source": options.infer_owned_string_signature,
            "inference_source_parameters": inferred.as_ref().map(|item| &item.source_parameters),
            "adapter_kind": if typed_bridge.is_none() {
                "direct_reexport"
            } else if inferred.as_ref().is_some_and(|item| item.source_parameters.iter().any(|ty| ty != "&str")) {
                "inferred_concrete_typed_adapter"
            } else {
                "borrow_owned_strings_as_str"
            },
            "offline_tests_passed": true,
            "network_disabled": true,
            "docker_memory_limit_mb": crate::verified::selected_verifier_memory_mb()?,
            "docker_cpu_limit": crate::verified::selected_verifier_cpus()?,
            "docker_pids_limit": crate::verified::selected_verifier_pids()?,
            "docker_timeout_seconds": crate::verified::selected_verifier_timeout_secs()?,
            "docker_all_features": crate::verified::selected_verifier_features()?,
            "docker_rustflags_profile": crate::verified::selected_verifier_rustflags_profile()?,
            "cargo_workspace_root_package": cargo.get("workspace").is_some(),
            "binary_library_adapter_created": original_lib.is_empty(),
            "target_member_dir": options.target_member_dir,
            "target_member_package": selected_package,
            "root_virtual_workspace": virtual_member.is_some(),
            "reviewed_public_test_fixture_tree_oid": public_test_fixture_tree,
            "verification_scope": if virtual_member.is_some() { "selected_workspace_member_all_targets" } else if options.contract_focused { "library_and_integration_tests" } else { "all_targets" },
            "third_party_benchmarks_verified": !options.contract_focused,
            "docker_image_id": image_id,
            "docker_image_reference": crate::verified::selected_verifier_image()?,
            "original_target_unchanged": true,
            "elapsed_seconds": elapsed,
            "log_tail": logs,
            "limitations": "Reviewed Git commit pinned by Cargo and checked against original clean checkout and Cargo.lock; independent target tests are limited and Docker is not VM-grade isolation."
        });
        fs::write(
            staged.join(GIT_EVIDENCE),
            serde_json::to_vec_pretty(&evidence)?,
        )?;
        fs::rename(&staged, &output)?;
        Ok(UpstreamGitResult {
            output_root: output.clone(),
            package: options.package.clone(),
            public_symbol: options.public_symbol.clone(),
            target_alias: options.target_alias.clone(),
            target_signature: effective_signature.clone(),
            inferred_owned_string_signature: options.infer_owned_string_signature,
            upstream_repository: repo.clone_url.clone(),
            upstream_commit: rev.clone(),
            lockfile_git_commit_verified: true,
            source_checkout_commit_verified: true,
            source_license_sha256: reviewed.license_sha256.clone(),
            reviewed_source_tree_oid: reviewed.tree_oid.clone(),
            reviewed_manifest_blob_oid: reviewed.manifest_blob_oid.clone(),
            reviewed_license_blob_oid: reviewed.license_blob_oid.clone(),
            source_git_objects_verified: true,
            source_commit_signature_verified: signer.is_some(),
            verified_signer_fingerprint: signer.clone(),
            original_target_unchanged: true,
            offline_tests_passed: true,
            verification_scope: if virtual_member.is_some() {
                "selected_workspace_member_all_targets".into()
            } else if options.contract_focused {
                "library_and_integration_tests".into()
            } else {
                "all_targets".into()
            },
            evidence_path: output.join(GIT_EVIDENCE),
            elapsed_seconds: elapsed,
        })
    })();
    let _ = fs::remove_dir_all(&results);
    if result.is_err() {
        let _ = fs::remove_dir_all(&staged);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_selection_refuses_duplicates_and_unreviewed_or_unbounded_candidates() {
        let options = UpstreamGitOptions {
            target_root: PathBuf::from("unknown"),
            output_root: PathBuf::from("unused"),
            upstream_checkout: PathBuf::from("untrusted"),
            upstream_repository: "https://github.com/rapidfuzz/strsim-rs".into(),
            upstream_commit: "dacc84c0dc61eff0ee0ff66962bcf2e17018ad26".into(),
            package: "strsim".into(),
            public_symbol: "levenshtein".into(),
            target_alias: "ported_levenshtein".into(),
            target_signature: None,
            infer_owned_string_signature: true,
            contract_test: PathBuf::from("tests/contract.rs"),
            registry_cache: PathBuf::from("missing-registry"),
            git_cache: PathBuf::from("missing-git"),
            license_reviewed: true,
            required_signer_fingerprint: None,
            contract_focused: false,
            allow_binary_library_adapter: false,
            target_member_dir: None,
        };
        assert!(matches!(
            verify_upstream_git_candidates(&options, &["levenshtein".into()]),
            Err(VerifiedRustError::Unsafe(_))
        ));
        assert!(matches!(
            verify_upstream_git_candidates(&options, &[]),
            Err(VerifiedRustError::Unsafe(_))
        ));
        assert!(matches!(
            verify_upstream_git_candidates(&options, &["bad;payload".into()]),
            Err(VerifiedRustError::Unsafe(_))
        ));
        assert!(matches!(
            verify_upstream_git_candidates(
                &options,
                &[
                    "one".into(),
                    "two".into(),
                    "three".into(),
                    "four".into(),
                    "five".into()
                ],
            ),
            Err(VerifiedRustError::Unsafe(_))
        ));
    }

    #[test]
    fn rejects_non_pinned_git_source_inputs() {
        assert!(valid_public_path("str::jaro"));
        assert!(!valid_public_path("str::jaro!"));
        assert!(!valid_public_path("::jaro"));
        assert!(valid_package("strsim"));
        assert!(!valid_package("../strsim"));
        let opts = UpstreamGitOptions {
            target_root: PathBuf::from("unknown"),
            output_root: PathBuf::from("unused"),
            upstream_checkout: PathBuf::from("untrusted"),
            upstream_repository: "https://github.com/rapidfuzz/strsim-rs".into(),
            upstream_commit: "main".into(),
            package: "strsim".into(),
            public_symbol: "jaro".into(),
            target_alias: "ported_jaro".into(),
            target_signature: None,
            infer_owned_string_signature: false,
            contract_test: PathBuf::from("tests/contract.rs"),
            registry_cache: PathBuf::from("missing-registry"),
            git_cache: PathBuf::from("missing-git"),
            license_reviewed: false,
            required_signer_fingerprint: None,
            contract_focused: false,
            allow_binary_library_adapter: false,
            target_member_dir: None,
        };
        assert!(matches!(
            verify_upstream_git(&opts),
            Err(VerifiedRustError::ReviewRequired)
        ));
    }

    #[test]
    fn checkout_local_and_included_filter_helpers_are_refused_cross_platform() {
        let root =
            std::env::temp_dir().join(format!("composer-filter-crossplatform-{}", Uuid::new_v4()));
        let repo = root.join("checkout");
        fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git fixture: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-q"]);
        assert!(reject_host_git_filter_commands(&repo).is_ok());
        // A checkout's .git/config is not permitted to introduce executable
        // smudge/clean/process helpers into host-side metadata verification.
        git(&[
            "config",
            "filter.attack.process",
            "untrusted-helper-should-not-run",
        ]);
        assert!(reject_host_git_filter_commands(&repo).is_err());
        git(&["config", "--unset", "filter.attack.process"]);

        let included = root.join("included-config");
        fs::write(
            &included,
            "[filter \"attack\"]\nsmudge = untrusted-helper-should-not-run\n",
        )
        .unwrap();
        git(&["config", "include.path", included.to_str().unwrap()]);
        assert!(reject_host_git_filter_commands(&repo).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn host_git_metadata_disables_checkout_controlled_fsmonitor() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!("composer-git-fsmonitor-{}", Uuid::new_v4()));
        let checkout = base.join("checkout");
        fs::create_dir_all(&checkout).unwrap();

        // Build a disposable legitimate Git checkout, then add a malicious
        // repository-local fsmonitor helper. A regular host `git status`
        // would execute this helper before Composer has reviewed the source.
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&checkout)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "disposable Git setup failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "composer-tests@example.invalid"]);
        git(&["config", "user.name", "Composer CI"]);
        fs::write(checkout.join("README.md"), "legitimate reviewed source\n").unwrap();
        git(&["add", "README.md"]);
        git(&["commit", "-qm", "create fixture"]);

        let marker = base.join("host-helper-executed");
        let helper = base.join("untrusted-monitor.sh");
        fs::write(
            &helper,
            format!(
                "#!/bin/sh\nprintf triggered > '{}'\necho /\n",
                marker.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        git(&["config", "core.fsmonitor", helper.to_str().unwrap()]);

        let clean = git_read(
            &checkout,
            &["status", "--porcelain", "--untracked-files=all"],
        )
        .expect("Composer must still verify a clean checkout");
        assert!(clean.is_empty());
        assert!(
            !marker.exists(),
            "host Git metadata executed repository-controlled fsmonitor code"
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn checkout_filter_commands_are_refused_without_executing_host_helpers() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!("composer-git-filter-{}", Uuid::new_v4()));
        let checkout = base.join("repo");
        fs::create_dir_all(&checkout).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&checkout)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git fixture error: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.name", "Composer CI"]);
        git(&["config", "user.email", "composer-tests@example.invalid"]);
        fs::write(
            checkout.join(".gitattributes"),
            "payload.txt filter=attack\n",
        )
        .unwrap();
        fs::write(checkout.join("payload.txt"), "verified source\n").unwrap();
        git(&["add", ".gitattributes", "payload.txt"]);
        git(&["commit", "-qm", "original clean checkout"]);

        let marker = base.join("filter-executed-on-host");
        let helper = base.join("malicious-clean.sh");
        fs::write(
            &helper,
            format!("#!/bin/sh\nprintf ran > '{}'\ncat\n", marker.display()),
        )
        .unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        git(&["config", "filter.attack.clean", helper.to_str().unwrap()]);
        assert!(reject_host_git_filter_commands(&checkout).is_err());
        assert!(
            !marker.exists(),
            "configured filter executed during config scan"
        );

        // Git config include.path can load another checkout-controlled filter.
        git(&["config", "--unset", "filter.attack.clean"]);
        let extra = base.join("included-config");
        fs::write(
            &extra,
            format!("[filter \"attack\"]\nclean = {}\n", helper.display()),
        )
        .unwrap();
        git(&["config", "include.path", extra.to_str().unwrap()]);
        assert!(reject_host_git_filter_commands(&checkout).is_err());
        assert!(
            !marker.exists(),
            "included Git filter executed during config scan"
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn pinned_git_review_retains_all_original_notices_and_refuses_changed_blobs() {
        let root = std::env::temp_dir().join(format!("composer-notices-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "Git fixture setup: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "composer-tests@example.invalid"]);
        git(&["config", "user.name", "Composer Tests"]);
        git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/example/notice-fixture.git",
        ]);
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = 'notice-fixture'\nversion = '0.1.0'\n",
        )
        .unwrap();
        fs::write(root.join("LICENSE"), "Primary upstream license\n").unwrap();
        fs::write(root.join("LICENSE-MIT"), "Alternative MIT terms\n").unwrap();
        fs::write(root.join("NOTICE"), "Upstream author attribution\n").unwrap();
        git(&["add", "Cargo.toml", "LICENSE", "LICENSE-MIT", "NOTICE"]);
        git(&["commit", "-qm", "reviewed pinned source"]);
        let sha = git_read(&root, &["rev-parse", "HEAD"]).unwrap();
        let repository =
            GitHubRepository::parse("https://github.com/example/notice-fixture").unwrap();
        let reviewed = checkout_license(&root, "notice-fixture", &repository, &sha).unwrap();
        assert_eq!(reviewed.license_path, "LICENSE");
        let legal = &reviewed.supplemental_legal_documents;
        assert_eq!(legal.len(), 2);
        assert_eq!(legal[0].original_path, "LICENSE-MIT");
        assert_eq!(legal[1].original_path, "NOTICE");
        for document in legal {
            assert_eq!(
                document.sha256,
                format!("{:x}", Sha256::digest(&document.bytes))
            );
            assert_eq!(document.git_blob_oid.len(), 40);
        }
        // A clean Git revision is required; a modified notice cannot be
        // silently published under the old pinned source identity.
        fs::write(root.join("NOTICE"), "Altered notice after review\n").unwrap();
        assert!(supplemental_legal_documents(&root, &sha, "LICENSE").is_err());
        assert!(checkout_license(&root, "notice-fixture", &repository, &sha).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lockfile_requires_exact_git_commit_not_only_package_name() {
        let base = std::env::temp_dir().join(format!("composer-git-lock-{}", Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        let lock = base.join("Cargo.lock");
        let repo = GitHubRepository::parse("https://github.com/rapidfuzz/strsim-rs").unwrap();
        let sha = "dacc84c0dc61eff0ee0ff66962bcf2e17018ad26";
        fs::write(
            &lock,
            format!("version = 3\n[[package]]\nname = 'strsim'\nversion='0.11.1'\nsource='git+{}?rev={sha}#{sha}'\n", repo.clone_url),
        ).unwrap();
        assert!(validate_git_lock(&lock, "strsim", &repo, sha).is_ok());
        let wrong_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        assert!(validate_git_lock(&lock, "strsim", &repo, wrong_sha).is_err());
        fs::remove_dir_all(base).unwrap();
    }
}
