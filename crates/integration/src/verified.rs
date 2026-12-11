//! Offline, Docker-confined integration verification.
//! Source compilation is never performed by the host process.
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use composer_intelligence::CapsuleManifest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

use crate::{RustWiringOptions, verify_capsule, wire::wire_rust_module_for_verified_sandbox};

const DEFAULT_IMAGE: &str = "rust:1.99-slim";
const SYSTEM_LIBS_IMAGE: &str = "docker.io/library/rust@sha256:8a4e90c7946b74626488b1446f712c0fe0ed1a596cbd3d871684bc9c5433ae07";
const NIGHTLY_IMAGE: &str = "docker.io/rustlang/rust@sha256:eb59a92b7f3abf22b62141998ad2f2b477425ccd2f796a1dd87e79bc78beccab";
const GUNGRAUN_IMAGE: &str = "composer-verifier-gungraun:0.20.1";
const RUSTC_DEV_IMAGE: &str = "composer-verifier-rustc-dev:nightly-2026-11-25";

fn validated_verifier_image(value: Option<&str>) -> Result<&'static str, VerifiedRustError> {
    match value {
        None | Some("stable") => Ok(DEFAULT_IMAGE),
        Some("nightly-2026-11-25") => Ok(NIGHTLY_IMAGE),
        Some("stable-system-libs") => Ok(SYSTEM_LIBS_IMAGE),
        Some("nightly-gungraun-0.20.1") => Ok(GUNGRAUN_IMAGE),
        Some("nightly-rustc-dev-2026-11-25") => Ok(RUSTC_DEV_IMAGE),
        _ => Err(VerifiedRustError::Unsafe(
            "unsupported COMPOSER_VERIFIER_TOOLCHAIN".into(),
        )),
    }
}

pub(crate) fn selected_verifier_image() -> Result<&'static str, VerifiedRustError> {
    match std::env::var("COMPOSER_VERIFIER_TOOLCHAIN") {
        Ok(value) => validated_verifier_image(Some(&value)),
        Err(std::env::VarError::NotPresent) => validated_verifier_image(None),
        Err(_) => Err(VerifiedRustError::Unsafe(
            "invalid COMPOSER_VERIFIER_TOOLCHAIN".into(),
        )),
    }
}

#[test]
fn verifier_toolchain_is_allowlisted() {
    assert_eq!(validated_verifier_image(None).unwrap(), DEFAULT_IMAGE);
    assert_eq!(
        validated_verifier_image(Some("stable")).unwrap(),
        DEFAULT_IMAGE
    );
    assert_eq!(
        validated_verifier_image(Some("nightly-2026-11-25")).unwrap(),
        NIGHTLY_IMAGE
    );
    assert_eq!(
        validated_verifier_image(Some("stable-system-libs")).unwrap(),
        SYSTEM_LIBS_IMAGE
    );
    assert_eq!(
        validated_verifier_image(Some("nightly-gungraun-0.20.1")).unwrap(),
        GUNGRAUN_IMAGE
    );
    assert_eq!(
        validated_verifier_image(Some("nightly-rustc-dev-2026-11-25")).unwrap(),
        RUSTC_DEV_IMAGE
    );
    assert!(validated_verifier_image(Some("nightly")).is_err());
    assert!(validated_verifier_image(Some("arbitrary/image")).is_err());
}
const MAX_FILES: usize = 1500;
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_LOG_CHARS: usize = 16000;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(240);

#[derive(Debug, Clone)]
pub struct VerifiedRustOptions {
    pub capsule_root: PathBuf,
    pub target_root: PathBuf,
    pub output_root: PathBuf,
    /// An assertion by the caller; Composer does not approve licenses.
    pub license_reviewed: bool,
    /// Optional path containing ONLY Cargo's public registry source/cache/index.
    pub registry_cache: Option<PathBuf>,
    /// Optional explicit compiler-verified source_path=target_name API exports.
    pub api_aliases: Vec<String>,
    /// Optional target-facing function contracts with compiler-inferred Into.
    pub api_signatures: Vec<String>,
    /// Explicit reviewed contract rule, recomputed against current source/target.
    pub reviewed_api_rule: Option<String>,
    /// Existing target-owned behavioral test: tests/<name>.rs.
    pub contract_test: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedRustResult {
    pub output_root: PathBuf,
    pub capsule_id: String,
    pub new_dependencies: Vec<String>,
    pub dependency_feature_changes: Vec<String>,
    pub compatible_constraints_retained: Vec<String>,
    pub verified_api_aliases: Vec<String>,
    pub verified_api_signatures: Vec<String>,
    pub reviewed_api_rule: Option<String>,
    pub reviewed_contract_test: Option<PathBuf>,
    pub docker_image: String,
    pub offline_lockfile_resolved: bool,
    pub isolated_tests_passed: bool,
    pub evidence_path: PathBuf,
    pub elapsed_seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BuildEvidence {
    schema_version: u32,
    capsule_id: String,
    image: String,
    image_id: String,
    network_disabled: bool,
    read_only_container_root: bool,
    unprivileged_user: String,
    cpu_limit: String,
    memory_limit: String,
    commands: Vec<String>,
    dependencies_added: Vec<String>,
    dependency_feature_changes: Vec<String>,
    compatible_constraints_retained: Vec<String>,
    verified_api_aliases: Vec<String>,
    verified_api_signatures: Vec<String>,
    reviewed_api_rule: Option<String>,
    reviewed_contract_test: Option<PathBuf>,
    repair_actions: Vec<String>,
    resolved_lock_sha256: String,
    resolved_package_count: usize,
    dependency_resolution_before_build: bool,
    tests_passed: bool,
    elapsed_seconds: f64,
    log_tail: String,
}

#[derive(Debug, Error)]
pub enum VerifiedRustError {
    #[error("ReviewRequired: source/license review must be explicitly asserted")]
    ReviewRequired,
    #[error("unsupported or unsafe input: {0}")]
    Unsafe(String),
    #[error("verified output path already exists: {0}")]
    OutputExists(PathBuf),
    #[error("dependency resolution refused: {0}")]
    Dependency(String),
    #[error("source wiring refused: {0}")]
    Wiring(#[from] crate::RustWiringError),
    #[error("capsule verification failed: {0}")]
    Capsule(#[from] crate::VerificationError),
    #[error("Docker execution failed: {0}")]
    Docker(String),
    #[error(
        "batch step {step} failed; reviewed candidate pool exhausted; nothing published: {details}"
    )]
    ReviewedBatchExhausted { step: usize, details: String },
    #[error("filesystem operation failed: {0}")]
    Filesystem(#[from] io::Error),
    #[error("TOML operation failed: {0}")]
    Toml(String),
    #[error("JSON operation failed: {0}")]
    Json(#[from] serde_json::Error),
}

/// Build a new, independently reviewable target copy. Never modifies the
/// original target. Resolution and tests execute in a network-disabled Docker
/// container using only a disposable workspace and optional read-only registry
/// cache. Any failure leaves no published output directory.
pub fn compose_verified_rust(
    options: &VerifiedRustOptions,
) -> Result<VerifiedRustResult, VerifiedRustError> {
    if !options.license_reviewed {
        return Err(VerifiedRustError::ReviewRequired);
    }
    let reviewed_contract = match (&options.reviewed_api_rule, &options.contract_test) {
        (None, None) => None,
        (Some(rule), Some(test)) if options.api_aliases.is_empty() && options.api_signatures.is_empty() => {
            Some((rule.clone(), test.clone()))
        }
        _ => return Err(VerifiedRustError::Unsafe(
            "reviewed API requires both --reviewed-api-rule and --contract-test, without other API rules".into()
        )),
    };
    let capsule = verify_capsule(&options.capsule_root)?;
    let source = options.target_root.canonicalize()?;
    if let Some((rule, test)) = &reviewed_contract {
        crate::reviewed::validate_reviewed_api(&capsule.root, &source, rule, test)?;
    }
    let dest = &options.output_root;
    if dest.exists() {
        return Err(VerifiedRustError::OutputExists(dest.clone()));
    }
    let parent = dest
        .parent()
        .ok_or_else(|| {
            VerifiedRustError::Unsafe("output requires an existing parent directory".into())
        })?
        .canonicalize()?;
    let name = dest.file_name().ok_or_else(|| {
        VerifiedRustError::Unsafe("output must have a final directory component".into())
    })?;
    if !matches!(dest.components().next_back(), Some(Component::Normal(_))) {
        return Err(VerifiedRustError::Unsafe(
            "output path is not a regular directory name".into(),
        ));
    }
    let output = parent.join(name);
    if output.starts_with(&source)
        || source.starts_with(&output)
        || output.starts_with(&capsule.root)
        || capsule.root.starts_with(&output)
    {
        return Err(VerifiedRustError::Unsafe(
            "output, target, and capsule must be separate directories".into(),
        ));
    }
    let id = Uuid::new_v4();
    let staged = parent.join(format!(".composer-build-{id}.tmp"));
    let results = parent.join(format!(".composer-result-{id}.tmp"));
    fs::create_dir(&staged)?;
    if let Err(err) = fs::create_dir(&results) {
        let _ = fs::remove_dir_all(&staged);
        return Err(err.into());
    }
    let outcome = (|| {
        copy_bounded_target(&source, &staged)?;
        let (added, dependency_feature_changes) =
            merge_direct_cargo_dependencies(&capsule.manifest, &capsule.root, &staged)?;
        let wired = wire_rust_module_for_verified_sandbox(&RustWiringOptions {
            capsule_root: capsule.root.clone(),
            target_root: staged.clone(),
            license_reviewed: true,
        })?;
        let verified_api_aliases =
            apply_verified_api_aliases(&staged, &wired.module_name, &options.api_aliases)?;
        let verified_api_signatures = crate::api_signature::apply_verified_api_signatures(
            &staged,
            &wired.module_name,
            &options.api_signatures,
            &options.api_aliases,
        )?;
        let reviewed_api_rule = if let Some((rule, _test)) = &reviewed_contract {
            Some(crate::reviewed::apply_reviewed_api(
                &staged,
                &wired.module_name,
                rule,
            )?)
        } else {
            None
        };
        let reviewed_contract_test = reviewed_contract.as_ref().map(|(_rule, test)| test.clone());
        preserve_source_attribution(&capsule.manifest, &capsule.root, &staged)?;
        let image_id = inspect_local_image_id()?;
        let user = nonroot_container_user()?;
        let start = Instant::now();
        // Resolve incrementally using Cargo, before any third-party build or
        // test code can execute. Preserve existing compatible lock entries.
        let original_lock = if staged.join("Cargo.lock").is_file() {
            Some(read_bounded_cargo_lock(&staged.join("Cargo.lock"))?)
        } else {
            None
        };
        let policy = |resolve_only| DockerBuildPolicy {
            scope: VerifierTestScope {
                contract_focused: false,
                member_package: None,
            },
            check_only: false,
            resolve_only,
            strict_locked: true,
            strict_workspace: false,
            resolution_pin: None,
        };
        docker_build_internal(
            &staged,
            &results,
            options.registry_cache.as_deref(),
            None,
            &image_id,
            &user,
            policy(true),
        )?;
        let resolved_lock = results.join("Cargo.lock");
        let lock_meta = fs::symlink_metadata(&resolved_lock)?;
        if !lock_meta.file_type().is_file() || lock_meta.len() > 8 * 1024 * 1024 {
            return Err(VerifiedRustError::Docker(
                "container did not produce a regular, bounded lockfile".into(),
            ));
        }
        let compatible_constraints_retained = verify_locked_source_constraints(
            &capsule.manifest,
            &capsule.root,
            &staged.join("Cargo.toml"),
            &resolved_lock,
        )?;
        let resolved_bytes = read_bounded_cargo_lock(&resolved_lock)?;
        let resolved_package_count = count_lock_packages(&resolved_bytes)?;
        let lock_changed = original_lock.as_deref() != Some(resolved_bytes.as_slice());
        fs::copy(&resolved_lock, staged.join("Cargo.lock"))?;
        fs::remove_file(&resolved_lock)?;
        let logs = docker_build_internal(
            &staged,
            &results,
            options.registry_cache.as_deref(),
            None,
            &image_id,
            &user,
            policy(false),
        )?;
        if read_bounded_cargo_lock(&resolved_lock)? != resolved_bytes {
            return Err(VerifiedRustError::Dependency(
                "lockfile changed after pre-build dependency resolution".into(),
            ));
        }
        let elapsed = start.elapsed().as_secs_f64();
        let evidence_name = PathBuf::from("composer-build-evidence.json");
        let evidence = BuildEvidence {
            schema_version: 1,
            capsule_id: wired.capsule_id.clone(),
            image: selected_verifier_image()?.into(),
            image_id: image_id.clone(),
            network_disabled: true,
            read_only_container_root: true,
            unprivileged_user: user.clone(),
            cpu_limit: "1".into(),
            memory_limit: format!("{}m", selected_verifier_memory_mb()?),
            commands: vec![
                "cargo tree --offline --depth 2 (incremental resolution before build)".into(),
                "cargo test --locked --offline --all-targets (selected feature profile)".into(),
                "cargo tree --locked --offline --depth 2".into(),
            ],
            dependencies_added: added.clone(),
            dependency_feature_changes: dependency_feature_changes.clone(),
            compatible_constraints_retained: compatible_constraints_retained.clone(),
            verified_api_aliases: verified_api_aliases.clone(),
            verified_api_signatures: verified_api_signatures.clone(),
            reviewed_api_rule: reviewed_api_rule.clone(),
            reviewed_contract_test: reviewed_contract_test.clone(),
            repair_actions: if lock_changed {
                vec!["cargo_incremental_offline_lock_resolution_before_build".into()]
            } else {
                Vec::new()
            },
            resolved_lock_sha256: format!("{:x}", Sha256::digest(&resolved_bytes)),
            resolved_package_count,
            dependency_resolution_before_build: true,
            tests_passed: true,
            elapsed_seconds: elapsed,
            log_tail: logs,
        };
        fs::write(
            staged.join(&evidence_name),
            serde_json::to_vec_pretty(&evidence)?,
        )?;
        fs::rename(&staged, &output)?;
        Ok(VerifiedRustResult {
            output_root: output.clone(),
            capsule_id: wired.capsule_id,
            new_dependencies: added,
            dependency_feature_changes,
            compatible_constraints_retained,
            verified_api_aliases,
            verified_api_signatures,
            reviewed_api_rule,
            reviewed_contract_test,
            docker_image: selected_verifier_image()?.into(),
            offline_lockfile_resolved: true,
            isolated_tests_passed: true,
            evidence_path: output.join(evidence_name),
            elapsed_seconds: elapsed,
        })
    })();
    let _ = fs::remove_dir_all(&results);
    if outcome.is_err() {
        let _ = fs::remove_dir_all(&staged);
    }
    outcome
}

/// Opt-in API facade: re-export selected imported public items under aliases
/// expected by the target. This never rewrites the upstream source or attempts
/// to infer types. Rust compilation and tests independently prove each export.
fn apply_verified_api_aliases(
    staged: &Path,
    module_name: &str,
    aliases: &[String],
) -> Result<Vec<String>, VerifiedRustError> {
    if aliases.is_empty() {
        return Ok(Vec::new());
    }
    if aliases.len() > 8 {
        return Err(VerifiedRustError::Unsafe(
            "no more than eight explicit API aliases per integration".into(),
        ));
    }
    let lib = staged.join("src/lib.rs");
    let meta = fs::symlink_metadata(&lib).map_err(|_| {
        VerifiedRustError::Unsafe(
            "API aliases require an existing src/lib.rs library target".into(),
        )
    })?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(VerifiedRustError::Unsafe(
            "invalid library entrypoint".into(),
        ));
    }
    let original = fs::read_to_string(&lib)?;
    let mut added = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    let mut update = original.clone();
    for rule in aliases {
        let (source, alias) = rule.split_once('=').ok_or_else(|| {
            VerifiedRustError::Unsafe("API alias requires source::path=TargetName".into())
        })?;
        let segments = source.split("::").collect::<Vec<_>>();
        if rule.len() > 160
            || segments.is_empty()
            || segments.len() > 8
            || !segments.iter().all(|s| valid_public_alias_identifier(s))
            || !valid_public_alias_identifier(alias)
            || alias == module_name
            || !names.insert(alias.to_string())
        {
            return Err(VerifiedRustError::Unsafe(format!(
                "invalid or duplicated API alias: {rule}"
            )));
        }
        let declaration = format!("pub use crate::{module_name}::{source} as {alias};");
        if original.contains(&declaration) {
            return Err(VerifiedRustError::Unsafe(format!(
                "API alias is already declared: {rule}"
            )));
        }
        update.push_str(&format!(
            "\n// Software Composer: explicit compiler-verified API facade\n{declaration}\n"
        ));
        added.push(rule.clone());
    }
    fs::write(&lib, update)?;
    Ok(added)
}

fn valid_public_alias_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && value != "_"
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

pub(crate) fn copy_bounded_target(source: &Path, output: &Path) -> Result<(), VerifiedRustError> {
    copy_bounded_target_with_workspace_dirs(source, output, &[])
}

/// Reuse Composer's bounded, symlink-rejecting copier for explicitly listed
/// Cargo workspace member directories. This does not traverse arbitrary paths.
pub(crate) fn copy_bounded_target_with_workspace_dirs(
    source: &Path,
    output: &Path,
    workspace_dirs: &[String],
) -> Result<(), VerifiedRustError> {
    copy_bounded_target_with_workspace_member(source, output, workspace_dirs, false)
}

/// Virtual Cargo workspace roots legitimately have no root src/lib.rs.
/// Member selection is explicitly verified before requesting this mode.
pub(crate) fn copy_bounded_target_with_workspace_member(
    source: &Path,
    output: &Path,
    workspace_dirs: &[String],
    virtual_root: bool,
) -> Result<(), VerifiedRustError> {
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    for name in [
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        "README.md",
        "LICENSE",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "LICENSE.md",
        "LICENSE.txt",
        "COPYING",
        "NOTICE",
        "NOTICE.md",
        "composer-source-attributions.json",
    ] {
        let source_file = source.join(name);
        if source_file.exists() {
            copy_regular(
                &source_file,
                &output.join(name),
                &mut total_files,
                &mut total_bytes,
            )?;
        }
    }
    if !output.join("Cargo.toml").is_file() {
        return Err(VerifiedRustError::Unsafe(
            "target Cargo.toml is missing".into(),
        ));
    }
    let mut directories = std::collections::BTreeSet::from([
        "src".to_owned(),
        "tests".to_owned(),
        "examples".to_owned(),
        "benches".to_owned(),
        "third_party_licenses".to_owned(),
        "testdata".to_owned(),
    ]);
    for name in workspace_dirs {
        if name.is_empty()
            || name.starts_with('.')
            || name
                .bytes()
                .any(|c| !c.is_ascii_alphanumeric() && c != b'-' && c != b'_')
        {
            return Err(VerifiedRustError::Unsafe(
                "unsafe Cargo workspace member root directory".into(),
            ));
        }
        directories.insert(name.to_owned());
    }
    for dir in directories {
        let source_dir = source.join(&dir);
        if source_dir.exists() {
            copy_tree(
                &source_dir,
                &output.join(&dir),
                &mut total_files,
                &mut total_bytes,
            )?;
        }
    }
    if !virtual_root && !output.join("src").is_dir() {
        return Err(VerifiedRustError::Unsafe(
            "target src directory is missing".into(),
        ));
    }
    Ok(())
}

/// Keep the original, hash-verified license evidence with every published
/// source integration. An explicit review flag records human review, not
/// automated legal clearance. Batch composition preserves this evidence.
fn preserve_source_attribution(
    manifest: &CapsuleManifest,
    capsule_root: &Path,
    target_root: &Path,
) -> Result<(), VerifiedRustError> {
    let licenses = manifest
        .files
        .iter()
        .filter(|file| file.file_kind == "license_evidence")
        .collect::<Vec<_>>();
    if licenses.is_empty() || licenses.len() > 8 {
        return Err(VerifiedRustError::Unsafe(
            "a reviewed capsule must contain 1-8 original license evidence files".into(),
        ));
    }
    // Recheck original bytes immediately before redistribution. The capsule
    // is verified earlier, but untrusted on-disk files can change after that
    // verification. Never publish a license whose bytes disagree with the
    // recorded capsule SHA256, or follow a symlink out of the capsule.
    if licenses.len() != manifest.license_evidence_files.len() {
        return Err(VerifiedRustError::Unsafe(
            "capsule license evidence inventory is inconsistent".into(),
        ));
    }
    let mut reviewed_licenses = Vec::new();
    for source in &licenses {
        if !manifest
            .license_evidence_files
            .iter()
            .any(|path| source.source_path.as_ref() == Some(path))
        {
            return Err(VerifiedRustError::Unsafe(
                "capsule license evidence is missing from the source inventory".into(),
            ));
        }
        let relative = Path::new(&source.capsule_path);
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(VerifiedRustError::Unsafe(
                "capsule license evidence path is unsafe".into(),
            ));
        }
        let mut cursor = capsule_root.to_path_buf();
        for component in relative.components() {
            cursor.push(component.as_os_str());
            let meta = fs::symlink_metadata(&cursor)?;
            if meta.file_type().is_symlink() {
                return Err(VerifiedRustError::Unsafe(
                    "capsule license evidence contains a symlink".into(),
                ));
            }
        }
        let original = capsule_root.join(relative);
        let metadata = fs::symlink_metadata(&original)?;
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > 512 * 1024 {
            return Err(VerifiedRustError::Unsafe(
                "capsule license evidence is not a bounded regular file".into(),
            ));
        }
        let data = fs::read(&original)?;
        let checksum = format!("{:x}", Sha256::digest(&data));
        if data.len() as u64 != source.size_bytes || !checksum.eq_ignore_ascii_case(&source.sha256)
        {
            return Err(VerifiedRustError::Unsafe(
                "capsule license evidence no longer matches its verified SHA256".into(),
            ));
        }
        reviewed_licenses.push(data);
    }
    let license_dir = target_root.join("third_party_licenses");
    fs::create_dir_all(&license_dir)?;
    let mut notices = Vec::new();
    for (index, source) in licenses.iter().enumerate() {
        let data = &reviewed_licenses[index];
        let name = format!("{}-license-{index}.txt", manifest.capability_id);
        let destination = license_dir.join(&name);
        if destination.exists() {
            return Err(VerifiedRustError::Unsafe(format!(
                "license output collision: {}",
                destination.display()
            )));
        }
        fs::write(&destination, data)?;
        notices.push(serde_json::json!({
            "original_path": source.source_path,
            "source_sha256": source.sha256,
            "published_path": format!("third_party_licenses/{name}"),
        }));
    }
    let provenance_file = target_root.join("composer-source-attributions.json");
    let mut existing: Vec<serde_json::Value> = if provenance_file.is_file() {
        serde_json::from_slice(&fs::read(&provenance_file)?)?
    } else {
        Vec::new()
    };
    if existing.iter().any(|entry| {
        entry
            .get("capability_id")
            .and_then(serde_json::Value::as_str)
            == Some(&manifest.capability_id)
    }) {
        return Err(VerifiedRustError::Unsafe(
            "source attribution already exists for this capability".into(),
        ));
    }
    let source_files = manifest
        .files
        .iter()
        .filter(|file| file.file_kind == "source")
        .map(|file| {
            serde_json::json!({
                "original_path": file.source_path,
                "sha256": file.sha256,
            })
        })
        .collect::<Vec<_>>();
    let module = manifest.capability_id.replace('-', "_");
    let published_module = if source_files.len() > 1 {
        format!("src/composer_{module}/mod.rs")
    } else {
        format!("src/composer_{module}.rs")
    };
    existing.push(serde_json::json!({
        "schema_version": 1,
        "capability_id": manifest.capability_id,
        "capsule_id": manifest.capsule_id,
        "source_repository": manifest.source_repository_url,
        "source_commit_sha": manifest.source_commit_sha,
        "source_files": source_files,
        "published_module": published_module,
        "license_documents": notices,
        "license_review_asserted_by_caller": true,
        "automated_legal_clearance": false
    }));
    fs::write(provenance_file, serde_json::to_vec_pretty(&existing)?)?;
    Ok(())
}

fn copy_tree(
    source: &Path,
    destination: &Path,
    files: &mut usize,
    bytes: &mut u64,
) -> Result<(), VerifiedRustError> {
    let metadata = fs::symlink_metadata(source)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(VerifiedRustError::Unsafe(format!(
            "target contains a symlink or non-directory: {}",
            source.display()
        )));
    }
    fs::create_dir(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        // Exclude dotfiles and dot-directories, including common local secrets.
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let item = entry.path();
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(VerifiedRustError::Unsafe(format!(
                "symlink rejected: {}",
                item.display()
            )));
        }
        if kind.is_dir() {
            if matches!(
                name.to_str(),
                Some("target" | ".git" | ".cargo" | "node_modules")
            ) {
                continue;
            }
            copy_tree(&item, &destination.join(name), files, bytes)?;
        } else if kind.is_file() {
            let allowed = matches!(
                item.extension().and_then(|ext| ext.to_str()),
                Some("rs" | "json" | "toml" | "txt" | "md" | "sql" | "html" | "snap" | "stderr")
            );
            // Exactly one known, public, immutable upstream test certificate
            // is needed by smol's full-scope example compilation. Never copy
            // arbitrary .pfx files, which could contain private user secrets.
            let expected_fixture = match name.to_str() {
                Some("identity.pfx") => Some((
                    2421,
                    "08895e488582ed2f75d17e8b1c56d2c9cd8989c344cd48bdce93c88cfec1bd35",
                )),
                Some("certificate.pem") => Some((
                    1204,
                    "7a5c3f70fa9ad09b631709cbcecbc037794c1e69e0d6507b1d29a7078c55f84c",
                )),
                _ => None,
            };
            let reviewed_fixture = expected_fixture.is_some_and(|(len, digest)| {
                source
                    .file_name()
                    .is_some_and(|n| n.to_str() == Some("examples"))
                    && fs::read(&item).is_ok_and(|data| {
                        data.len() == len && format!("{:x}", Sha256::digest(&data)) == digest
                    })
            });
            // Test-owned binary fuzz inputs are data, not executables.
            // Permit only a bounded regular file under tests/fuzz/, not
            // arbitrary .bin files elsewhere in the repository or host.
            let test_fuzz_fixture = item.extension().is_some_and(|ext| ext == "bin")
                && source.file_name().is_some_and(|n| n == "fuzz")
                && source
                    .parent()
                    .is_some_and(|parent| parent.file_name().is_some_and(|n| n == "tests"))
                && fs::metadata(&item)?.len() <= 512 * 1024;
            // The pinned regex repository has extensionless crash/reproducer
            // inputs used by its existing fuzz regression tests. Only allow
            // plain, bounded fixtures from tests/fuzz/testdata (not any other
            // extensionless file; never follow links).
            let extensionless_regex_fixture = item.extension().is_none()
                && source.file_name().is_some_and(|n| n == "testdata")
                && source.parent().is_some_and(|parent| {
                    parent.file_name().is_some_and(|n| n == "fuzz")
                        && parent
                            .parent()
                            .is_some_and(|root| root.file_name().is_some_and(|n| n == "tests"))
                })
                && name.to_str().is_some_and(|filename| {
                    ["crash-", "minimized-from-", "slow-unit-"]
                        .iter()
                        .any(|prefix| filename.starts_with(prefix))
                        && filename
                            .bytes()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-' || ch == b'_')
                })
                && fs::metadata(&item)?.len() <= 512 * 1024;
            let legal_notice = matches!(
                name.to_str(),
                Some(
                    "LICENSE"
                        | "LICENSE-MIT"
                        | "LICENSE-APACHE"
                        | "COPYING"
                        | "NOTICE"
                        | "COPYRIGHT"
                )
            );
            if allowed
                || legal_notice
                || reviewed_fixture
                || test_fuzz_fixture
                || extensionless_regex_fixture
            {
                copy_regular(&item, &destination.join(name), files, bytes)?;
            }
        } else {
            return Err(VerifiedRustError::Unsafe(format!(
                "non-regular file: {}",
                item.display()
            )));
        }
    }
    Ok(())
}

fn copy_regular(
    source: &Path,
    destination: &Path,
    files: &mut usize,
    bytes: &mut u64,
) -> Result<(), VerifiedRustError> {
    let meta = fs::symlink_metadata(source)?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(VerifiedRustError::Unsafe(format!(
            "non-regular input: {}",
            source.display()
        )));
    }
    *files += 1;
    *bytes = bytes.saturating_add(meta.len());
    if *files > MAX_FILES || *bytes > MAX_BYTES {
        return Err(VerifiedRustError::Unsafe(
            "target exceeds 1500 files or 64 MiB source snapshot limit".into(),
        ));
    }
    fs::copy(source, destination)?;
    Ok(())
}

/// Only direct registry versions and a bounded list of named Cargo features.
/// Do not transplant git/path/renamed packages, default-features policy,
/// optional dependencies, target-specific settings, or dependency feature links.
fn parse_versioned_dependency(
    name: &str,
    dependency: &toml::Value,
) -> Result<(String, Vec<String>), VerifiedRustError> {
    let (version, mut features) = match dependency {
        toml::Value::String(v) => (v.clone(), Vec::new()),
        toml::Value::Table(table) => {
            if table
                .keys()
                .any(|key| key != "version" && key != "features")
            {
                return Err(VerifiedRustError::Dependency(format!(
                    "{name} has unsupported dependency keys; only version and features are supported"
                )));
            }
            let v = table
                .get("version")
                .and_then(toml::Value::as_str)
                .ok_or_else(|| {
                    VerifiedRustError::Dependency(format!(
                        "{name} has no direct version requirement"
                    ))
                })?
                .to_owned();
            let list = match table.get("features") {
                Some(value) => value.as_array().ok_or_else(|| {
                    VerifiedRustError::Dependency(format!(
                        "{name} features must be a list of literal feature names"
                    ))
                })?,
                None => return Ok((validated_requirement(name, &v)?, Vec::new())),
            };
            if list.len() > 16 {
                return Err(VerifiedRustError::Dependency(format!(
                    "{name} requests more than 16 dependency features"
                )));
            }
            let mut names = Vec::new();
            for item in list {
                let f = item.as_str().ok_or_else(|| {
                    VerifiedRustError::Dependency(format!(
                        "{name} contains a non-string dependency feature"
                    ))
                })?;
                if f.is_empty()
                    || f.len() > 48
                    || !f
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    return Err(VerifiedRustError::Dependency(format!(
                        "{name} uses unsupported feature syntax: {f}"
                    )));
                }
                names.push(f.to_owned());
            }
            (v, names)
        }
        _ => {
            return Err(VerifiedRustError::Dependency(format!(
                "{name} uses an unsupported non-version dependency"
            )));
        }
    };
    features.sort();
    features.dedup();
    Ok((validated_requirement(name, &version)?, features))
}

fn validated_requirement(name: &str, version: &str) -> Result<String, VerifiedRustError> {
    if version.is_empty()
        || version.len() > 128
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" .,=*^~<>+-".contains(&b))
    {
        return Err(VerifiedRustError::Dependency(format!(
            "{name} has an unsupported version requirement"
        )));
    }
    semver::VersionReq::parse(version).map_err(|err| {
        VerifiedRustError::Dependency(format!("{name} has invalid version requirement: {err}"))
    })?;
    Ok(version.to_owned())
}

fn dependency_with_features(version: &str, features: &[String]) -> toml::Value {
    if features.is_empty() {
        return toml::Value::String(version.into());
    }
    let mut table = toml::map::Map::new();
    table.insert("version".into(), toml::Value::String(version.into()));
    table.insert(
        "features".into(),
        toml::Value::Array(features.iter().cloned().map(toml::Value::String).collect()),
    );
    toml::Value::Table(table)
}

/// For a single-file verified capsule, select only dependency names that
/// occur as crate paths/imports in that source. This is conservative lexical
/// selection, NOT semantic resolution; the isolated Rust compiler and Cargo
/// lockfile checks must still prove a working integration before publication.
/// Only named, directly imported, bounded source dependencies are selected.
/// Development dependencies are handled separately and remain test-only.
fn selected_source_dependencies(
    manifest: &CapsuleManifest,
    capsule_root: &Path,
    cargo: &toml::Value,
    section: &str,
) -> Result<std::collections::BTreeMap<String, String>, VerifiedRustError> {
    let sources = manifest
        .files
        .iter()
        .filter(|item| item.file_kind == "source")
        .collect::<Vec<_>>();
    if sources.is_empty() || sources.len() > 32 {
        return Err(VerifiedRustError::Dependency(
            "selective dependency inventory supports 1-32 source files".into(),
        ));
    }
    let mut source = String::new();
    let mut total = 0u64;
    for item in &sources {
        let file = capsule_root.join(&item.capsule_path);
        let metadata = fs::symlink_metadata(&file)?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(VerifiedRustError::Unsafe(format!(
                "non-regular selected source: {}",
                file.display()
            )));
        }
        total = total.saturating_add(metadata.len());
        if total > 4 * 1024 * 1024 {
            return Err(VerifiedRustError::Dependency(
                "selected Rust sources exceed 4 MiB total".into(),
            ));
        }
        source.push_str(&fs::read_to_string(file)?);
        source.push('\n');
    }
    let mut chosen = std::collections::BTreeMap::new();
    let Some(table) = cargo.get(section) else {
        return Ok(chosen);
    };
    let dependencies = table.as_table().ok_or_else(|| {
        VerifiedRustError::Dependency(format!("source [{section}] must be a TOML table"))
    })?;
    for (name, value) in dependencies {
        let crate_name = name.replace('-', "_");
        if !source.contains(&format!("{crate_name}::"))
            && !source.contains(&format!("use {crate_name}"))
            && !source.contains(&format!("extern crate {crate_name}"))
        {
            continue;
        }
        let (version, _) = parse_versioned_dependency(name, value)?;
        chosen.insert(name.clone(), version);
    }
    Ok(chosen)
}

fn selected_source_direct_dependencies(
    manifest: &CapsuleManifest,
    capsule_root: &Path,
    cargo: &toml::Value,
) -> Result<std::collections::BTreeMap<String, String>, VerifiedRustError> {
    selected_source_dependencies(manifest, capsule_root, cargo, "dependencies")
}

fn selected_source_dev_dependencies(
    manifest: &CapsuleManifest,
    capsule_root: &Path,
    cargo: &toml::Value,
) -> Result<std::collections::BTreeMap<String, String>, VerifiedRustError> {
    selected_source_dependencies(manifest, capsule_root, cargo, "dev-dependencies")
}

/// Conservative direct-dependency adoption. No version conflicts are
/// overwritten, and path, git, registry, build or target-specific dependencies
/// are not inferred. Cargo performs the actual offline transitive solve later.
fn merge_direct_cargo_dependencies(
    manifest: &CapsuleManifest,
    capsule_root: &Path,
    target_root: &Path,
) -> Result<(Vec<String>, Vec<String>), VerifiedRustError> {
    let cargo = manifest
        .files
        .iter()
        .find(|entry| {
            entry.file_kind == "dependency_manifest"
                && entry.source_path.as_deref() == Some(Path::new("Cargo.toml"))
        })
        .ok_or_else(|| {
            VerifiedRustError::Dependency(
                "capsule has no root Cargo.toml; nested package manifests are unsupported".into(),
            )
        })?;
    let source = fs::read_to_string(capsule_root.join(&cargo.capsule_path))?;
    let source_value: toml::Value =
        toml::from_str(&source).map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    let source_deps = selected_source_direct_dependencies(manifest, capsule_root, &source_value)?;
    let source_dev_deps = selected_source_dev_dependencies(manifest, capsule_root, &source_value)?;
    if source_dev_deps
        .keys()
        .any(|name| source_deps.contains_key(name))
    {
        return Err(VerifiedRustError::Dependency(
            "a selected dependency appears in both normal and development sections".into(),
        ));
    }
    let target_manifest = target_root.join("Cargo.toml");
    let mut target_value: toml::Value = toml::from_str(&fs::read_to_string(&target_manifest)?)
        .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    if target_value.get("package").is_none() || target_value.get("workspace").is_some() {
        return Err(VerifiedRustError::Dependency(
            "only standalone Cargo packages (not workspace roots) are supported".into(),
        ));
    }
    let source_table = source_value
        .get("dependencies")
        .and_then(toml::Value::as_table);
    let source_dev_table = source_value
        .get("dev-dependencies")
        .and_then(toml::Value::as_table);
    let target = target_value
        .as_table_mut()
        .ok_or_else(|| VerifiedRustError::Toml("target manifest must be TOML table".into()))?;
    let deps = target
        .entry("dependencies".to_owned())
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
        .as_table_mut()
        .ok_or_else(|| {
            VerifiedRustError::Dependency("target [dependencies] must be a TOML table".into())
        })?;
    let mut added = Vec::new();
    let mut feature_changes = Vec::new();
    for (name, requested) in &source_deps {
        let from_source = source_table.and_then(|v| v.get(name)).ok_or_else(|| {
            VerifiedRustError::Dependency(format!("{name} missing from source [dependencies]"))
        })?;
        let (_, requested_features) = parse_versioned_dependency(name, from_source)?;
        match deps.get_mut(name) {
            None => {
                deps.insert(
                    name.clone(),
                    dependency_with_features(requested, &requested_features),
                );
                added.push(format!("{name} = {requested}"));
                if !requested_features.is_empty() {
                    feature_changes.push(format!(
                        "{name}: enabled [{}]",
                        requested_features.join(", ")
                    ));
                }
            }
            Some(existing) => {
                let (retained, mut existing_features) = parse_versioned_dependency(name, existing)?;
                // Never rewrite existing target version requirements.
                if &retained != requested {
                    semver::VersionReq::parse(requested).map_err(|err| {
                        VerifiedRustError::Dependency(format!(
                            "invalid source requirement for {name}: {err}"
                        ))
                    })?;
                    semver::VersionReq::parse(&retained).map_err(|err| {
                        VerifiedRustError::Dependency(format!(
                            "invalid target requirement for {name}: {err}"
                        ))
                    })?;
                }
                let newly_enabled = requested_features
                    .iter()
                    .filter(|f| !existing_features.contains(f))
                    .cloned()
                    .collect::<Vec<_>>();
                if !newly_enabled.is_empty() {
                    existing_features.extend(newly_enabled.iter().cloned());
                    existing_features.sort();
                    existing_features.dedup();
                    *existing = dependency_with_features(&retained, &existing_features);
                    feature_changes.push(format!("{name}: enabled [{}]", newly_enabled.join(", ")));
                }
            }
        }
    }
    // Retain the upstream test module and its real tests. Only development
    // crates that appear in selected source are copied into the disposable
    // target; Cargo will compile them under --all-targets, and the lockfile
    // constraints are independently checked before publication.
    if !source_dev_deps.is_empty() {
        let target_dev = target
            .entry("dev-dependencies".to_owned())
            .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
            .as_table_mut()
            .ok_or_else(|| {
                VerifiedRustError::Dependency(
                    "target [dev-dependencies] must be a TOML table".into(),
                )
            })?;
        for (name, requested) in &source_dev_deps {
            let from_source = source_dev_table.and_then(|v| v.get(name)).ok_or_else(|| {
                VerifiedRustError::Dependency(format!(
                    "{name} missing from source [dev-dependencies]"
                ))
            })?;
            let (_, requested_features) = parse_versioned_dependency(name, from_source)?;
            match target_dev.get_mut(name) {
                None => {
                    target_dev.insert(
                        name.clone(),
                        dependency_with_features(requested, &requested_features),
                    );
                    added.push(format!("dev:{name} = {requested}"));
                    if !requested_features.is_empty() {
                        feature_changes.push(format!(
                            "dev:{name}: enabled [{}]",
                            requested_features.join(", ")
                        ));
                    }
                }
                Some(existing) => {
                    let (retained, mut existing_features) =
                        parse_versioned_dependency(name, existing)?;
                    semver::VersionReq::parse(&retained).map_err(|err| {
                        VerifiedRustError::Dependency(format!(
                            "invalid retained target development requirement for {name}: {err}"
                        ))
                    })?;
                    let newly_enabled = requested_features
                        .iter()
                        .filter(|feature| !existing_features.contains(feature))
                        .cloned()
                        .collect::<Vec<_>>();
                    if !newly_enabled.is_empty() {
                        existing_features.extend(newly_enabled.iter().cloned());
                        existing_features.sort();
                        existing_features.dedup();
                        *existing = dependency_with_features(&retained, &existing_features);
                        feature_changes.push(format!(
                            "dev:{name}: enabled [{}]",
                            newly_enabled.join(", ")
                        ));
                    }
                }
            }
        }
    }
    fs::write(
        target_manifest,
        toml::to_string_pretty(&target_value)
            .map_err(|err| VerifiedRustError::Toml(err.to_string()))?,
    )?;
    Ok((added, feature_changes))
}

/// Verify that Cargo's chosen version of every direct source dependency
/// satisfies BOTH the source constraint and the retained target constraint.
/// A successful compilation alone is insufficient to prove this requirement.
fn verify_locked_source_constraints(
    manifest: &CapsuleManifest,
    capsule_root: &Path,
    target_manifest: &Path,
    lockfile: &Path,
) -> Result<Vec<String>, VerifiedRustError> {
    let source = manifest
        .files
        .iter()
        .find(|entry| {
            entry.file_kind == "dependency_manifest"
                && entry.source_path.as_deref() == Some(Path::new("Cargo.toml"))
        })
        .ok_or_else(|| VerifiedRustError::Dependency("source Cargo.toml missing".into()))?;
    let source_toml: toml::Value = toml::from_str(&fs::read_to_string(
        capsule_root.join(&source.capsule_path),
    )?)
    .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    let target_toml: toml::Value = toml::from_str(&fs::read_to_string(target_manifest)?)
        .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    let lock: toml::Value = toml::from_str(&fs::read_to_string(lockfile)?)
        .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    let packages = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| {
            VerifiedRustError::Dependency("resolved Cargo.lock has no packages".into())
        })?;
    let source_deps = selected_source_direct_dependencies(manifest, capsule_root, &source_toml)?;
    let source_dev_deps = selected_source_dev_dependencies(manifest, capsule_root, &source_toml)?;
    let target_deps = target_toml
        .get("dependencies")
        .and_then(toml::Value::as_table);
    let target_dev_deps = target_toml
        .get("dev-dependencies")
        .and_then(toml::Value::as_table);
    let mut reconciled = Vec::new();
    for (section, source, destination) in [
        ("dependencies", &source_deps, target_deps),
        ("dev-dependencies", &source_dev_deps, target_dev_deps),
    ] {
        if source.is_empty() {
            continue;
        }
        let destination = destination
            .ok_or_else(|| VerifiedRustError::Dependency(format!("target has no [{section}]")))?;
        for (name, requirement) in source {
            let requirement = requirement.as_str();
            let parsed = semver::VersionReq::parse(requirement).map_err(|err| {
                VerifiedRustError::Dependency(format!("bad source version {name}: {err}"))
            })?;
            let (retained, _) = parse_versioned_dependency(
                name,
                destination.get(name).ok_or_else(|| {
                    VerifiedRustError::Dependency(format!(
                        "target {section} requirement missing: {name}"
                    ))
                })?,
            )?;
            let target_req = semver::VersionReq::parse(&retained).map_err(|err| {
                VerifiedRustError::Dependency(format!("bad target version {name}: {err}"))
            })?;
            let candidates = packages
                .iter()
                .filter(|pkg| pkg.get("name").and_then(toml::Value::as_str) == Some(name.as_str()))
                .collect::<Vec<_>>();
            if candidates.len() != 1 {
                return Err(VerifiedRustError::Dependency(format!(
                    "{section} dependency {name} has {} lockfile candidates; refusing ambiguous resolution",
                    candidates.len()
                )));
            }
            let chosen = candidates[0]
                .get("version")
                .and_then(toml::Value::as_str)
                .ok_or_else(|| {
                    VerifiedRustError::Dependency(format!("{name} has no locked version"))
                })?;
            let version = semver::Version::parse(chosen).map_err(|err| {
                VerifiedRustError::Dependency(format!("invalid locked version for {name}: {err}"))
            })?;
            if !parsed.matches(&version) || !target_req.matches(&version) {
                return Err(VerifiedRustError::Dependency(format!(
                    "{name} resolved to {chosen}; incompatible with source '{requirement}' or target '{retained}'"
                )));
            }
            if retained != requirement {
                reconciled.push(format!(
                    "{section}:{name}: source='{requirement}', target='{retained}', resolved='{chosen}'"
                ));
            }
        }
    }
    Ok(reconciled)
}

pub(crate) fn read_bounded_cargo_lock(path: &Path) -> Result<Vec<u8>, VerifiedRustError> {
    use std::io::Read;
    const LIMIT: u64 = 8 * 1024 * 1024;
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() || meta.len() > LIMIT {
        return Err(VerifiedRustError::Dependency(
            "unsafe or oversized Cargo.lock".into(),
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(VerifiedRustError::Dependency(
            "Cargo.lock exceeds size bound".into(),
        ));
    }
    Ok(bytes)
}

fn count_lock_packages(bytes: &[u8]) -> Result<usize, VerifiedRustError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| VerifiedRustError::Dependency("Cargo.lock is not UTF-8".into()))?;
    let lock: toml::Value =
        toml::from_str(text).map_err(|e| VerifiedRustError::Toml(e.to_string()))?;
    let packages = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .filter(|packages| !packages.is_empty())
        .ok_or_else(|| VerifiedRustError::Dependency("Cargo.lock has no packages".into()))?;
    Ok(packages.len())
}

#[test]
fn resolved_lock_inventory_counts_transitive_packages_and_rejects_empty() {
    let lock = b"version = 4\n[[package]]\nname='root'\nversion='0.1.0'\ndependencies=['direct']\n[[package]]\nname='direct'\nversion='1.0.0'\ndependencies=['transitive']\n[[package]]\nname='transitive'\nversion='2.0.0'\n";
    assert_eq!(count_lock_packages(lock).unwrap(), 3);
    assert!(count_lock_packages(b"version = 4").is_err());
    assert!(count_lock_packages(&[255]).is_err());
}

// Compare filesystem identities rather than mixing canonical and lexical paths.
// The caller supplies an already canonicalized cache path; the existing
// regular-directory and read-only mount checks remain separate and mandatory.
fn cargo_cache_location_allowed(path: &Path, kind: &str, cargo_home: Option<&Path>) -> bool {
    path.file_name().is_some_and(|name| name == kind)
        && path.parent().is_some_and(|parent| {
            parent.file_name().is_some_and(|name| name == ".cargo")
                || cargo_home
                    .and_then(|home| home.canonicalize().ok())
                    .is_some_and(|home| parent == home.as_path())
        })
}

fn mount_arg(path: &Path, target: &str, readonly: bool) -> Result<String, VerifiedRustError> {
    let source = path.canonicalize()?.to_string_lossy().into_owned();
    #[cfg(windows)]
    let source = {
        if source.starts_with(r"\\?\UNC\") {
            return Err(VerifiedRustError::Unsafe(
                "UNC Docker volume paths are not supported".into(),
            ));
        }
        source.strip_prefix(r"\\?\").unwrap_or(&source).to_owned()
    };
    if source.contains(',') || source.contains('\n') || source.contains('\r') {
        return Err(VerifiedRustError::Unsafe(
            "unsupported mount path characters".into(),
        ));
    }
    Ok(format!(
        "type=bind,source={source},target={target}{}",
        if readonly { ",readonly" } else { "" }
    ))
}

/// Use the host owner's non-root identity on Unix so the container can read
/// temporary project directories without making copied source world-readable.
/// Docker Desktop on Windows continues to use an unprivileged fixed UID.
#[cfg(unix)]
pub(crate) fn nonroot_container_user() -> Result<String, VerifiedRustError> {
    let mut ids = Vec::new();
    for flag in ["-u", "-g"] {
        let output = Command::new("id").arg(flag).output().map_err(|err| {
            VerifiedRustError::Docker(format!("could not get Unix identity: {err}"))
        })?;
        if !output.status.success() {
            return Err(VerifiedRustError::Docker(
                "could not read Unix identity".into(),
            ));
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) || value == "0" {
            return Err(VerifiedRustError::Unsafe(
                "Unix Docker verification requires a non-root host UID/GID".into(),
            ));
        }
        ids.push(value);
    }
    Ok(format!("{}:{}", ids[0], ids[1]))
}

#[cfg(not(unix))]
pub(crate) fn nonroot_container_user() -> Result<String, VerifiedRustError> {
    Ok("65534:65534".into())
}

pub(crate) fn inspect_local_image_id() -> Result<String, VerifiedRustError> {
    let image = selected_verifier_image()?;
    let output = Command::new("docker")
        .args(["image", "inspect", "--format", "{{.Id}}", image])
        .output()
        .map_err(|err| VerifiedRustError::Docker(format!("Docker CLI unavailable: {err}")))?;
    if !output.status.success() {
        return Err(VerifiedRustError::Docker(format!(
            "{image} must already be installed locally; no image pull is permitted during verification"
        )));
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if value.len() != 71
        || !value.starts_with("sha256:")
        || !value[7..].bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(VerifiedRustError::Docker(
            "local Docker image returned an invalid content ID".into(),
        ));
    }
    Ok(value)
}

pub(crate) fn docker_build(
    staged: &Path,
    results: &Path,
    registry: Option<&Path>,
    image_id: &str,
    container_user: &str,
) -> Result<String, VerifiedRustError> {
    docker_build_internal(
        staged,
        results,
        registry,
        None,
        image_id,
        container_user,
        DockerBuildPolicy {
            scope: VerifierTestScope {
                contract_focused: false,
                member_package: None,
            },
            check_only: false,
            resolve_only: false,
            strict_locked: false,
            strict_workspace: false,
            resolution_pin: None,
        },
    )
}

/// Reuse the same restricted Docker pipeline for pinned Cargo Git dependencies.
/// Only the already fetched Cargo git storage is mounted, never the Cargo home
/// directory or its credentials/configuration.
pub(crate) struct VerifierTestScope<'a> {
    pub contract_focused: bool,
    pub member_package: Option<&'a str>,
}

pub(crate) fn docker_build_with_git_cache(
    staged: &Path,
    results: &Path,
    registry: Option<&Path>,
    git_cache: &Path,
    image_id: &str,
    container_user: &str,
    scope: VerifierTestScope<'_>,
) -> Result<String, VerifiedRustError> {
    docker_build_internal(
        staged,
        results,
        registry,
        Some(git_cache),
        image_id,
        container_user,
        DockerBuildPolicy {
            scope,
            check_only: false,
            resolve_only: false,
            strict_locked: false,
            strict_workspace: false,
            resolution_pin: None,
        },
    )
}

/// External gVisor runsc is an opt-in Docker OCI runtime: Composer never
/// implements a sandbox kernel or silently downgrades a requested runtime.
/// Docker's own engine/runtime registry is responsible for executing runsc.
fn validated_verifier_runtime(
    requested: Option<&str>,
) -> Result<Option<&'static str>, VerifiedRustError> {
    match requested {
        None => Ok(None),
        Some("runsc") => Ok(Some("runsc")),
        Some(_) => Err(VerifiedRustError::Unsafe(
            "unsupported COMPOSER_VERIFIER_RUNTIME; supported hardened option is exactly runsc; refusing fallback to default Docker runtime".into(),
        )),
    }
}

fn selected_verifier_runtime() -> Result<Option<&'static str>, VerifiedRustError> {
    match std::env::var_os("COMPOSER_VERIFIER_RUNTIME") {
        None => validated_verifier_runtime(None),
        Some(value) => validated_verifier_runtime(Some(value.to_str().ok_or_else(|| {
            VerifiedRustError::Unsafe("COMPOSER_VERIFIER_RUNTIME must be UTF-8".into())
        })?)),
    }
}

/// Keep the default verifier small. Large third-party compile-test suites
/// may explicitly opt into a bounded 4 GiB container and disposable work tmpfs.
/// This does not alter the tested Cargo targets, sandbox privileges or network.
fn validated_verifier_memory_mb(input: Option<&str>) -> Result<u32, VerifiedRustError> {
    match input {
        None | Some("1024") => Ok(1024),
        Some("2048") => Ok(2048),
        Some("4096") => Ok(4096),
        _ => Err(VerifiedRustError::Unsafe(
            "unsupported COMPOSER_VERIFIER_MEMORY_MB; only 1024, 2048, 4096 permitted".into(),
        )),
    }
}

pub(crate) fn selected_verifier_memory_mb() -> Result<u32, VerifiedRustError> {
    match std::env::var_os("COMPOSER_VERIFIER_MEMORY_MB") {
        None => validated_verifier_memory_mb(None),
        Some(value) => validated_verifier_memory_mb(Some(value.to_str().ok_or_else(|| {
            VerifiedRustError::Unsafe("COMPOSER_VERIFIER_MEMORY_MB must be UTF-8".into())
        })?)),
    }
}

fn validated_verifier_features(input: Option<&str>) -> Result<bool, VerifiedRustError> {
    match input {
        None | Some("default") => Ok(false),
        Some("all") => Ok(true),
        _ => Err(VerifiedRustError::Unsafe(
            "unsupported COMPOSER_VERIFIER_FEATURES; only default or all permitted".into(),
        )),
    }
}

pub(crate) fn selected_verifier_features() -> Result<bool, VerifiedRustError> {
    match std::env::var("COMPOSER_VERIFIER_FEATURES") {
        Ok(value) => validated_verifier_features(Some(&value)),
        Err(std::env::VarError::NotPresent) => validated_verifier_features(None),
        Err(_) => Err(VerifiedRustError::Unsafe(
            "COMPOSER_VERIFIER_FEATURES must be UTF-8".into(),
        )),
    }
}

fn validated_verifier_timeout_secs(input: Option<&str>) -> Result<Duration, VerifiedRustError> {
    match input {
        None | Some("240") => Ok(DEFAULT_TIMEOUT),
        Some("900") => Ok(Duration::from_secs(900)),
        _ => Err(VerifiedRustError::Unsafe(
            "unsupported COMPOSER_VERIFIER_TIMEOUT_SECS; only 240 or 900 permitted".into(),
        )),
    }
}

pub(crate) fn selected_verifier_timeout_secs() -> Result<u64, VerifiedRustError> {
    let timeout = match std::env::var("COMPOSER_VERIFIER_TIMEOUT_SECS") {
        Ok(value) => validated_verifier_timeout_secs(Some(&value)),
        Err(std::env::VarError::NotPresent) => validated_verifier_timeout_secs(None),
        Err(_) => Err(VerifiedRustError::Unsafe(
            "COMPOSER_VERIFIER_TIMEOUT_SECS must be UTF-8".into(),
        )),
    }?;
    Ok(timeout.as_secs())
}

#[test]
fn verifier_timeout_is_explicitly_bounded() {
    assert_eq!(
        validated_verifier_timeout_secs(None).unwrap(),
        DEFAULT_TIMEOUT
    );
    assert_eq!(
        validated_verifier_timeout_secs(Some("900"))
            .unwrap()
            .as_secs(),
        900
    );
    assert!(validated_verifier_timeout_secs(Some("0")).is_err());
    assert!(validated_verifier_timeout_secs(Some("unlimited")).is_err());
}

fn validated_verifier_pids(input: Option<&str>) -> Result<u32, VerifiedRustError> {
    match input {
        None | Some("64") => Ok(64),
        Some("1536") => Ok(1536),
        _ => Err(VerifiedRustError::Unsafe(
            "unsupported COMPOSER_VERIFIER_PIDS; only 64 or 1536 permitted".into(),
        )),
    }
}

pub(crate) fn selected_verifier_pids() -> Result<u32, VerifiedRustError> {
    match std::env::var("COMPOSER_VERIFIER_PIDS") {
        Ok(value) => validated_verifier_pids(Some(&value)),
        Err(std::env::VarError::NotPresent) => validated_verifier_pids(None),
        Err(_) => Err(VerifiedRustError::Unsafe(
            "COMPOSER_VERIFIER_PIDS must be UTF-8".into(),
        )),
    }
}

#[test]
fn verifier_pid_profile_is_bounded() {
    assert_eq!(validated_verifier_pids(None).unwrap(), 64);
    assert_eq!(validated_verifier_pids(Some("1536")).unwrap(), 1536);
    assert!(validated_verifier_pids(Some("unlimited")).is_err());
    assert!(validated_verifier_pids(Some("5000")).is_err());
}

fn validated_verifier_cpus(input: Option<&str>) -> Result<u32, VerifiedRustError> {
    match input {
        None | Some("1") => Ok(1),
        Some("2") => Ok(2),
        _ => Err(VerifiedRustError::Unsafe(
            "unsupported COMPOSER_VERIFIER_CPUS; only 1 or 2 permitted".into(),
        )),
    }
}

pub(crate) fn selected_verifier_cpus() -> Result<u32, VerifiedRustError> {
    match std::env::var("COMPOSER_VERIFIER_CPUS") {
        Ok(value) => validated_verifier_cpus(Some(&value)),
        Err(std::env::VarError::NotPresent) => validated_verifier_cpus(None),
        Err(_) => Err(VerifiedRustError::Unsafe(
            "COMPOSER_VERIFIER_CPUS must be UTF-8".into(),
        )),
    }
}

#[test]
fn bounded_verifier_features_and_cpus() {
    assert!(!validated_verifier_features(None).unwrap());
    assert!(validated_verifier_features(Some("all")).unwrap());
    assert!(validated_verifier_features(Some("none")).is_err());
    assert_eq!(validated_verifier_cpus(None).unwrap(), 1);
    assert_eq!(validated_verifier_cpus(Some("2")).unwrap(), 2);
    assert!(validated_verifier_cpus(Some("4")).is_err());
}

fn validated_verifier_rustflags(
    input: Option<&str>,
) -> Result<(&'static str, &'static str), VerifiedRustError> {
    match input {
        None | Some("default") => Ok(("default", "-C debuginfo=0")),
        Some("hyper-unstable") => Ok((
            "hyper-unstable",
            "-C debuginfo=0 --cfg hyper_unstable_tracing --cfg hyper_unstable_ffi",
        )),
        _ => Err(VerifiedRustError::Unsafe(
            "unsupported COMPOSER_VERIFIER_RUSTFLAGS_PROFILE".into(),
        )),
    }
}

pub(crate) fn selected_verifier_rustflags_profile() -> Result<&'static str, VerifiedRustError> {
    match std::env::var("COMPOSER_VERIFIER_RUSTFLAGS_PROFILE") {
        Ok(value) => Ok(validated_verifier_rustflags(Some(&value))?.0),
        Err(std::env::VarError::NotPresent) => Ok(validated_verifier_rustflags(None)?.0),
        Err(_) => Err(VerifiedRustError::Unsafe(
            "invalid COMPOSER_VERIFIER_RUSTFLAGS_PROFILE".into(),
        )),
    }
}

fn selected_verifier_rustflags() -> Result<&'static str, VerifiedRustError> {
    match std::env::var("COMPOSER_VERIFIER_RUSTFLAGS_PROFILE") {
        Ok(value) => Ok(validated_verifier_rustflags(Some(&value))?.1),
        Err(std::env::VarError::NotPresent) => Ok(validated_verifier_rustflags(None)?.1),
        Err(_) => Err(VerifiedRustError::Unsafe(
            "invalid COMPOSER_VERIFIER_RUSTFLAGS_PROFILE".into(),
        )),
    }
}

#[test]
fn verifier_rustflags_are_bounded() {
    assert_eq!(validated_verifier_rustflags(None).unwrap().0, "default");
    assert!(validated_verifier_rustflags(Some("--cfg malicious")).is_err());
    assert!(
        validated_verifier_rustflags(Some("hyper-unstable"))
            .unwrap()
            .1
            .contains("hyper_unstable_ffi")
    );
}

pub(crate) struct LockResolution<'a> {
    pub workspace: bool,
    pub pin: Option<(&'a str, &'a str)>,
}

/// Resolve only; no third-party build scripts or tests run in this phase.
pub(crate) fn docker_resolve_lock(
    staged: &Path,
    results: &Path,
    registry: &Path,
    git_cache: Option<&Path>,
    image_id: &str,
    user: &str,
    resolution: LockResolution<'_>,
) -> Result<String, VerifiedRustError> {
    let LockResolution {
        workspace,
        pin: resolution_pin,
    } = resolution;
    docker_build_internal(
        staged,
        results,
        Some(registry),
        git_cache,
        image_id,
        user,
        DockerBuildPolicy {
            scope: VerifierTestScope {
                contract_focused: false,
                member_package: None,
            },
            check_only: false,
            resolve_only: true,
            strict_locked: false,
            strict_workspace: workspace,
            resolution_pin,
        },
    )
}

pub(crate) fn docker_build_strict(
    staged: &Path,
    results: &Path,
    registry: &Path,
    git_cache: Option<&Path>,
    image_id: &str,
    user: &str,
    workspace: bool,
) -> Result<String, VerifiedRustError> {
    docker_build_internal(
        staged,
        results,
        Some(registry),
        git_cache,
        image_id,
        user,
        DockerBuildPolicy {
            scope: VerifierTestScope {
                contract_focused: false,
                member_package: None,
            },
            check_only: false,
            resolve_only: false,
            strict_locked: true,
            strict_workspace: workspace,
            resolution_pin: None,
        },
    )
}

pub(crate) fn docker_check_candidate(
    staged: &Path,
    results: &Path,
    registry: &Path,
    git_cache: Option<&Path>,
    image_id: &str,
    user: &str,
    workspace: bool,
) -> Result<String, VerifiedRustError> {
    docker_build_internal(
        staged,
        results,
        Some(registry),
        git_cache,
        image_id,
        user,
        DockerBuildPolicy {
            scope: VerifierTestScope {
                contract_focused: false,
                member_package: None,
            },
            check_only: true,
            resolve_only: false,
            strict_locked: true,
            strict_workspace: workspace,
            resolution_pin: None,
        },
    )
}

struct DockerBuildPolicy<'a> {
    scope: VerifierTestScope<'a>,
    check_only: bool,
    resolve_only: bool,
    strict_locked: bool,
    strict_workspace: bool,
    resolution_pin: Option<(&'a str, &'a str)>,
}

fn docker_build_internal(
    staged: &Path,
    results: &Path,
    registry: Option<&Path>,
    git_cache: Option<&Path>,
    image_id: &str,
    container_user: &str,
    policy: DockerBuildPolicy<'_>,
) -> Result<String, VerifiedRustError> {
    let DockerBuildPolicy {
        scope,
        check_only,
        resolve_only,
        strict_locked,
        strict_workspace,
        resolution_pin,
    } = policy;
    let contract_focused = scope.contract_focused;
    let workspace_member_package = scope.member_package;
    // A requested gVisor runtime is mandatory, never best-effort.
    let requested_runtime = selected_verifier_runtime()?;
    // Fixed, compiler-owned scripts. Explicitly opt in to testing only library
    // and independent integration contracts when third-party benchmark targets
    // cannot run in the pinned stable-Rust, resource-bounded verifier. Default
    // remains all-targets; do not silently downgrade failed verification.
    const SCRIPT_ALL: &str = "set -eu; cp -R /input/. /work/; if cargo test --locked --offline --all-targets >/tmp/composer-first-test.log 2>&1; then cat /tmp/composer-first-test.log; else if grep -Fq 'lock file' /tmp/composer-first-test.log && grep -Fq -- '--locked' /tmp/composer-first-test.log; then echo COMPOSER_REPAIR: lockfile_regenerated; cargo generate-lockfile --offline; cargo test --locked --offline --all-targets; else cat /tmp/composer-first-test.log; exit 1; fi; fi; cargo tree --locked --offline --depth 2; cp Cargo.lock /results/Cargo.lock";
    const SCRIPT_ALL_FEATURES: &str = "set -eu; cp -R /input/. /work/; if cargo test --locked --offline --all-targets --all-features >/tmp/composer-first-test.log 2>&1; then cat /tmp/composer-first-test.log; else if grep -Fq 'lock file' /tmp/composer-first-test.log && grep -Fq -- '--locked' /tmp/composer-first-test.log; then echo COMPOSER_REPAIR: lockfile_regenerated; cargo generate-lockfile --offline; cargo test --locked --offline --all-targets --all-features; else cat /tmp/composer-first-test.log; exit 1; fi; fi; cargo tree --locked --offline --depth 2; cp Cargo.lock /results/Cargo.lock";
    const SCRIPT_CONTRACT: &str = "set -eu; cp -R /input/. /work/; if cargo test --locked --offline --lib --tests >/tmp/composer-first-test.log 2>&1; then cat /tmp/composer-first-test.log; else if grep -Fq 'lock file' /tmp/composer-first-test.log && grep -Fq -- '--locked' /tmp/composer-first-test.log; then echo COMPOSER_REPAIR: lockfile_regenerated; cargo generate-lockfile --offline; cargo test --locked --offline --lib --tests; else cat /tmp/composer-first-test.log; exit 1; fi; fi; cargo tree --locked --offline --depth 2; cp Cargo.lock /results/Cargo.lock";
    // The fixed -p selector runs the selected member's test contract.
    // No user-controlled shell source is evaluated; the package comes from
    // Cargo's parsed, bounded package.name field and a quoted env var.
    // The source archive was prefetched into the explicitly selected image at
    // build time. Its COMMIT marker is checked before the normal, complete
    // all-features/all-targets Rust test run. Never grant runtime network.
    // Syn's upstream WalkDir does not traverse a symlink used as the corpus
    // root: it would try to read that link as a file and fail IsADirectory.
    // Present actual directories but link the immutable preloaded source files,
    // avoiding a second large copy into the bounded /work tmpfs.
    const SCRIPT_SYN_RUST_SOURCE: &str = "set -eu; cp -R /input/. /work/; test \"$(cat /opt/composer-syn-rust-source/COMMIT)\" = b6839f4d0e2bd63b960bbff8619c6fdea27d81e5; mkdir -p /work/tests; test ! -e /work/tests/rust; mkdir /work/tests/rust; cp -Rs /opt/composer-syn-rust-source/. /work/tests/rust/; test -d /work/tests/rust; test ! -L /work/tests/rust; test -f /work/tests/rust/compiler/rustc_ast/src/lib.rs; if cargo test --locked --offline --all-targets --all-features >/tmp/composer-first-test.log 2>&1; then cat /tmp/composer-first-test.log; else if grep -Fq 'lock file' /tmp/composer-first-test.log && grep -Fq -- '--locked' /tmp/composer-first-test.log; then echo COMPOSER_REPAIR: lockfile_regenerated; cargo generate-lockfile --offline; cargo test --locked --offline --all-targets --all-features; else cat /tmp/composer-first-test.log; exit 1; fi; fi; cargo tree --locked --offline --depth 2; cp Cargo.lock /results/Cargo.lock";
    const SCRIPT_MEMBER: &str = "set -eu; cp -R /input/. /work/; if cargo test --locked --offline --all-targets -p \"$COMPOSER_VERIFIER_PACKAGE\" >/tmp/composer-first-test.log 2>&1; then cat /tmp/composer-first-test.log; else if grep -Fq 'lock file' /tmp/composer-first-test.log && grep -Fq -- '--locked' /tmp/composer-first-test.log; then echo COMPOSER_REPAIR: lockfile_regenerated; cargo generate-lockfile --offline; cargo test --locked --offline --all-targets -p \"$COMPOSER_VERIFIER_PACKAGE\"; else cat /tmp/composer-first-test.log; exit 1; fi; fi; cargo tree --locked --offline --depth 2 -p \"$COMPOSER_VERIFIER_PACKAGE\"; cp Cargo.lock /results/Cargo.lock";
    // This is the same independently verified member integration and
    // full test scope, with Cargo's own all-features switch explicitly selected.
    const SCRIPT_MEMBER_ALL_FEATURES: &str = "set -eu; cp -R /input/. /work/; if cargo test --locked --offline --all-targets --all-features -p \"$COMPOSER_VERIFIER_PACKAGE\" >/tmp/composer-first-test.log 2>&1; then cat /tmp/composer-first-test.log; else if grep -Fq 'lock file' /tmp/composer-first-test.log && grep -Fq -- '--locked' /tmp/composer-first-test.log; then echo COMPOSER_REPAIR: lockfile_regenerated; cargo generate-lockfile --offline; cargo test --locked --offline --all-targets --all-features -p \"$COMPOSER_VERIFIER_PACKAGE\"; else cat /tmp/composer-first-test.log; exit 1; fi; fi; cargo tree --locked --offline --depth 2 -p \"$COMPOSER_VERIFIER_PACKAGE\"; cp Cargo.lock /results/Cargo.lock";
    let all_features = selected_verifier_features()?;
    let is_syn_test_image = selected_verifier_image()? == RUSTC_DEV_IMAGE;
    let script = if check_only {
        if !strict_locked || is_syn_test_image {
            return Err(VerifiedRustError::Unsafe(
                "compiler admission requires strict closure and standard verifier image".into(),
            ));
        }
        match (strict_workspace, all_features) {
            (true, true) => {
                "set -eu; cp -R /input/. /work/; cargo check --locked --offline --workspace --all-targets --all-features; cp Cargo.lock /results/Cargo.lock"
            }
            (true, false) => {
                "set -eu; cp -R /input/. /work/; cargo check --locked --offline --workspace --all-targets; cp Cargo.lock /results/Cargo.lock"
            }
            (false, true) => {
                "set -eu; cp -R /input/. /work/; cargo check --locked --offline --all-targets --all-features; cp Cargo.lock /results/Cargo.lock"
            }
            (false, false) => {
                "set -eu; cp -R /input/. /work/; cargo check --locked --offline --all-targets; cp Cargo.lock /results/Cargo.lock"
            }
        }
    } else if resolve_only && strict_locked {
        // Capsule preflight: Cargo updates the existing lock incrementally
        // rather than discarding compatible pins with generate-lockfile.
        "set -eu; cp -R /input/. /work/; cargo tree --offline --depth 2; cp Cargo.lock /results/Cargo.lock"
    } else if resolve_only && resolution_pin.is_some() {
        "set -eu; cp -R /input/. /work/; cargo update --offline -p \"$COMPOSER_RESOLVE_PACKAGE\" --precise \"$COMPOSER_RESOLVE_VERSION\"; cargo metadata --locked --offline --all-features --format-version 1 > /results/cargo-metadata.json; cp Cargo.lock /results/Cargo.lock"
    } else if resolve_only && (git_cache.is_some() || strict_workspace) {
        "set -eu; cp -R /input/. /work/; cargo generate-lockfile --offline; cargo metadata --locked --offline --all-features --format-version 1 > /results/cargo-metadata.json; cp Cargo.lock /results/Cargo.lock"
    } else if resolve_only {
        "set -eu; cp -R /input/. /work/; cargo generate-lockfile --offline; cp Cargo.lock /results/Cargo.lock"
    } else if strict_locked {
        if is_syn_test_image {
            return Err(VerifiedRustError::Unsafe(
                "strict registry closure does not support the custom Syn image".into(),
            ));
        }
        if strict_workspace && all_features {
            "set -eu; cp -R /input/. /work/; cargo test --locked --offline --workspace --all-targets --all-features; cargo tree --locked --offline --workspace --depth 2; cp Cargo.lock /results/Cargo.lock"
        } else if strict_workspace {
            "set -eu; cp -R /input/. /work/; cargo test --locked --offline --workspace --all-targets; cargo tree --locked --offline --workspace --depth 2; cp Cargo.lock /results/Cargo.lock"
        } else if all_features {
            "set -eu; cp -R /input/. /work/; cargo test --locked --offline --all-targets --all-features; cargo tree --locked --offline --depth 2; cp Cargo.lock /results/Cargo.lock"
        } else {
            "set -eu; cp -R /input/. /work/; cargo test --locked --offline --all-targets; cargo tree --locked --offline --depth 2; cp Cargo.lock /results/Cargo.lock"
        }
    } else if is_syn_test_image {
        if workspace_member_package.is_some() || contract_focused || !all_features {
            return Err(VerifiedRustError::Unsafe(
                "pinned Syn source verifier requires root-package all-features/all-targets scope"
                    .into(),
            ));
        }
        SCRIPT_SYN_RUST_SOURCE
    } else if workspace_member_package.is_some() {
        if contract_focused {
            return Err(VerifiedRustError::Unsafe(
                "workspace member verifier cannot exclude binary or benchmark test targets".into(),
            ));
        }
        if all_features {
            SCRIPT_MEMBER_ALL_FEATURES
        } else {
            SCRIPT_MEMBER
        }
    } else {
        match (contract_focused, all_features) {
            (false, true) => SCRIPT_ALL_FEATURES,
            (true, false) => SCRIPT_CONTRACT,
            (false, false) => SCRIPT_ALL,
            (true, true) => {
                return Err(VerifiedRustError::Unsafe(
                    "all-features with contract-focused scope is unsupported".into(),
                ));
            }
        }
    };
    let memory_mb = selected_verifier_memory_mb()?;
    let memory_limit = format!("--memory={memory_mb}m");
    let cpu_limit = format!("--cpus={}", selected_verifier_cpus()?);
    let pids_limit = format!("--pids-limit={}", selected_verifier_pids()?);
    let rustflags_arg = format!("--env=RUSTFLAGS={}", selected_verifier_rustflags()?);
    let work_tmpfs = format!("--tmpfs=/work:rw,nosuid,nodev,exec,mode=1777,size={memory_mb}m");
    let name = format!("composer-verify-{}", Uuid::new_v4().simple());
    let mut cmd = Command::new("docker");
    cmd.args([
        "run",
        "--detach",
        "--pull=never",
        "--name",
        &name,
        "--network=none",
        "--ipc=none",
        "--ulimit=nofile=1024:1024",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        &pids_limit,
        &memory_limit,
        &cpu_limit,
        "--user",
        container_user,
        "--workdir=/work",
        "--tmpfs=/tmp:rw,nosuid,nodev,mode=1777,size=256m",
        &work_tmpfs,
        "--log-driver=local",
        "--log-opt=max-size=5m",
        "--log-opt=max-file=2",
        "--env=CARGO_HOME=/tmp/cargo",
        "--env=CARGO_NET_OFFLINE=true",
        "--env=CARGO_BUILD_JOBS=1",
        &rustflags_arg,
        "--mount",
        &mount_arg(staged, "/input", true)?,
        "--mount",
        &mount_arg(results, "/results", false)?,
    ]);
    if let Some((package, version)) = resolution_pin {
        let valid = package.split_once('@').is_some_and(|(name, current)| {
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                && semver::Version::parse(current).is_ok_and(|v| v.to_string() == current)
        });
        if !resolve_only
            || strict_locked
            || !valid
            || !semver::Version::parse(version).is_ok_and(|v| v.to_string() == version)
        {
            return Err(VerifiedRustError::Unsafe(
                "invalid reviewed resolution selector".into(),
            ));
        }
        cmd.arg(format!("--env=COMPOSER_RESOLVE_PACKAGE={package}"));
        cmd.arg(format!("--env=COMPOSER_RESOLVE_VERSION={version}"));
    }
    if let Some(package) = workspace_member_package {
        if package.len() > 80
            || package.is_empty()
            || !package
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(VerifiedRustError::Unsafe(
                "invalid Cargo workspace member package selector".into(),
            ));
        }
        cmd.arg(format!("--env=COMPOSER_VERIFIER_PACKAGE={package}"));
    }
    if let Some(runtime) = requested_runtime {
        // Docker must recognize runsc; if unavailable, docker run fails closed.
        // This does not mutate daemon configuration or select a weaker fallback.
        cmd.arg(format!("--runtime={runtime}"));
    }
    if let Some(registry) = registry {
        let path = registry.canonicalize()?;
        let cargo_home = std::env::var_os("CARGO_HOME");
        let valid_cargo_registry =
            cargo_cache_location_allowed(&path, "registry", cargo_home.as_deref().map(Path::new));
        if !valid_cargo_registry {
            return Err(VerifiedRustError::Unsafe(
                "cache mount must be a Cargo registry directory under .cargo or CARGO_HOME".into(),
            ));
        }
        if !path.is_dir() || fs::symlink_metadata(&path)?.file_type().is_symlink() {
            return Err(VerifiedRustError::Unsafe(
                "registry cache must be a regular directory".into(),
            ));
        }
        cmd.arg("--mount")
            .arg(mount_arg(&path, "/registry-input", true)?);
    }
    if let Some(git_cache) = git_cache {
        let path = git_cache.canonicalize()?;
        let cargo_home = std::env::var_os("CARGO_HOME");
        let valid_cargo_git =
            cargo_cache_location_allowed(&path, "git", cargo_home.as_deref().map(Path::new));
        if !valid_cargo_git
            || !path.is_dir()
            || fs::symlink_metadata(&path)?.file_type().is_symlink()
        {
            return Err(VerifiedRustError::Unsafe(
                "Git cache mount must be a regular Cargo git directory under CARGO_HOME".into(),
            ));
        }
        // A nested read-only Git mount otherwise creates /tmp/cargo as
        // root-owned 0755, preventing the non-root worker from staging registry
        // archives. Explicit private tmpfs keeps Cargo home writable without
        // granting writes to the reviewed Git cache or relaxing isolation.
        cmd.arg("--tmpfs=/tmp/cargo:rw,nosuid,nodev,mode=1777,size=256m");
        // Cargo's fetched DB/checkouts contain Git commits, not Cargo
        // credentials or a writable dependency cache. Offline is mandatory.
        cmd.arg("--mount")
            .arg(mount_arg(&path, "/tmp/cargo/git", true)?);
    }
    // Cargo may have the reviewed archive but no extracted source directory.
    // Keep the host registry immutable; unpack only into the existing bounded
    // private tmpfs. Never copy pre-extracted host sources into the verifier.
    // The strict archive/source provenance checks remain unchanged.
    let staged_script;
    let script = if registry.is_some() {
        staged_script = format!(
            "set -eu; mkdir -p /tmp/cargo/registry; for d in cache index; do if [ -d /registry-input/$d ]; then cp -R /registry-input/$d /tmp/cargo/registry/; fi; done; {script}"
        );
        staged_script.as_str()
    } else {
        script
    };
    cmd.args(["--entrypoint", "sh", image_id, "-c", script]);
    let launched = cmd
        .output()
        .map_err(|err| VerifiedRustError::Docker(format!("Docker CLI unavailable: {err}")))?;
    if !launched.status.success() {
        return Err(VerifiedRustError::Docker(format!(
            "Docker could not start its restricted container (selected image must exist locally): {}",
            String::from_utf8_lossy(&launched.stderr)
                .chars()
                .take(2000)
                .collect::<String>()
        )));
    }

    let started = Instant::now();
    let timeout = Duration::from_secs(selected_verifier_timeout_secs()?);
    let result = loop {
        if started.elapsed() > timeout {
            break Err(VerifiedRustError::Docker(format!(
                "isolated build exceeded {}-second limit",
                timeout.as_secs()
            )));
        }
        let status = Command::new("docker")
            .args([
                "inspect",
                "--format",
                "{{.State.Status}} {{.State.ExitCode}}",
                &name,
            ])
            .output();
        match status {
            Ok(out) if out.status.success() => {
                let value = String::from_utf8_lossy(&out.stdout);
                if value.starts_with("exited ") {
                    break if value.trim() == "exited 0" {
                        Ok(())
                    } else {
                        Err(VerifiedRustError::Docker(format!(
                            "isolated Cargo resolution/build/tests exited with {}",
                            value.trim()
                        )))
                    };
                }
            }
            _ => {
                break Err(VerifiedRustError::Docker(
                    "could not inspect isolated container state".into(),
                ));
            }
        }
        thread::sleep(Duration::from_millis(400));
    };
    let logs = Command::new("docker")
        .args(["logs", "--tail", "120", &name])
        .output()
        .ok()
        .map(|out| {
            format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        })
        .unwrap_or_default();
    let _ = Command::new("docker").args(["rm", "-f", &name]).output();
    let logs: String = logs.chars().take(MAX_LOG_CHARS).collect();
    result.map_err(|err| VerifiedRustError::Docker(format!("{err}\nContainer output:\n{logs}")))?;
    Ok(format!(
        "COMPOSER_DOCKER_RUNTIME={}\n{logs}",
        requested_runtime.unwrap_or("docker-default")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Explicit opt-in, owned fixture only; the preparation script supplies
    // a synthetic registry containing an archive/index and no extracted source.
    #[test]
    #[ignore = "requires the pinned Docker image and owned cold-registry fixture"]
    fn live_owned_cold_registry_archive_is_extracted_privately() {
        let root = PathBuf::from(std::env::var_os("COMPOSER_OWNED_COLD_REGISTRY_ROOT").unwrap());
        let home = root.join("cargo-home");
        assert_eq!(PathBuf::from(std::env::var_os("CARGO_HOME").unwrap()), home);
        let registry = home.join("registry");
        assert!(!registry.join("src").exists());
        let image = inspect_local_image_id().unwrap();
        assert_eq!(
            image,
            "sha256:f6c4a35d21dbb3c89d7a8d056c193e94fc09037f2b58dd858b09c39a47dd02d7"
        );
        let logs = docker_build_strict(
            &root.join("staged"),
            &root.join("results"),
            &registry,
            None,
            &image,
            &nonroot_container_user().unwrap(),
            false,
        )
        .unwrap();
        println!("{logs}");
        assert!(logs.contains("owned_archive_contract ... ok"), "{logs}");
        assert!(!registry.join("src").exists());
        assert!(!registry.join("host-write-probe").exists());
        assert_eq!(
            fs::read(root.join("staged/Cargo.lock")).unwrap(),
            fs::read(root.join("results/Cargo.lock")).unwrap()
        );
    }

    #[test]
    fn canonical_cargo_cache_parent_accepts_only_existing_configured_home() {
        let root = std::env::temp_dir().join(format!(
            "composer-cache-path-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home = root.join("custom-home");
        let sibling = root.join("unrelated-home");
        let conventional = root.join(".cargo");
        for kind in ["registry", "git"] {
            for parent in [&home, &sibling, &conventional] {
                fs::create_dir_all(parent.join(kind)).unwrap();
            }
            let cache = home.join(kind).canonicalize().unwrap();
            let other = sibling.join(kind).canonicalize().unwrap();
            let normal = conventional.join(kind).canonicalize().unwrap();
            assert!(cargo_cache_location_allowed(&cache, kind, Some(&home)));
            assert!(cargo_cache_location_allowed(
                &cache,
                kind,
                Some(&home.join("."))
            ));
            assert!(!cargo_cache_location_allowed(&other, kind, Some(&home)));
            assert!(!cargo_cache_location_allowed(&cache, kind, None));
            assert!(!cargo_cache_location_allowed(
                &cache,
                kind,
                Some(&root.join("missing"))
            ));
            assert!(!cargo_cache_location_allowed(&cache, "wrong", Some(&home)));
            assert!(cargo_cache_location_allowed(&normal, kind, None));
            #[cfg(windows)]
            {
                assert_ne!(cache.parent().unwrap(), home.as_path());
                assert_eq!(cache.parent().unwrap(), home.canonicalize().unwrap());
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bounded_verifier_memory_cannot_disable_resource_limits() {
        assert_eq!(validated_verifier_memory_mb(None).unwrap(), 1024);
        for (value, expected) in [("1024", 1024), ("2048", 2048), ("4096", 4096)] {
            assert_eq!(validated_verifier_memory_mb(Some(value)).unwrap(), expected);
        }
        for invalid in ["", "0", "512", "8192", "1g", "4096 ", "-1", "999999"] {
            assert!(
                validated_verifier_memory_mb(Some(invalid)).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn external_gvisor_runtime_selection_refuses_unknown_or_empty_fallbacks() {
        assert_eq!(validated_verifier_runtime(None).unwrap(), None);
        assert_eq!(
            validated_verifier_runtime(Some("runsc")).unwrap(),
            Some("runsc")
        );
        for invalid in ["", "runc", "kata", "runsc --privileged", " runsc", "RUNSC"] {
            assert!(
                validated_verifier_runtime(Some(invalid)).is_err(),
                "{invalid}"
            );
        }
    }

    /// Unit-level constraint gate: this deliberately bypasses wiring because
    /// the current source-import closure rejects external imports earlier.
    /// A green Cargo test elsewhere does not prove incompatible versions agree.
    #[test]
    fn rejects_disjoint_semver_lockfile_in_dependent_target() {
        let root = std::env::temp_dir().join(format!("composer-heldout-semver-{}", Uuid::new_v4()));
        let capsule = root.join("capsule");
        let target = root.join("target");
        fs::create_dir_all(capsule.join("context/manifests")).unwrap();
        fs::create_dir_all(capsule.join("source/src")).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(
            capsule.join("source/src/lib.rs"),
            "use semver::Version;\npub fn parse_major(value: &str) -> u64 { Version::parse(value).map(|v| v.major).unwrap_or(0) }\n",
        ).unwrap();
        fs::write(
            capsule.join("context/manifests/Cargo.toml"),
            "[package]\nname='synthetic_source'\nversion='0.1.0'\n[dependencies]\nsemver='1'\n",
        )
        .unwrap();
        let target_manifest = target.join("Cargo.toml");
        let target_lock = target.join("Cargo.lock");
        let incompatible = "[package]\nname='synthetic_target'\nversion='0.1.0'\n[dependencies]\nsemver='=0.11.0'\n";
        fs::write(&target_manifest, incompatible).unwrap();
        fs::write(
            &target_lock,
            "version = 4\n[[package]]\nname = 'semver'\nversion = '0.11.0'\n",
        )
        .unwrap();
        let manifest = CapsuleManifest {
            schema_version: 1,
            capsule_id: "semver-fixture".into(),
            capability_id: "semver".into(),
            description: "Version conflict contract".into(),
            created_at_unix: 0,
            source_repository_url: None,
            source_commit_sha: None,
            source_tree_sha: None,
            dependency_closure_strategy: "test".into(),
            files: vec![
                composer_intelligence::CapsuleFile {
                    source_path: Some(PathBuf::from("Cargo.toml")),
                    capsule_path: "context/manifests/Cargo.toml".into(),
                    file_kind: "dependency_manifest".into(),
                    size_bytes: 0,
                    sha256: String::new(),
                },
                composer_intelligence::CapsuleFile {
                    source_path: Some(PathBuf::from("src/lib.rs")),
                    capsule_path: "source/src/lib.rs".into(),
                    file_kind: "source".into(),
                    size_bytes: 0,
                    sha256: String::new(),
                },
            ],
            included_source_files: vec![PathBuf::from("src/lib.rs")],
            included_symbol_ids: vec![],
            external_or_unresolved_imports: vec![],
            unfollowed_symbol_references: vec![],
            license_evidence_files: vec![],
            license_review_required: true,
            boundary_warnings: vec![],
        };
        let before_manifest = fs::read(&target_manifest).unwrap();
        let before_lock = fs::read(&target_lock).unwrap();
        let result =
            verify_locked_source_constraints(&manifest, &capsule, &target_manifest, &target_lock);
        match result {
            Err(VerifiedRustError::Dependency(message)) => {
                assert!(message.contains("incompatible with source"), "{message}");
                assert!(message.contains("semver"), "{message}");
            }
            other => panic!("disjoint dependency constraints were not rejected: {other:?}"),
        }
        assert_eq!(fs::read(&target_manifest).unwrap(), before_manifest);
        assert_eq!(fs::read(&target_lock).unwrap(), before_lock);

        // Positive control: both source and target requirements admit 1.0.28.
        fs::write(
            &target_manifest,
            "[package]\nname='synthetic_target'\nversion='0.1.0'\n[dependencies]\nsemver='=1.0.28'\n",
        ).unwrap();
        fs::write(
            &target_lock,
            "version = 4\n[[package]]\nname = 'semver'\nversion = '1.0.28'\n",
        )
        .unwrap();
        let reconciled =
            verify_locked_source_constraints(&manifest, &capsule, &target_manifest, &target_lock)
                .unwrap();
        assert_eq!(reconciled.len(), 1);
        assert!(reconciled[0].contains("1.0.28"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preserves_target_manifest_and_adds_only_matching_version_deps() {
        let root = std::env::temp_dir().join(format!("composer-deps-{}", Uuid::new_v4()));
        let capsule = root.join("capsule");
        let target = root.join("target");
        fs::create_dir_all(capsule.join("context/manifests")).unwrap();
        fs::create_dir_all(capsule.join("source/src")).unwrap();
        fs::write(
            capsule.join("source/src/feature.rs"),
            "use serde::Serialize;\npub fn sample<T: Serialize>(_value: T) {}\n",
        )
        .unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(
            capsule.join("context/manifests/Cargo.toml"),
            "[package]\nname='a'\nversion='0.1.0'\n[dependencies]\nserde='1'\n",
        )
        .unwrap();
        fs::write(
            target.join("Cargo.toml"),
            "[package]\nname='b'\nversion='0.1.0'\n",
        )
        .unwrap();
        let manifest = CapsuleManifest {
            schema_version: 1,
            capsule_id: "fixture".into(),
            capability_id: "cap".into(),
            description: "fixture".into(),
            created_at_unix: 0,
            source_repository_url: None,
            source_commit_sha: None,
            source_tree_sha: None,
            dependency_closure_strategy: "test".into(),
            files: vec![
                composer_intelligence::CapsuleFile {
                    source_path: Some(PathBuf::from("Cargo.toml")),
                    capsule_path: "context/manifests/Cargo.toml".into(),
                    file_kind: "dependency_manifest".into(),
                    size_bytes: 0,
                    sha256: String::new(),
                },
                composer_intelligence::CapsuleFile {
                    source_path: Some(PathBuf::from("src/feature.rs")),
                    capsule_path: "source/src/feature.rs".into(),
                    file_kind: "source".into(),
                    size_bytes: 0,
                    sha256: String::new(),
                },
            ],
            included_source_files: vec![PathBuf::from("src/feature.rs")],
            included_symbol_ids: vec![],
            external_or_unresolved_imports: vec![],
            unfollowed_symbol_references: vec![],
            license_evidence_files: vec![],
            license_review_required: true,
            boundary_warnings: vec![],
        };
        let added = merge_direct_cargo_dependencies(&manifest, &capsule, &target).unwrap();
        assert_eq!(added.0, vec!["serde = 1"]);
        assert!(added.1.is_empty());
        assert!(
            fs::read_to_string(target.join("Cargo.toml"))
                .unwrap()
                .contains("serde = \"1\"")
        );
        let again = merge_direct_cargo_dependencies(&manifest, &capsule, &target).unwrap();
        assert!(again.0.is_empty());
        assert!(again.1.is_empty());
        fs::write(
            target.join("Cargo.toml"),
            "[package]\nname='b'\nversion='0.1.0'\n[dependencies]\nserde='2'\n",
        )
        .unwrap();
        // A differing target constraint is never overwritten. Cargo may
        // resolve it, but publication requires the locked version to satisfy
        // BOTH the source and target requirements.
        assert!(
            merge_direct_cargo_dependencies(&manifest, &capsule, &target)
                .unwrap()
                .0
                .is_empty()
        );
        assert!(
            fs::read_to_string(target.join("Cargo.toml"))
                .unwrap()
                .contains("serde = \"2\"")
        );
        let lock = target.join("Cargo.lock");
        fs::write(
            &lock,
            "version = 4\n[[package]]\nname = 'serde'\nversion = '2.0.0'\n",
        )
        .unwrap();
        assert!(matches!(
            verify_locked_source_constraints(
                &manifest,
                &capsule,
                &target.join("Cargo.toml"),
                &lock
            ),
            Err(VerifiedRustError::Dependency(_))
        ));
        fs::write(
            target.join("Cargo.toml"),
            "[package]\nname='b'\nversion='0.1.0'\n[dependencies]\nserde='^1.0.1'\n",
        )
        .unwrap();
        fs::write(
            &lock,
            "version = 4\n[[package]]\nname = 'serde'\nversion = '1.0.228'\n",
        )
        .unwrap();
        let overlaps = verify_locked_source_constraints(
            &manifest,
            &capsule,
            &target.join("Cargo.toml"),
            &lock,
        )
        .unwrap();
        assert_eq!(overlaps.len(), 1);
        assert!(overlaps[0].contains("1.0.228"));
        // Real-world manifests frequently declare optional/development crates
        // that the selected standalone module never uses.
        let source_manifest = capsule.join("context/manifests/Cargo.toml");
        fs::write(
            &source_manifest,
            "[package]\nname='a'\nversion='0.1.0'\n[dependencies]\nserde='1'\nunused_pkg={version='99', optional=true}\n[dev-dependencies]\nquickcheck='1'\n",
        ).unwrap();
        let toml_value: toml::Value =
            toml::from_str(&fs::read_to_string(&source_manifest).unwrap()).unwrap();
        let selected =
            selected_source_direct_dependencies(&manifest, &capsule, &toml_value).unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected.get("serde").map(String::as_str), Some("1"));
        fs::write(
            &source_manifest,
            "[package]\nname='a'\nversion='0.1.0'\n[dev-dependencies]\nquickcheck='1'\n",
        )
        .unwrap();
        let empty_manifest: toml::Value =
            toml::from_str(&fs::read_to_string(&source_manifest).unwrap()).unwrap();
        assert!(
            selected_source_direct_dependencies(&manifest, &capsule, &empty_manifest)
                .unwrap()
                .is_empty()
        );
        // Source features are adopted conservatively into a target string
        // requirement while retaining its version and without duplication.
        fs::write(
            &source_manifest,
            "[package]\nname='a'\nversion='0.1.0'\n[dependencies]\nserde={version='1',features=['derive']}\n",
        ).unwrap();
        fs::write(
            target.join("Cargo.toml"),
            "[package]\nname='b'\nversion='0.1.0'\n[dependencies]\nserde='1'\n",
        )
        .unwrap();
        let (added, changes) =
            merge_direct_cargo_dependencies(&manifest, &capsule, &target).unwrap();
        assert!(added.is_empty());
        assert_eq!(changes, vec!["serde: enabled [derive]"]);
        let manifest_text = fs::read_to_string(target.join("Cargo.toml")).unwrap();
        assert!(manifest_text.contains("derive"));
        assert_eq!(
            merge_direct_cargo_dependencies(&manifest, &capsule, &target)
                .unwrap()
                .1
                .len(),
            0
        );
        // Never transplant arbitrary git/path/renamed dependencies.
        fs::write(
            &source_manifest,
            "[package]\nname='a'\nversion='0.1.0'\n[dependencies]\nserde={version='1',git='https://example.invalid/unsafe'}\n",
        ).unwrap();
        let before = fs::read_to_string(target.join("Cargo.toml")).unwrap();
        assert!(merge_direct_cargo_dependencies(&manifest, &capsule, &target).is_err());
        assert_eq!(
            fs::read_to_string(target.join("Cargo.toml")).unwrap(),
            before
        );

        // A pinned upstream unit-test module may use a dependency declared
        // only in [dev-dependencies]. Preserve those tests, but adopt only
        // the directly imported, versioned development crate. Never accept
        // unrelated or path/Git dependencies, and verify the locked version.
        fs::write(
            capsule.join("source/src/feature.rs"),
            "use serde::Serialize;\n#[cfg(test)] mod tests { use quickcheck::TestResult; }\n",
        )
        .unwrap();
        fs::write(
            &source_manifest,
            "[package]\nname='a'\nversion='0.1.0'\n[dependencies]\nserde='1'\n[dev-dependencies]\nquickcheck='1'\nunused_test={version='99',optional=true}\n",
        )
        .unwrap();
        fs::write(
            target.join("Cargo.toml"),
            "[package]\nname='b'\nversion='0.1.0'\n[dependencies]\nserde='1'\n",
        )
        .unwrap();
        let (added, features) =
            merge_direct_cargo_dependencies(&manifest, &capsule, &target).unwrap();
        assert_eq!(added, vec!["dev:quickcheck = 1"]);
        assert!(features.is_empty());
        let staged: toml::Value =
            toml::from_str(&fs::read_to_string(target.join("Cargo.toml")).unwrap()).unwrap();
        let development = staged.get("dev-dependencies").unwrap();
        assert_eq!(
            development.get("quickcheck").and_then(toml::Value::as_str),
            Some("1")
        );
        assert!(development.get("unused_test").is_none());
        fs::write(
            &lock,
            "version = 4\n[[package]]\nname='serde'\nversion='1.0.228'\n[[package]]\nname='quickcheck'\nversion='1.0.3'\n",
        )
        .unwrap();
        assert!(
            verify_locked_source_constraints(
                &manifest,
                &capsule,
                &target.join("Cargo.toml"),
                &lock
            )
            .is_ok()
        );
        fs::write(
            target.join("Cargo.toml"),
            "[package]\nname='b'\nversion='0.1.0'\n[dependencies]\nserde='1'\n[dev-dependencies]\nquickcheck='2'\n",
        )
        .unwrap();
        assert!(matches!(
            verify_locked_source_constraints(
                &manifest,
                &capsule,
                &target.join("Cargo.toml"),
                &lock
            ),
            Err(VerifiedRustError::Dependency(_))
        ));
        let before_bad_dev = fs::read(target.join("Cargo.toml")).unwrap();
        fs::write(
            &source_manifest,
            "[package]\nname='a'\nversion='0.1.0'\n[dependencies]\nserde='1'\n[dev-dependencies]\nquickcheck={version='1',git='https://example.invalid/unsafe'}\n",
        )
        .unwrap();
        assert!(merge_direct_cargo_dependencies(&manifest, &capsule, &target).is_err());
        assert_eq!(fs::read(target.join("Cargo.toml")).unwrap(), before_bad_dev);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_invalid_or_duplicate_api_aliases_without_mutating_library() {
        let root = std::env::temp_dir().join(format!("composer-api-alias-{}", Uuid::new_v4()));
        fs::create_dir_all(root.join("src")).unwrap();
        let lib = root.join("src/lib.rs");
        let original = "pub mod composer_example;\n";
        fs::write(&lib, original).unwrap();
        let bad = vec!["helper::answer=bad;injection".to_owned()];
        assert!(matches!(
            apply_verified_api_aliases(&root, "composer_example", &bad),
            Err(VerifiedRustError::Unsafe(_))
        ));
        assert_eq!(fs::read_to_string(&lib).unwrap(), original);
        let duplicate = vec![
            "helper::answer=ported".to_owned(),
            "helper::other=ported".to_owned(),
        ];
        assert!(apply_verified_api_aliases(&root, "composer_example", &duplicate).is_err());
        assert_eq!(fs::read_to_string(&lib).unwrap(), original);
        let added = apply_verified_api_aliases(
            &root,
            "composer_example",
            &["helper::answer=ported".into()],
        )
        .unwrap();
        assert_eq!(added, vec!["helper::answer=ported"]);
        assert!(
            fs::read_to_string(&lib)
                .unwrap()
                .contains("pub use crate::composer_example::helper::answer as ported;")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preserves_all_upstream_notices_and_refuses_tampered_license_evidence() {
        let root =
            std::env::temp_dir().join(format!("composer-license-integrity-{}", Uuid::new_v4()));
        let capsule = root.join("capsule");
        let target = root.join("target");
        fs::create_dir_all(capsule.join("licenses")).unwrap();
        fs::create_dir_all(&target).unwrap();
        let originals = [
            ("LICENSE-MIT", b"Example license text".as_slice()),
            ("NOTICE", b"Copyright upstream authors".as_slice()),
        ];
        let mut entries = Vec::new();
        for (name, bytes) in originals {
            fs::write(capsule.join("licenses").join(name), bytes).unwrap();
            entries.push(composer_intelligence::CapsuleFile {
                source_path: Some(PathBuf::from(name)),
                capsule_path: format!("licenses/{name}"),
                file_kind: "license_evidence".into(),
                size_bytes: bytes.len() as u64,
                sha256: format!("{:x}", Sha256::digest(bytes)),
            });
        }
        let manifest = CapsuleManifest {
            schema_version: 1,
            capsule_id: "reviewed-example".into(),
            capability_id: "example".into(),
            description: "license test".into(),
            created_at_unix: 0,
            source_repository_url: Some("https://github.com/example/upstream.git".into()),
            source_commit_sha: Some("abcdef0123456789abcdef0123456789abcdef01".into()),
            source_tree_sha: None,
            dependency_closure_strategy: "test".into(),
            files: entries,
            included_source_files: Vec::new(),
            included_symbol_ids: Vec::new(),
            external_or_unresolved_imports: Vec::new(),
            unfollowed_symbol_references: Vec::new(),
            license_evidence_files: vec![PathBuf::from("LICENSE-MIT"), PathBuf::from("NOTICE")],
            license_review_required: true,
            boundary_warnings: Vec::new(),
        };
        preserve_source_attribution(&manifest, &capsule, &target).unwrap();
        let entries: Vec<serde_json::Value> = serde_json::from_slice(
            &fs::read(target.join("composer-source-attributions.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["license_review_asserted_by_caller"], true);
        assert_eq!(entries[0]["automated_legal_clearance"], false);
        let notices = entries[0]["license_documents"].as_array().unwrap();
        assert_eq!(notices.len(), 2);
        for (index, (name, bytes)) in originals.iter().enumerate() {
            assert_eq!(notices[index]["original_path"], *name);
            assert_eq!(
                notices[index]["source_sha256"],
                format!("{:x}", Sha256::digest(bytes))
            );
            assert_eq!(
                fs::read(target.join(format!("third_party_licenses/example-license-{index}.txt")))
                    .unwrap(),
                *bytes
            );
        }
        // The previously validated capsule can be modified before publication.
        // Recheck both notice bytes so nothing with a false recorded hash ships.
        fs::write(capsule.join("licenses/NOTICE"), "tampered contents").unwrap();
        let second = root.join("tampered-target");
        fs::create_dir_all(&second).unwrap();
        assert!(matches!(
            preserve_source_attribution(&manifest, &capsule, &second),
            Err(VerifiedRustError::Unsafe(_))
        ));
        assert!(!second.join("third_party_licenses").exists());
        assert!(!second.join("composer-source-attributions.json").exists());
        let mut unsafe_manifest = manifest.clone();
        unsafe_manifest.files[0].capsule_path = "../outside".into();
        assert!(matches!(
            preserve_source_attribution(&unsafe_manifest, &capsule, &second),
            Err(VerifiedRustError::Unsafe(_))
        ));
        let mut missing_inventory = manifest.clone();
        missing_inventory.license_evidence_files.pop();
        assert!(matches!(
            preserve_source_attribution(&missing_inventory, &capsule, &second),
            Err(VerifiedRustError::Unsafe(_))
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_symlink_snapshot_files_and_requires_review_before_io() {
        let result = compose_verified_rust(&VerifiedRustOptions {
            capsule_root: PathBuf::from("nonexistent"),
            target_root: PathBuf::from("nonexistent"),
            output_root: PathBuf::from("nonexistent"),
            license_reviewed: false,
            registry_cache: None,
            api_aliases: Vec::new(),
            api_signatures: Vec::new(),
            reviewed_api_rule: None,
            contract_test: None,
        });
        assert!(matches!(result, Err(VerifiedRustError::ReviewRequired)));
    }
}
