//! Opt-in reuse of an existing, version-pinned public Rust crate.
//!
//! Cargo provides dependency acquisition/resolution and the upstream crate
//! provides the implementation: Composer does not regenerate its source.
//! Nothing from the external crate is built or executed on the host.
use std::{
    fs,
    path::{Component, Path, PathBuf},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    VerifiedRustError,
    reviewed::validate_contract_test_kind,
    verified::{docker_build, inspect_local_image_id, nonroot_container_user},
};

const EVIDENCE_FILE: &str = "composer-upstream-crate-evidence.json";

#[derive(Debug, Clone)]
pub struct UpstreamCrateOptions {
    pub target_root: PathBuf,
    pub output_root: PathBuf,
    pub package: String,
    pub version: String,
    pub public_symbol: String,
    pub target_alias: String,
    /// Optional isolated Cargo dependency key (e.g. composer_strsim).
    /// Allows two incompatible package versions to coexist if Cargo accepts them.
    pub dependency_alias: Option<String>,
    pub expected_archive_sha256: Option<String>,
    pub strict_closure_pins: Option<std::collections::BTreeMap<String, String>>,
    pub target_member: Option<String>,
    pub strict_git_cache: Option<PathBuf>,
    pub strict_git_pins: std::collections::BTreeMap<String, String>,
    pub disable_default_features: bool,
    pub macro_contract: bool,
    /// Optional reviewed target-owned String API contract, e.g. transliterate(String)->String.
    pub target_signature: Option<String>,
    pub contract_test: PathBuf,
    pub registry_cache: PathBuf,
    /// Human-reviewed provenance assertion, NOT automatic source/release matching.
    pub upstream_repository: String,
    pub upstream_commit: String,
    pub license_reviewed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpstreamCrateResult {
    pub output_root: PathBuf,
    pub package: String,
    pub locked_version: String,
    pub public_symbol: String,
    pub target_alias: String,
    pub target_signature: Option<String>,
    pub registry_checksum: String,
    pub reviewed_archive_verified: bool,
    pub upstream_repository: String,
    pub upstream_commit_claimed: String,
    pub provenance_commit_matched_to_registry_artifact: bool,
    pub original_target_unchanged: bool,
    pub offline_tests_passed: bool,
    pub evidence_path: PathBuf,
    pub elapsed_seconds: f64,
}

fn rust_identifier(value: &str) -> bool {
    !value.is_empty()
        && value != "_"
        && value.len() <= 80
        && value.as_bytes()[0].is_ascii_alphabetic()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn public_symbol_path(value: &str) -> bool {
    let segments = value.split("::").collect::<Vec<_>>();
    !segments.is_empty()
        && segments.len() <= 4
        && segments.iter().all(|segment| rust_identifier(segment))
}

fn package_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic())
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
        })
}

fn validated_upstream_repository(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let parts = rest.split('/').collect::<Vec<_>>();
    parts.len() == 2
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 100
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        })
}

pub(crate) fn locked_registry_checksum(
    lockfile: &Path,
    package: &str,
    version: &str,
) -> Result<String, VerifiedRustError> {
    let lock: toml::Value = toml::from_str(&fs::read_to_string(lockfile)?)
        .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    let packages = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| VerifiedRustError::Dependency("resolved lockfile has no packages".into()))?;
    let matched = packages
        .iter()
        .filter(|entry| {
            entry.get("name").and_then(toml::Value::as_str) == Some(package)
                && entry.get("version").and_then(toml::Value::as_str) == Some(version)
                && entry.get("source").and_then(toml::Value::as_str)
                    == Some("registry+https://github.com/rust-lang/crates.io-index")
        })
        .collect::<Vec<_>>();
    if matched.len() != 1 {
        return Err(VerifiedRustError::Dependency(format!(
            "pinned crates.io dependency {package} {version} not uniquely resolved in Cargo.lock"
        )));
    }
    // Older Cargo.lock V1 files place checksums in [metadata], whereas
    // newer Cargo records put them alongside each [[package]] entry.
    let legacy_key = format!(
        "checksum {package} {version} (registry+https://github.com/rust-lang/crates.io-index)"
    );
    let checksum = matched[0]
        .get("checksum")
        .and_then(toml::Value::as_str)
        .or_else(|| {
            lock.get("metadata")
                .and_then(toml::Value::as_table)
                .and_then(|table| table.get(&legacy_key))
                .and_then(toml::Value::as_str)
        })
        .ok_or_else(|| {
            VerifiedRustError::Dependency(format!(
                "registry package lock checksum is missing (lock_version={}, package_keys={:?})",
                lock.get("version")
                    .and_then(toml::Value::as_integer)
                    .unwrap_or(1),
                matched[0]
                    .as_table()
                    .map(|table| table.keys().collect::<Vec<_>>())
            ))
        })?;
    if checksum.len() != 64 || !checksum.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(VerifiedRustError::Dependency(
            "registry package lock checksum is invalid".into(),
        ));
    }
    Ok(checksum.to_owned())
}

/// An intentionally small typed wrapper: target-owned String arguments are
/// borrowed as &str for an existing upstream function. It never invents
/// business logic, calls the upstream implementation exactly once, and does
/// not accept arbitrary expressions. Cargo + independent tests verify types
/// and semantics before any output can be published.
fn reviewed_owned_string_adapter(
    options: &UpstreamCrateOptions,
) -> Result<Option<String>, VerifiedRustError> {
    let Some(signature) = &options.target_signature else {
        return Ok(None);
    };
    if signature.len() > 180 {
        return Err(VerifiedRustError::Unsafe(
            "reviewed external target signature exceeds 180 bytes".into(),
        ));
    }
    let parsed =
        crate::api_signature::parse_rule(&format!("{}={signature}", options.public_symbol))?;
    if parsed.name != options.target_alias
        || parsed.source != options.public_symbol
        || parsed.parameters.len() > 4
    {
        return Err(VerifiedRustError::Unsafe(
            "reviewed typed adapter requires target_alias(supported_types...)->supported_return_type"
                .into(),
        ));
    }
    // Borrow owned strings as before; otherwise pass typed values directly.
    // Rust checks parameter/result compatibility, even if behavioral tests
    // would accept a different inferred numeric type.
    let inputs = parsed
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            format!(
                "arg{index}: {}",
                if ty == "String" {
                    "::std::string::String"
                } else {
                    ty
                }
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let borrowed = parsed
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            if ty == "String" {
                format!("arg{index}.as_str()")
            } else {
                format!("arg{index}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Some(format!(
        "\n// Composer: type-checked adapter to existing external upstream implementation\n\
         /// Compiler-checked facade over the independently reviewed upstream API.\n\
         pub fn {}({inputs}) -> {} {{\n\
         {}::{}({borrowed})\n\
         }}\n",
        parsed.name,
        parsed.result,
        options
            .dependency_alias
            .as_deref()
            .unwrap_or(&options.package)
            .replace('-', "_"),
        options.public_symbol,
    )))
}

/// Reuse only an exact, ordinary registry dependency with identical feature policy.
pub(crate) fn exact_dependency_matches(
    value: &toml::Value,
    key: &str,
    package: &str,
    version: &str,
    disable_defaults: bool,
) -> bool {
    let pin = format!("={version}");
    if let Some(text) = value.as_str() {
        return key == package && text == pin && !disable_defaults;
    }
    let Some(table) = value.as_table() else {
        return false;
    };
    table
        .keys()
        .all(|k| matches!(k.as_str(), "package" | "version" | "default-features"))
        && table
            .get("package")
            .map_or(key == package, |v| v.as_str() == Some(package))
        && table.get("version").and_then(toml::Value::as_str) == Some(pin.as_str())
        && table
            .get("default-features")
            .map_or(!disable_defaults, |v| {
                v.as_bool() == Some(!disable_defaults)
            })
}

// Preserve the target edition, including workspace-inherited declarations.
fn requires_extern_crate(
    manifest: &toml::Value,
    workspace_root: &Path,
) -> Result<bool, VerifiedRustError> {
    let edition = manifest.get("package").and_then(|p| p.get("edition"));
    let inherited;
    let value = match edition {
        None => "2015",
        Some(v) if v.as_str().is_some() => v.as_str().unwrap(),
        Some(v) if v.get("workspace").and_then(toml::Value::as_bool) == Some(true) => {
            inherited = toml::from_str::<toml::Value>(&fs::read_to_string(
                workspace_root.join("Cargo.toml"),
            )?)
            .map_err(|e| VerifiedRustError::Toml(e.to_string()))?;
            inherited
                .get("workspace")
                .and_then(|w| w.get("package"))
                .and_then(|p| p.get("edition"))
                .and_then(toml::Value::as_str)
                .ok_or_else(|| {
                    VerifiedRustError::Unsafe("missing inherited workspace edition".into())
                })?
        }
        _ => {
            return Err(VerifiedRustError::Unsafe(
                "unsupported package edition declaration".into(),
            ));
        }
    };
    match value {
        "2015" => Ok(true),
        "2018" | "2021" | "2024" => Ok(false),
        _ => Err(VerifiedRustError::Unsafe("unsupported Rust edition".into())),
    }
}

fn legacy_dependency_binding(
    source: &str,
    dependency_key: &str,
) -> Result<String, VerifiedRustError> {
    let name = dependency_key.replace('-', "_");
    if !rust_identifier(&name) {
        return Err(VerifiedRustError::Unsafe(
            "invalid Rust 2015 dependency identifier".into(),
        ));
    }
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .map_err(|e| VerifiedRustError::Unsafe(format!("Rust source parser: {e}")))?;
    let tree = parser.parse(source, None).ok_or_else(|| {
        VerifiedRustError::Unsafe("invalid Rust source for legacy dependency binding".into())
    })?;
    let root = tree.root_node();
    if root.has_error() {
        return Err(VerifiedRustError::Unsafe(
            "invalid Rust source for legacy dependency binding".into(),
        ));
    }
    let mut cursor = root.walk();
    let mut attributed = false;
    for item in root.named_children(&mut cursor) {
        if item.kind() == "attribute_item" {
            attributed = true;
            continue;
        }
        if matches!(item.kind(), "line_comment" | "block_comment") {
            continue;
        }
        if item.kind() == "extern_crate_declaration" {
            let original = item
                .child_by_field_name("name")
                .and_then(|n| n.utf8_text(source.as_bytes()).ok());
            let alias = item
                .child_by_field_name("alias")
                .and_then(|n| n.utf8_text(source.as_bytes()).ok());
            if alias.or(original) == Some(name.as_str()) {
                if original == Some(name.as_str()) && !attributed {
                    return Ok(String::new());
                }
                return Err(VerifiedRustError::Unsafe(
                    "ambiguous legacy crate binding".into(),
                ));
            }
        }
        attributed = false;
    }
    Ok(format!(
        "\n// Composer: Rust 2015 dependency binding.\nextern crate {name};\n"
    ))
}

/// Publish a new target copy ONLY after Cargo's offline sandbox has compiled
/// the exact released upstream crate and run target-owned behavioral tests.
/// Caller must independently review licenses and selected upstream capabilities.
pub fn verify_upstream_crate(
    options: &UpstreamCrateOptions,
) -> Result<UpstreamCrateResult, VerifiedRustError> {
    verify_upstream_crate_internal(options, false)?
        .ok_or_else(|| VerifiedRustError::Unsafe("missing behavioral result".into()))
}

pub(crate) fn check_upstream_crate(
    options: &UpstreamCrateOptions,
) -> Result<(), VerifiedRustError> {
    if options.strict_closure_pins.is_none() || options.expected_archive_sha256.is_none() {
        return Err(VerifiedRustError::Unsafe(
            "compiler admission requires exact archive and closure pins".into(),
        ));
    }
    verify_upstream_crate_internal(options, true).map(|_| ())
}

fn verify_upstream_crate_internal(
    options: &UpstreamCrateOptions,
    check_only: bool,
) -> Result<Option<UpstreamCrateResult>, VerifiedRustError> {
    if !options.license_reviewed {
        return Err(VerifiedRustError::ReviewRequired);
    }
    if !package_identifier(&options.package)
        || !public_symbol_path(&options.public_symbol)
        || !rust_identifier(&options.target_alias)
        || !validated_upstream_repository(&options.upstream_repository)
        || options.upstream_commit.len() != 40
        || !options
            .upstream_commit
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(VerifiedRustError::Unsafe(
            "invalid crate, API symbol, alias, upstream GitHub URL or 40-digit upstream commit"
                .into(),
        ));
    }
    let exact = semver::Version::parse(&options.version)
        .map_err(|err| VerifiedRustError::Unsafe(format!("exact crate version required: {err}")))?;
    if exact.to_string() != options.version {
        return Err(VerifiedRustError::Unsafe(
            "crate version must be canonical and exact".into(),
        ));
    }

    let dependency_key = options
        .dependency_alias
        .as_deref()
        .unwrap_or(&options.package);
    if options.dependency_alias.is_some()
        && (!dependency_key.starts_with("composer_")
            || !package_identifier(dependency_key)
            || dependency_key == options.package)
    {
        return Err(VerifiedRustError::Unsafe(
            "isolated dependency aliases must be distinct, safe composer_ identifiers".into(),
        ));
    }

    if options.macro_contract && options.target_signature.is_some() {
        return Err(VerifiedRustError::Unsafe(
            "macro contracts cannot use a function signature adapter".into(),
        ));
    }
    let string_adapter = reviewed_owned_string_adapter(options)?;
    let archive_files = options
        .expected_archive_sha256
        .as_deref()
        .map(|digest| {
            crate::registry_provenance::verify_archive(
                &options.registry_cache,
                &options.package,
                &options.version,
                digest,
            )
        })
        .transpose()?;
    let source = options.target_root.canonicalize()?;
    let layout =
        crate::strict_workspace::StrictWorkspace::load(&source, options.target_member.as_deref())?;
    if layout.is_workspace && options.strict_closure_pins.is_none() {
        return Err(VerifiedRustError::Unsafe(
            "workspace requires strict dependency closure".into(),
        ));
    }
    let git_patch_pins = (options.strict_closure_pins.is_some()
        && options.strict_git_cache.is_some())
    .then_some(&options.strict_git_pins);
    crate::strict_workspace::verify_reviewed_git_patches(
        &source,
        &source.join("Cargo.lock"),
        git_patch_pins,
    )?;
    let target_dir = &layout.target_dir;
    // The reviewed contract is supplied by the target, not generated from
    // upstream source. Avoid accepting a test that Cargo could skip.
    validate_contract_test_kind(
        target_dir,
        &options.contract_test,
        &options.target_alias,
        options.macro_contract,
    )?;
    let manifest = target_dir.join("Cargo.toml");
    let toml_text = fs::read_to_string(&manifest)?;
    let mut cargo: toml::Value =
        toml::from_str(&toml_text).map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    if cargo.get("package").is_none() {
        return Err(VerifiedRustError::Dependency(
            "upstream crate adoption requires a standalone Cargo package".into(),
        ));
    }
    let needs_extern_crate = requires_extern_crate(&cargo, &source)?;
    let reuse_dependency = options.strict_closure_pins.is_some()
        && options.expected_archive_sha256.is_some()
        && cargo
            .get("dependencies")
            .and_then(toml::Value::as_table)
            .and_then(|deps| deps.get(dependency_key))
            .is_some_and(|v| {
                exact_dependency_matches(
                    v,
                    dependency_key,
                    &options.package,
                    &options.version,
                    options.disable_default_features,
                )
            });
    let lib = target_dir.join("src/lib.rs");
    let lib_meta = fs::symlink_metadata(&lib)?;
    if !lib_meta.is_file() || lib_meta.file_type().is_symlink() {
        return Err(VerifiedRustError::Unsafe(
            "target requires regular src/lib.rs".into(),
        ));
    }
    let lib_source = fs::read_to_string(&lib)?;
    if lib_source.contains(&format!("pub fn {}", options.target_alias))
        || lib_source.contains(&format!(" as {};", options.target_alias))
        || (!reuse_dependency
            && lib_source.contains(&format!("pub use {}", dependency_key.replace('-', "_"))))
    {
        return Err(VerifiedRustError::Unsafe(
            "target alias or upstream export may collide".into(),
        ));
    }
    // Prevent silently rewriting or shadowing existing dependency requirements.
    for group in ["dependencies", "build-dependencies", "dev-dependencies"] {
        if !(reuse_dependency && group == "dependencies")
            && cargo
                .get(group)
                .and_then(toml::Value::as_table)
                .is_some_and(|table| table.contains_key(dependency_key))
        {
            return Err(VerifiedRustError::Dependency(format!(
                "target already declares {}; resolve the dependency explicitly first",
                dependency_key
            )));
        }
    }
    if cargo.get("patch").is_some() || cargo.get("replace").is_some() {
        return Err(VerifiedRustError::Dependency(
            "targets with custom Cargo [patch]/[replace] registries are unsupported".into(),
        ));
    }
    let values = cargo
        .as_table_mut()
        .ok_or_else(|| VerifiedRustError::Toml("target manifest must be a table".into()))?;
    let dependencies = values
        .entry("dependencies")
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
        .as_table_mut()
        .ok_or_else(|| VerifiedRustError::Dependency("target [dependencies] is invalid".into()))?;
    let dependency_value = if options.dependency_alias.is_some() || options.disable_default_features
    {
        let mut renamed = toml::map::Map::new();
        if options.dependency_alias.is_some() {
            renamed.insert(
                "package".into(),
                toml::Value::String(options.package.clone()),
            );
        }
        if options.disable_default_features {
            renamed.insert("default-features".into(), toml::Value::Boolean(false));
        }
        renamed.insert(
            "version".into(),
            toml::Value::String(format!("={}", options.version)),
        );
        toml::Value::Table(renamed)
    } else {
        toml::Value::String(format!("={}", options.version))
    };
    if !reuse_dependency {
        dependencies.insert(dependency_key.to_owned(), dependency_value);
    }

    let dest = &options.output_root;
    if dest.exists() {
        return Err(VerifiedRustError::OutputExists(dest.clone()));
    }
    if !matches!(dest.components().next_back(), Some(Component::Normal(_))) {
        return Err(VerifiedRustError::Unsafe(
            "output must be a new, normal directory".into(),
        ));
    }
    let parent = dest
        .parent()
        .ok_or_else(|| {
            VerifiedRustError::Unsafe("output requires an existing parent directory".into())
        })?
        .canonicalize()?;
    let name = dest
        .file_name()
        .ok_or_else(|| VerifiedRustError::Unsafe("output requires a final name".into()))?;
    let output = parent.join(name);
    if output.starts_with(&source) || source.starts_with(&output) {
        return Err(VerifiedRustError::Unsafe(
            "output and original target must be separate directories".into(),
        ));
    }

    let id = Uuid::new_v4();
    let staged = parent.join(format!(".composer-upstream-{id}.tmp"));
    let results = parent.join(format!(".composer-upstream-results-{id}.tmp"));
    fs::create_dir(&staged)?;
    if let Err(err) = fs::create_dir(&results) {
        let _ = fs::remove_dir_all(&staged);
        return Err(err.into());
    }

    let outcome = (|| {
        layout.copy(&source, &staged)?;
        let staged_member = staged.join(&layout.relative_dir);
        let edited = toml::to_string_pretty(&cargo)
            .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
        if !reuse_dependency {
            fs::write(staged_member.join("Cargo.toml"), edited)?;
        }
        let mut updated_lib = lib_source.clone();
        if needs_extern_crate {
            updated_lib.push_str(&legacy_dependency_binding(&lib_source, dependency_key)?);
        }
        if let Some(adapter) = &string_adapter {
            updated_lib.push_str(adapter);
        } else {
            updated_lib.push_str(&format!(
                "\n// Composer: reviewed published crate reuse (no source regeneration)\n\
                 pub use {}::{} as {};\n",
                dependency_key.replace('-', "_"),
                options.public_symbol,
                options.target_alias
            ));
        }
        fs::write(staged_member.join("src/lib.rs"), updated_lib)?;
        let image_id = inspect_local_image_id()?;
        let user = nonroot_container_user()?;
        let started = Instant::now();
        let mut strict_lock = None;
        let mut closure = None;
        let mut git_metadata = None;
        if let Some(pins) = &options.strict_closure_pins {
            crate::verified::docker_resolve_lock(
                &staged,
                &results,
                &options.registry_cache,
                options.strict_git_cache.as_deref(),
                &image_id,
                &user,
                crate::verified::LockResolution {
                    workspace: layout.is_workspace,
                    pin: None,
                },
            )?;
            // Keep the strict approval gate intact. When Cargo chose an
            // unreviewed version, retry only an explicit unique reviewed pin.
            // All retries are offline and resolve-only; no candidate is built.
            let mut attempted = std::collections::BTreeSet::new();
            loop {
                let resolved = results.join("Cargo.lock");
                let Some((package, version)) =
                    crate::registry_provenance::reviewed_resolution_retry(&resolved, pins)?
                else {
                    break;
                };
                if attempted.len() >= 4 || !attempted.insert((package.clone(), version.clone())) {
                    return Err(VerifiedRustError::Unsafe(
                        "reviewed dependency resolution retry budget exhausted".into(),
                    ));
                }
                let bytes = crate::verified::read_bounded_cargo_lock(&resolved)?;
                fs::write(staged.join("Cargo.lock"), bytes)?;
                fs::remove_file(&resolved)?;
                let metadata = results.join("cargo-metadata.json");
                if metadata.exists() {
                    fs::remove_file(&metadata)?;
                }
                crate::verified::docker_resolve_lock(
                    &staged,
                    &results,
                    &options.registry_cache,
                    options.strict_git_cache.as_deref(),
                    &image_id,
                    &user,
                    crate::verified::LockResolution {
                        workspace: layout.is_workspace,
                        pin: Some((&package, &version)),
                    },
                )?;
            }
            if options.strict_git_cache.is_some() || layout.is_workspace {
                let metadata = results.join("cargo-metadata.json");
                if fs::metadata(&metadata)?.len() > 8 * 1024 * 1024 {
                    return Err(VerifiedRustError::Unsafe(
                        "Cargo metadata exceeds strict bound".into(),
                    ));
                }
                git_metadata = Some(serde_json::from_slice::<serde_json::Value>(&fs::read(
                    &metadata,
                )?)?);
            }
            if layout.is_workspace {
                layout.verify_metadata(git_metadata.as_ref().ok_or_else(|| {
                    VerifiedRustError::Unsafe("missing workspace metadata".into())
                })?)?;
            }
            let resolved = results.join("Cargo.lock");
            crate::strict_workspace::verify_reviewed_git_patches(
                &staged,
                &resolved,
                git_patch_pins,
            )?;
            closure = Some(crate::registry_provenance::verify_lock_closure(
                &resolved,
                &options.registry_cache,
                &layout.local_names,
                pins,
                options
                    .strict_git_cache
                    .as_deref()
                    .zip(git_metadata.as_ref())
                    .map(|(cache, meta)| (cache, &options.strict_git_pins, meta)),
            )?);
            let bytes = fs::read(&resolved)?;
            fs::write(staged.join("Cargo.lock"), &bytes)?;
            strict_lock = Some(bytes);
            fs::remove_file(&resolved)?;
        }
        let logs = if check_only {
            crate::verified::docker_check_candidate(
                &staged,
                &results,
                &options.registry_cache,
                options.strict_git_cache.as_deref(),
                &image_id,
                &user,
                layout.is_workspace,
            )?
        } else if strict_lock.is_some() {
            crate::verified::docker_build_strict(
                &staged,
                &results,
                &options.registry_cache,
                options.strict_git_cache.as_deref(),
                &image_id,
                &user,
                layout.is_workspace,
            )?
        } else {
            docker_build(
                &staged,
                &results,
                Some(&options.registry_cache),
                &image_id,
                &user,
            )?
        };
        let elapsed = started.elapsed().as_secs_f64();
        let lockfile = results.join("Cargo.lock");
        if let Some(before) = &strict_lock {
            if fs::read(&lockfile)? != *before {
                return Err(VerifiedRustError::Unsafe(
                    "strict dependency closure changed during verification".into(),
                ));
            }
            let after = crate::registry_provenance::verify_lock_closure(
                &lockfile,
                &options.registry_cache,
                &layout.local_names,
                options.strict_closure_pins.as_ref().unwrap(),
                options
                    .strict_git_cache
                    .as_deref()
                    .zip(git_metadata.as_ref())
                    .map(|(cache, meta)| (cache, &options.strict_git_pins, meta)),
            )?;
            if Some(&after) != closure.as_ref() {
                return Err(VerifiedRustError::Unsafe(
                    "strict dependency closure changed after verification".into(),
                ));
            }
        }
        let locked_checksum =
            locked_registry_checksum(&lockfile, &options.package, &options.version)?;
        if let Some(expected) = options.expected_archive_sha256.as_deref()
            && (locked_checksum != expected
                || Some(crate::registry_provenance::verify_archive(
                    &options.registry_cache,
                    &options.package,
                    &options.version,
                    expected,
                )?) != archive_files)
        {
            return Err(VerifiedRustError::Unsafe(
                "reviewed archive / Cargo lock checksum mismatch".into(),
            ));
        }
        // Cargo's resolved lock graph is preserved as structured evidence,
        // not inferred from source names or a shallow cargo tree listing.
        if check_only {
            return Ok(None);
        }
        let lock_meta = fs::metadata(&lockfile)?;
        if lock_meta.len() > 4 * 1024 * 1024 {
            return Err(VerifiedRustError::Unsafe(
                "resolved lock graph exceeds 4 MiB".into(),
            ));
        }
        let resolved_lock: toml::Value = toml::from_str(&fs::read_to_string(&lockfile)?)
            .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
        let packages = resolved_lock
            .get("package")
            .and_then(toml::Value::as_array)
            .ok_or_else(|| {
                VerifiedRustError::Dependency("missing resolved package graph".into())
            })?;
        fs::copy(&lockfile, staged.join("Cargo.lock"))?;
        fs::write(
            staged.join("composer-cargo-lock-graph.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "source": "Cargo.lock produced by offline Cargo verification",
                "package_count": packages.len(),
                "packages": packages,
                "limitations": "Lockfile includes resolved packages, not proof of target-specific active features or freestanding no_std support."
            }))?,
        )?;
        let evidence = serde_json::json!({
            "schema_version": 1,
            "mode": "reuse_published_third_party_crate",
            "package": options.package,
            "pinned_version": options.version,
            "registry_checksum": locked_checksum,
            "reviewed_archive_verified": archive_files.is_some(),
            "strict_registry_closure": closure,
            "workspace_all_targets": layout.is_workspace,
            "target_member": options.target_member,
            "reviewed_archive_files_matched": archive_files,
            "cargo_lock_graph": "composer-cargo-lock-graph.json",
            "public_symbol": options.public_symbol,
            "target_alias": options.target_alias,
            "dependency_alias": options.dependency_alias,
            "existing_dependency_reused": reuse_dependency,
            "default_features_disabled": options.disable_default_features,
            "macro_contract": options.macro_contract,
            "target_signature": options.target_signature,
            "adapter_kind": if string_adapter.is_some() { "compiler_checked_explicit_signature" } else { "direct_reexport" },
            "contract_test": options.contract_test,
            "upstream_repository_claimed": options.upstream_repository,
            "upstream_commit_claimed": options.upstream_commit,
            "provenance_commit_matched_to_registry_artifact": false,
            "human_license_review_attested": true,
            "docker_image_id": image_id,
            "network_disabled": true,
            "original_target_unchanged": true,
            "offline_tests_passed": true,
            "elapsed_seconds": elapsed,
            "log_tail": logs,
            "limitations": "Registry artifact is verified by Cargo checksum; supplied GitHub commit is metadata, not cryptographically matched to the released archive. License clearance and complete semantic equivalence are not certified."
        });
        fs::write(
            staged.join(EVIDENCE_FILE),
            serde_json::to_vec_pretty(&evidence)?,
        )?;
        fs::rename(&staged, &output)?;
        Ok(Some(UpstreamCrateResult {
            output_root: output.clone(),
            package: options.package.clone(),
            locked_version: options.version.clone(),
            public_symbol: options.public_symbol.clone(),
            target_alias: options.target_alias.clone(),
            target_signature: options.target_signature.clone(),
            registry_checksum: locked_checksum,
            reviewed_archive_verified: archive_files.is_some(),
            upstream_repository: options.upstream_repository.clone(),
            upstream_commit_claimed: options.upstream_commit.clone(),
            provenance_commit_matched_to_registry_artifact: false,
            original_target_unchanged: true,
            offline_tests_passed: true,
            evidence_path: output.join(EVIDENCE_FILE),
            elapsed_seconds: elapsed,
        }))
    })();
    let _ = fs::remove_dir_all(&results);
    if check_only || outcome.is_err() {
        let _ = fs::remove_dir_all(&staged);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_legacy_and_inherited_rust_editions() {
        let root = std::env::temp_dir().join(format!("composer-edition-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[workspace.package]\nedition='2015'\n",
        )
        .unwrap();
        for (declaration, expected) in [
            ("", true),
            ("edition='2015'", true),
            ("edition='2024'", false),
            ("edition.workspace=true", true),
        ] {
            let manifest: toml::Value =
                toml::from_str(&format!("[package]\nname='example'\n{declaration}\n")).unwrap();
            assert_eq!(requires_extern_crate(&manifest, &root).unwrap(), expected);
        }
        let bad: toml::Value = toml::from_str("[package]\nedition='9999'\n").unwrap();
        assert!(requires_extern_crate(&bad, &root).is_err());
        assert!(
            legacy_dependency_binding("", "foo-bar")
                .unwrap()
                .contains("extern crate foo_bar;")
        );
        assert!(
            legacy_dependency_binding("extern crate foo_bar;", "foo-bar")
                .unwrap()
                .is_empty()
        );
        assert!(legacy_dependency_binding("extern crate other as foo_bar;", "foo-bar").is_err());
        assert!(
            legacy_dependency_binding("#[cfg(test)] extern crate foo_bar;", "foo-bar").is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_non_pinned_or_injected_upstream_inputs() {
        for value in ["^1.0", "1", ">=1.0", "1.0.0;pwd"] {
            assert!(semver::Version::parse(value).is_err());
        }
        for value in ["strsim;sh", "owner/repo", "../strsim", ""] {
            assert!(!package_identifier(value));
        }
        for value in [
            "https://evil.invalid/owner/repo",
            "https://github.com/owner/repo/tree/main",
            "https://github.com/owner/repo?token=x",
        ] {
            assert!(!validated_upstream_repository(value));
        }
        assert!(validated_upstream_repository(
            "https://github.com/rapidfuzz/strsim-rs"
        ));
        assert!(package_identifier("strsim"));
        assert!(rust_identifier("jaro"));
        assert!(rust_identifier("ported_jaro"));
        assert!(public_symbol_path("str::jaro"));
        assert!(!public_symbol_path("str::danger!"));
        assert!(!public_symbol_path("::jaro"));
    }

    #[test]
    fn generates_only_bounded_compiler_checked_borrowing_adapters() {
        let options = UpstreamCrateOptions {
            target_root: PathBuf::from("original"),
            output_root: PathBuf::from("new-output"),
            package: "deunicode".into(),
            version: "1.6.2".into(),
            public_symbol: "deunicode".into(),
            target_alias: "transliterate".into(),
            dependency_alias: None,
            expected_archive_sha256: None,
            strict_closure_pins: None,
            target_member: None,
            strict_git_cache: None,
            strict_git_pins: Default::default(),
            disable_default_features: false,
            macro_contract: false,
            target_signature: Some("transliterate(String)->String".into()),
            contract_test: PathBuf::from("tests/contract.rs"),
            registry_cache: PathBuf::from("registry"),
            upstream_repository: "https://github.com/kornelski/deunicode".into(),
            upstream_commit: "cfb8552fbbdf6d1f3f996ee4f2e78ec5e482bcef".into(),
            license_reviewed: true,
        };
        let adapter = reviewed_owned_string_adapter(&options).unwrap().unwrap();
        assert!(adapter.contains("deunicode::deunicode(arg0.as_str())"));
        assert!(adapter.contains("pub fn transliterate(arg0: ::std::string::String)"));
        for invalid in [
            "transliterate(String);panic!()->String",
            "different(String)->String",
            "transliterate(Vec<u8>)->String",
            "transliterate(String)->&str",
        ] {
            let proposal = UpstreamCrateOptions {
                target_signature: Some(invalid.into()),
                ..options.clone()
            };
            assert!(
                reviewed_owned_string_adapter(&proposal).is_err(),
                "{invalid}"
            );
        }
        let typed = UpstreamCrateOptions {
            target_signature: Some("transliterate(&str)->String".into()),
            ..options.clone()
        };
        assert!(
            reviewed_owned_string_adapter(&typed)
                .unwrap()
                .unwrap()
                .contains("deunicode::deunicode(arg0)")
        );
        let unchanged = UpstreamCrateOptions {
            target_signature: None,
            ..options
        };
        assert!(reviewed_owned_string_adapter(&unchanged).unwrap().is_none());
    }

    #[test]
    fn fails_without_license_review_before_touching_target() {
        let opts = UpstreamCrateOptions {
            target_root: PathBuf::from("does-not-exist"),
            output_root: PathBuf::from("should-not-exist"),
            package: "strsim".into(),
            version: "0.11.1".into(),
            public_symbol: "jaro".into(),
            target_alias: "ported_jaro".into(),
            dependency_alias: None,
            expected_archive_sha256: None,
            strict_closure_pins: None,
            target_member: None,
            strict_git_cache: None,
            strict_git_pins: Default::default(),
            disable_default_features: false,
            macro_contract: false,
            target_signature: None,
            contract_test: PathBuf::from("tests/contract.rs"),
            registry_cache: PathBuf::from("cache"),
            upstream_repository: "https://github.com/rapidfuzz/strsim-rs".into(),
            upstream_commit: "dacc84c0dc61eff0ee0ff66962bcf2e17018ad26".into(),
            license_reviewed: false,
        };
        assert!(matches!(
            verify_upstream_crate(&opts),
            Err(VerifiedRustError::ReviewRequired)
        ));
    }
}

#[cfg(test)]
mod exact_reuse_tests {
    use super::*;
    #[test]
    fn exact_registry_dependency_reuse_requires_same_version_and_policy() {
        let plain = toml::Value::String("=0.11.1".into());
        assert!(exact_dependency_matches(
            &plain, "strsim", "strsim", "0.11.1", false
        ));
        assert!(!exact_dependency_matches(
            &plain, "strsim", "strsim", "0.10.0", false
        ));
        assert!(!exact_dependency_matches(
            &plain, "strsim", "strsim", "0.11.1", true
        ));
        let manifest: toml::Value = toml::from_str("[dependencies]\ncomposer_strsim = {package='strsim', version='=0.11.1', default-features=false}\nunsafe_src = {package='strsim', version='=0.11.1', path='../local'}").unwrap();
        assert!(exact_dependency_matches(
            &manifest["dependencies"]["composer_strsim"],
            "composer_strsim",
            "strsim",
            "0.11.1",
            true
        ));
        assert!(!exact_dependency_matches(
            &manifest["dependencies"]["unsafe_src"],
            "unsafe_src",
            "strsim",
            "0.11.1",
            false
        ));
    }
}
