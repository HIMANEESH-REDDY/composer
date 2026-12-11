//! Explicit, reviewed native dependency closures for the isolated polyglot runner.
//! Python supports universal wheels only. C/C++ uses installed packages in the
//! exact reviewed runtime image, not unverified Conan/vcpkg binary artifacts.
use crate::{PolyglotError, PolyglotOptions, resolve_native_dependencies};
use composer_intelligence::SourceLanguage;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_TOTAL: u64 = 64 * 1024 * 1024;
const MAX_PACKAGES: usize = 128;

#[path = "polyglot_cargo_registry.rs"]
mod cargo_archives;
#[path = "polyglot_cargo.rs"]
mod cargo_closure;
#[path = "polyglot_dependency_edges.rs"]
mod dependency_edges;
#[path = "polyglot_module_archives.rs"]
mod module_archives;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolyglotDependencyRequest {
    pub component_index: usize,
    pub ecosystem: String,
    pub requirements: BTreeMap<String, String>,
    pub cache: PathBuf,
    pub reviewed_local_cache: bool,
}

fn invalid(message: &str) -> PolyglotError {
    PolyglotError::InvalidOutput(message.into())
}
fn compatible(ecosystem: &str, language: SourceLanguage) -> bool {
    matches!(
        (ecosystem, language),
        ("cargo", SourceLanguage::Rust)
            | ("python", SourceLanguage::Python)
            | ("cpp", SourceLanguage::C | SourceLanguage::Cpp)
            | (
                "npm",
                SourceLanguage::JavaScript | SourceLanguage::TypeScript
            )
            | ("go", SourceLanguage::Go)
    )
}
pub(crate) fn validate_requests(
    options: &PolyglotOptions,
    requests: &[PolyglotDependencyRequest],
) -> Result<(), PolyglotError> {
    let mut seen = BTreeSet::new();
    for request in requests {
        let component = options
            .components
            .get(request.component_index)
            .ok_or_else(|| invalid("dependency component index out of bounds"))?;
        if !seen.insert(request.component_index)
            || !request.reviewed_local_cache
            || !compatible(&request.ecosystem, component.language)
            || (request.ecosystem == "cargo" && component.entrypoint != Path::new("Cargo.toml"))
            || (request.ecosystem == "go"
                && component.entrypoint.extension().and_then(|x| x.to_str()) != Some("go"))
        {
            return Err(invalid(
                "duplicate, unreviewed or unsupported dependency runtime request",
            ));
        }
    }
    Ok(())
}
fn atom(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
        && !s.contains("..")
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn field<'a>(row: &'a serde_json::Value, key: &str) -> Result<&'a str, PolyglotError> {
    row.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid("missing dependency identity"))
}
fn regular(path: &Path, max: u64) -> Result<Vec<u8>, PolyglotError> {
    use std::io::Read;
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(invalid("dependency reparse point refused"));
        }
    }
    if !meta.is_file() || meta.len() > max {
        return Err(invalid("unsafe or oversized dependency file"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(invalid("dependency file exceeds byte bound"));
    }
    Ok(bytes)
}
fn rows(report: &serde_json::Value) -> Result<&Vec<serde_json::Value>, PolyglotError> {
    report
        .get("packages")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty() && a.len() <= MAX_PACKAGES)
        .ok_or_else(|| invalid("unsupported package closure size"))
}
fn lock_python(
    report: &serde_json::Value,
) -> Result<(String, BTreeMap<String, String>), PolyglotError> {
    let mut lock = String::new();
    let mut wheels = BTreeMap::new();
    let mut names = BTreeSet::new();
    for row in rows(report)? {
        let name = field(row, "name")?;
        let version = field(row, "version")?;
        let sha = field(row, "sha256")?;
        let wheel = field(row, "wheel")?;
        // Only portable wheels: host resolver may otherwise select a Windows
        // wheel incompatible with the Linux verification image.
        let normalized = name.to_ascii_lowercase().replace(['_', '.'], "-");
        if !atom(name)
            || !atom(version)
            || !digest(sha)
            || !atom(wheel)
            || !wheel.ends_with("-none-any.whl")
            || !names.insert(normalized)
            || wheels.insert(wheel.to_owned(), sha.to_owned()).is_some()
        {
            return Err(invalid(
                "unsafe, duplicate or nonportable Python dependency",
            ));
        }
        lock.push_str(&format!("{name}=={version} --hash=sha256:{sha}\n"));
    }
    Ok((lock, wheels))
}
fn pc_metadata(report: &serde_json::Value) -> Result<BTreeMap<String, Vec<u8>>, PolyglotError> {
    let mut files = BTreeMap::new();
    let mut versions = String::new();
    let mut names = BTreeSet::new();
    for row in rows(report)? {
        let name = field(row, "name")?;
        let version = field(row, "version")?;
        if !atom(name) || !atom(version) || !names.insert(name.to_owned()) {
            return Err(invalid("invalid pkg-config identity"));
        }
        versions.push_str(&format!("{name}|{version}\n"));
        for key in ["requires", "requires_private"] {
            let deps = row
                .get(key)
                .and_then(|v| v.as_array())
                .ok_or_else(|| invalid("missing pkg-config dependency edges"))?;
            let mut lines = Vec::new();
            for dep in deps {
                let line = dep
                    .as_str()
                    .ok_or_else(|| invalid("invalid pkg-config edge"))?;
                if line.len() > 256
                    || line.is_empty()
                    || !line
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.+- <>=!".contains(&b))
                {
                    return Err(invalid("unsafe pkg-config edge"));
                }
                lines.push(line);
            }
            lines.sort_unstable();
            let text = if lines.is_empty() {
                String::new()
            } else {
                lines.join("\n") + "\n"
            };
            files.insert(format!("{name}.{key}"), text.into_bytes());
        }
    }
    for row in rows(report)? {
        for key in ["requires", "requires_private"] {
            for edge in row[key]
                .as_array()
                .ok_or_else(|| invalid("missing dependency edges"))?
            {
                let dep = edge
                    .as_str()
                    .and_then(|line| line.split_whitespace().next())
                    .ok_or_else(|| invalid("missing edge package name"))?;
                if !names.contains(dep) {
                    return Err(invalid(
                        "pkg-config dependency edge is missing its resolved package",
                    ));
                }
            }
        }
    }
    let req = report
        .get("requirements")
        .and_then(|v| v.as_object())
        .ok_or_else(|| invalid("missing direct native requirements"))?;
    if req.is_empty() || req.keys().any(|name| !names.contains(name)) {
        return Err(invalid("direct native dependency absent from closure"));
    }
    files.insert("packages.txt".into(), versions.into_bytes());
    files.insert(
        "direct.txt".into(),
        (req.keys().cloned().collect::<Vec<_>>().join("\n") + "\n").into_bytes(),
    );
    Ok(files)
}
// Only an explicit native solver conflict is eligible for one retry. Integrity,
// review, transport and runtime failures never trigger fallback.
fn resolve_with_fallback<F>(
    request: &PolyglotDependencyRequest,
    fallback: Option<&Path>,
    mut solve: F,
) -> Result<(serde_json::Value, PathBuf, bool), PolyglotError>
where
    F: FnMut(&Path) -> Result<serde_json::Value, crate::VerifiedRustError>,
{
    match solve(&request.cache) {
        Ok(report) => Ok((report, request.cache.clone(), false)),
        Err(error) => {
            let recoverable = matches!(&error,crate::VerifiedRustError::Dependency(msg) if msg.starts_with("native dependency resolution: metadata request failed: dependency resolution conflict:"));
            let Some(cache) = fallback
                .filter(|p| *p != request.cache && request.reviewed_local_cache && recoverable)
            else {
                return Err(invalid(&format!(
                    "native dependency resolution refused: {error}"
                )));
            };
            // The native bridge independently canonicalizes and checks the same reviewed root.
            let report = solve(cache).map_err(|e| {
                invalid(&format!(
                    "native constraint-preserving recovery failed: {e}"
                ))
            })?;
            Ok((report, cache.to_path_buf(), true))
        }
    }
}

fn go_minor(value: &str) -> Option<u32> {
    let mut parts = value.split('.');
    if parts.next()? != "1" {
        return None;
    }
    let minor = parts.next()?;
    if minor.is_empty()
        || minor.len() > 3
        || !minor.bytes().all(|b| b.is_ascii_digit())
        || (minor.len() > 1 && minor.starts_with('0'))
        || parts.next().is_some()
    {
        return None;
    }
    minor.parse().ok()
}

fn select_go_target(version: &str, configured: Option<&str>) -> Result<String, PolyglotError> {
    let mut fields = version.split_whitespace();
    if fields.next() != Some("go") || fields.next() != Some("version") {
        return Err(invalid("invalid Go runtime version evidence"));
    }
    let version = fields
        .next()
        .and_then(|v| v.strip_prefix("go"))
        .ok_or_else(|| invalid("missing Go runtime version"))?;
    let mut parts = version.split('.');
    let major = parts.next().unwrap_or("");
    let minor = parts.next().unwrap_or("");
    let patch = parts.next().unwrap_or("");
    if parts.next().is_some() || patch.is_empty() || !patch.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid("unsupported Go runtime release"));
    }
    let version = format!("{major}.{minor}");
    let max = go_minor(&version).ok_or_else(|| invalid("unsupported Go runtime version"))?;
    if let Some(target) = configured {
        let requested = go_minor(target).ok_or_else(|| invalid("invalid configured Go target"))?;
        if requested > max {
            return Err(invalid(
                "configured Go target exceeds reviewed runtime version",
            ));
        }
        return Ok(target.to_owned());
    }
    Ok(version)
}

fn reviewed_go_target(image: &str) -> Result<String, PolyglotError> {
    // Called after immutable runtime image admission. No source or host mount.
    let name = format!("composer-go-version-{}", uuid::Uuid::new_v4().simple());
    let mut command = std::process::Command::new("docker");
    command.args([
        "run",
        "--rm",
        "--pull=never",
        "--name",
        &name,
        "--network=none",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--pids-limit=32",
        "--memory=128m",
        "--cpus=1",
        "--user",
        &crate::polyglot::container_user()?,
        "--env",
        "GOTOOLCHAIN=local",
        "--env",
        "GOENV=off",
        "--entrypoint",
        "go",
        image,
        "version",
    ]);
    let output = match crate::external_discovery::bounded_command_with_timeout(
        &mut command,
        "reviewed Go runtime version",
        std::time::Duration::from_secs(30),
    ) {
        Ok(output) => output,
        Err(error) => {
            let _ = std::process::Command::new("docker")
                .args(["rm", "-f", &name])
                .output();
            return Err(invalid(&format!(
                "Go runtime version probe refused: {error}"
            )));
        }
    };
    let configured = std::env::var("COMPOSER_NATIVE_GO_TARGET").ok();
    select_go_target(&output, configured.as_deref())
}

pub(crate) fn prepare(
    request: &PolyglotDependencyRequest,
    root: &Path,
    runtime_root: &Path,
    runtime_image: &str,
) -> Result<serde_json::Value, PolyglotError> {
    if request.ecosystem == "cargo" {
        match fs::symlink_metadata(request.cache.join("review.json")) {
            Ok(_) => return cargo_closure::prepare(request, root, runtime_root),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    let fallback = std::env::var_os(format!(
        "COMPOSER_NATIVE_FALLBACK_{}",
        request.ecosystem.to_ascii_uppercase()
    ))
    .map(PathBuf::from);
    let manifest = if request.ecosystem == "cargo" {
        Some(regular(&runtime_root.join("Cargo.toml"), 1024 * 1024)?)
    } else {
        None
    };
    let go_target = if request.ecosystem == "go" {
        Some(reviewed_go_target(runtime_image)?)
    } else {
        None
    };
    let (mut report, cache, recovered) =
        resolve_with_fallback(request, fallback.as_deref(), |cache| {
            if let Some(target) = &go_target {
                return crate::native_resolution::resolve_native_go_target(
                    &request.requirements,
                    cache,
                    request.reviewed_local_cache,
                    target,
                );
            }
            if let Some(bytes) = &manifest {
                return crate::native_resolution::resolve_native_cargo_manifest(
                    &request.requirements,
                    cache,
                    request.reviewed_local_cache,
                    bytes,
                );
            }
            resolve_native_dependencies(
                &request.ecosystem,
                &request.requirements,
                cache,
                request.reviewed_local_cache,
            )
        })?;
    if let Some(target) = go_target {
        report["target_go_version"] = serde_json::json!(target);
        report["target_go_image_id"] = serde_json::json!(runtime_image);
    }
    report["constraint_preserving_recovery"] = serde_json::json!({
        "attempts": if recovered {2} else {1}, "recovered": recovered,
        "constraints_changed":false,"strategy":if recovered {"alternate_operator_reviewed_cache"}else{"primary_cache"}
    });
    fs::create_dir(root)?;
    if request.ecosystem == "cargo" {
        cargo_archives::stage(&report, &cache, root)?;
        cargo_archives::validate_manifest(&runtime_root.join("Cargo.toml"), &report, root, true)?;
    } else if request.ecosystem == "python" {
        let (lock, wheels) = lock_python(&report)?;
        let directory = root.join("wheels");
        fs::create_dir(&directory)?;
        let mut total = 0u64;
        for (wheel, sha) in wheels {
            let bytes = regular(&cache.join(&wheel), MAX_FILE)?;
            total += bytes.len() as u64;
            if total > MAX_TOTAL || format!("{:x}", Sha256::digest(&bytes)) != sha {
                return Err(invalid("wheel closure digest or aggregate size mismatch"));
            }
            fs::write(directory.join(wheel), bytes)?;
        }
        fs::write(root.join("requirements.lock"), lock)?;
    } else if matches!(request.ecosystem.as_str(), "npm" | "go") {
        let plan = crate::polyglot_dependencies::module_archives::plan(&report)?;
        crate::polyglot_dependencies::module_archives::stage(&plan, &cache, root)?;
    } else if request.ecosystem == "cpp" {
        for (name, bytes) in pc_metadata(&report)? {
            fs::write(root.join(name), bytes)?;
        }
    } else {
        return Err(invalid(
            "dependency graph is planning-only for this runtime",
        ));
    }
    fs::write(
        root.join("resolution.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    if request.ecosystem == "python" {
        let mut command = std::process::Command::new("docker");
        let name = format!("composer-python-markers-{}", uuid::Uuid::new_v4().simple());
        command.args([
            "run",
            "--rm",
            "--pull=never",
            "--name",
            &name,
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--pids-limit=32",
            "--memory=128m",
            "--cpus=1",
            "--user",
            &crate::polyglot::container_user()?,
            "--mount",
            &crate::polyglot::mount_arg(root, "/deps", true)?,
            "--entrypoint",
            "python3",
            runtime_image,
            "-I",
            "-c",
            include_str!("../../../scripts/evaluate-python-target-closure.py"),
        ]);
        let output = crate::external_discovery::bounded_command_with_timeout(
            &mut command,
            "target Python dependency markers",
            std::time::Duration::from_secs(30),
        );
        let output = match output {
            Ok(value) => value,
            Err(error) => {
                let _ = std::process::Command::new("docker")
                    .args(["rm", "-f", &name])
                    .output();
                return Err(invalid(&format!("target Python closure refused: {error}")));
            }
        };
        let evaluated: serde_json::Value = serde_json::from_str(&output)?;
        report["target_python_markers"] = evaluated;
        report["target_python_image_id"] = serde_json::json!(runtime_image);
        fs::write(
            root.join("resolution.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
    }
    validate_prepared(
        root,
        match request.ecosystem.as_str() {
            "cargo" => SourceLanguage::Rust,
            "python" => SourceLanguage::Python,
            "npm" => SourceLanguage::JavaScript,
            "go" => SourceLanguage::Go,
            _ => SourceLanguage::C,
        },
        runtime_root,
    )?;
    Ok(report)
}
pub(crate) fn validate_prepared(
    root: &Path,
    language: SourceLanguage,
    runtime_root: &Path,
) -> Result<(), PolyglotError> {
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(invalid("unsafe dependency root"));
    }
    let report: serde_json::Value =
        serde_json::from_slice(&regular(&root.join("resolution.json"), 1024 * 1024)?)?;
    if !compatible(field(&report, "ecosystem")?, language)
        || report.get("resolution_only").and_then(|v| v.as_bool()) != Some(true)
    {
        return Err(invalid("dependency report/runtime mismatch"));
    }
    if language == SourceLanguage::Rust {
        if report.get("strict_registry_closure").is_some() {
            cargo_closure::validate(root, &report)?;
            let manifest = regular(&runtime_root.join("Cargo.toml"), 1024 * 1024)?;
            if format!("{:x}", Sha256::digest(&manifest)) != field(&report, "manifest_sha256")? {
                return Err(invalid("frozen Cargo runtime manifest changed"));
            }
        } else {
            cargo_archives::validate(&report, root)?;
            cargo_archives::validate_manifest(
                &runtime_root.join("Cargo.toml"),
                &report,
                root,
                false,
            )?;
        }
    } else if language == SourceLanguage::Python {
        let (lock, wheels) = lock_python(&report)?;
        if regular(&root.join("requirements.lock"), 1024 * 1024)? != lock.as_bytes() {
            return Err(invalid("Python lock differs from resolved closure"));
        }
        let wheel_root = root.join("wheels");
        let meta = fs::symlink_metadata(&wheel_root)?;
        if !meta.is_dir()
            || meta.file_type().is_symlink()
            || fs::read_dir(&wheel_root)?.count() != wheels.len()
        {
            return Err(invalid("unexpected wheel inventory"));
        }
        let mut total = 0u64;
        for (wheel, sha) in wheels {
            let bytes = regular(&wheel_root.join(wheel), MAX_FILE)?;
            total += bytes.len() as u64;
            if total > MAX_TOTAL || format!("{:x}", Sha256::digest(&bytes)) != sha {
                return Err(invalid("staged dependency digest mismatch"));
            }
        }
    } else if matches!(
        language,
        SourceLanguage::JavaScript | SourceLanguage::TypeScript | SourceLanguage::Go
    ) {
        module_archives::validate(&module_archives::plan(&report)?, root)?;
    } else {
        for (name, expected) in pc_metadata(&report)? {
            if regular(&root.join(name), 1024 * 1024)? != expected {
                return Err(invalid("pkg-config closure differs from resolved evidence"));
            }
        }
    }
    Ok(())
}
pub(crate) fn dependency_runtime_script(
    language: SourceLanguage,
    base: &str,
    root: &Path,
) -> Result<String, PolyglotError> {
    match language {
        SourceLanguage::Rust => {
            let report: serde_json::Value =
                serde_json::from_slice(&regular(&root.join("resolution.json"), 1024 * 1024)?)?;
            if report.get("strict_registry_closure").is_some() {
                Ok(cargo_closure::RUNTIME.to_owned())
            } else {
                Ok(cargo_archives::runtime_script())
            }
        }
        SourceLanguage::Python => Ok(format!(
            "set -eu; python3 -I -m pip --isolated install --no-index --only-binary=:all: --ignore-installed --no-cache-dir --require-hashes --find-links /deps/wheels --target /tmp/dependencies -r /deps/requirements.lock > /case/dependencies.log 2>&1; export PYTHONPATH=/tmp/dependencies; {base}"
        )),
        SourceLanguage::JavaScript | SourceLanguage::TypeScript | SourceLanguage::Go => {
            module_archives::runtime_script(language)
        }
        SourceLanguage::C | SourceLanguage::Cpp => {
            // Fixed shell; no eval or caller-controlled command text.
            // Compare every selected version and every public/private edge
            // against pkg-config in the actual compile image, then allow only
            // basic compiler include/library arguments. Paths come from the
            // explicitly reviewed immutable image, not application source.
            let prefix = r#"set -eu; export LC_ALL=C; set -f; while IFS='|' read -r pkg version; do test "$(pkg-config --modversion "$pkg")" = "$version"; pkg-config --print-requires "$pkg" > /tmp/composer-unsorted; sort /tmp/composer-unsorted > /tmp/composer-edges; cmp /tmp/composer-edges "/deps/$pkg.requires"; pkg-config --print-requires-private "$pkg" > /tmp/composer-unsorted; sort /tmp/composer-unsorted > /tmp/composer-edges; cmp /tmp/composer-edges "/deps/$pkg.requires_private"; done < /deps/packages.txt; direct=$(cat /deps/direct.txt); flags=$(pkg-config --cflags --libs --static $direct); for flag in $flags; do case "$flag" in -I/*|-L/*|-l[a-zA-Z0-9_]*|-pthread) ;; *) echo 'unsupported pkg-config compiler argument' >&2; exit 78;; esac; done; "#;
            let needle = " -o /tmp/component \"$@\"";
            if !base.contains(needle) {
                return Err(invalid("native compiler script boundary changed"));
            }
            Ok(format!(
                "{prefix}{}",
                base.replace(needle, " -o /tmp/component \"$@\" $flags")
            ))
        }
        _ => Err(invalid("dependency runtime is not implemented")),
    }
}

/// A component-scoped closure graph, not a claim that all native edge
/// expressions have been normalized into selected-version package edges.
pub(crate) fn closure_graph(
    components: &[String],
    closures: &[serde_json::Value],
) -> Result<serde_json::Value, PolyglotError> {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut pending = Vec::new();
    let mut inactive = Vec::new();
    for (i, name) in components.iter().enumerate() {
        nodes.push(serde_json::json!({"id": format!("component:{i}"), "kind":"component", "capability_id":name}));
        if i > 0 {
            edges.push(serde_json::json!({"from":format!("component:{}",i-1),"to":format!("component:{i}"),"kind":"pipeline_order"}));
        }
    }
    let mut seen = BTreeSet::new();
    let mut variants: BTreeMap<(&str, &str), BTreeMap<usize, BTreeSet<&str>>> = BTreeMap::new();
    for closure in closures {
        let i = closure["component_index"]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .filter(|i| *i < components.len() && seen.insert(*i))
            .ok_or_else(|| invalid("invalid closure graph component identity"))?;
        let report = &closure["resolution"];
        let ecosystem = field(report, "ecosystem")?;
        for (j, row) in rows(report)?.iter().enumerate() {
            let id = format!("package:{i}:{j}");
            let name = if ecosystem == "npm" {
                field(row, "path")?
            } else {
                field(
                    row,
                    if ecosystem == "cargo" && report.get("strict_registry_closure").is_some() {
                        "package"
                    } else {
                        "name"
                    },
                )?
            };
            let version = field(row, "version")?;
            variants
                .entry((ecosystem, name))
                .or_default()
                .entry(i)
                .or_default()
                .insert(version);
            nodes.push(
                serde_json::json!({"id": id, "kind":"package", "ecosystem": ecosystem,
                "identity":name,"version":version, "native_package_evidence":row}),
            );
            edges.push(serde_json::json!({"from":format!("component:{i}"),"to":id,"kind":"resolved_closure_member"}));
        }
        if ecosystem == "cargo" && report.get("strict_registry_closure").is_some() {
            pending.push(serde_json::json!({"component_index":i,"ecosystem":"cargo","reason":"frozen lock verified; native edge normalization not implemented for this evidence schema"}));
        } else {
            dependency_edges::normalize(i, report, &mut edges, &mut pending, &mut inactive)?;
        }
    }
    let isolated_version_variants = variants
        .into_iter()
        .filter_map(|((ecosystem, identity), scopes)| {
            let distinct = scopes.values().flatten().collect::<BTreeSet<_>>();
            if scopes.len() < 2 || distinct.len() < 2 {
                return None;
            }
            Some(
                serde_json::json!({"ecosystem":ecosystem,"identity":identity,
            "component_versions":scopes,"policy":"separate_component_runtime_closures"}),
            )
        })
        .collect::<Vec<_>>();
    Ok(
        serde_json::json!({"schema_version":1,"nodes":nodes,"edges":edges,
        "isolated_version_variants":isolated_version_variants,"package_edges_normalized":pending.is_empty(),"unresolved_native_references":pending,"inactive_native_references":inactive,"component_scope_preserved":true}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn go_solver_target_is_bound_to_reviewed_runtime() {
        let version = "go version go1.24.4 linux/amd64";
        assert_eq!(select_go_target(version, None).unwrap(), "1.24");
        assert_eq!(select_go_target(version, Some("1.23")).unwrap(), "1.23");
        assert!(select_go_target(version, Some("1.27")).is_err());
        assert!(select_go_target(version, Some("1.024")).is_err());
        assert!(select_go_target("go version go1.24rc1 linux/amd64", None).is_err());
        assert!(select_go_target("unexpected", None).is_err());
    }

    #[test]
    fn closure_graph_keeps_five_ecosystems_and_conflicting_scopes_distinct() {
        let names = (0..6).map(|i| format!("c{i}")).collect::<Vec<_>>();
        let closures = ["cargo", "python", "npm", "go", "cpp", "cargo"]
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let row = if *e == "npm" {
                    json!({"path":"node_modules/demo","version":"1.0.0"})
                } else {
                    json!({"name":"demo","version":if i==5 {"2.0.0"} else {"1.0.0"}})
                };
                json!({"component_index":i,"resolution":{"ecosystem":e,"packages":[row]}})
            })
            .collect::<Vec<_>>();
        let graph = closure_graph(&names, &closures).unwrap();
        assert_eq!(graph["nodes"].as_array().unwrap().len(), 12);
        assert_eq!(graph["edges"].as_array().unwrap().len(), 11);
        assert_eq!(
            graph["isolated_version_variants"].as_array().unwrap().len(),
            1
        );
        assert_eq!(graph["isolated_version_variants"][0]["ecosystem"], "cargo");
        assert_eq!(graph["package_edges_normalized"], true);
        let mut invalid = closures.clone();
        invalid.push(closures[0].clone());
        assert!(closure_graph(&names, &invalid).is_err());
    }
    #[test]
    fn reviewed_fallback_is_bounded_and_does_not_retry_integrity_failures() {
        let request = PolyglotDependencyRequest {
            component_index: 0,
            ecosystem: "cargo".into(),
            requirements: BTreeMap::from([("demo".into(), "=1.0.0".into())]),
            cache: PathBuf::from("primary"),
            reviewed_local_cache: true,
        };
        let mut calls = 0;
        let (_,cache,recovered)=resolve_with_fallback(&request,Some(Path::new("alternate")), |_|{
            calls+=1;
            if calls==1 {Err(crate::VerifiedRustError::Dependency("native dependency resolution: metadata request failed: dependency resolution conflict: no matching package".into()))}
            else {Ok(json!({"requirements":request.requirements}))}
        }).unwrap();
        assert!(recovered);
        assert_eq!(cache, Path::new("alternate"));
        assert_eq!(calls, 2);
        let mut calls = 0;
        assert!(resolve_with_fallback(&request,Some(Path::new("alternate")), |_|{
            calls+=1; Err(crate::VerifiedRustError::Dependency("native dependency resolution: metadata request failed: dependency resolution refused: checksum mismatch".into()))
        }).is_err());
        assert_eq!(calls, 1);
    }
    #[test]
    fn normalizes_native_edges_without_guessing_conditional_or_ambiguous_targets() {
        let reports = [
            json!({"ecosystem":"cargo","packages":[{"name":"a","version":"1","dependencies":["b 2"]},{"name":"b","version":"1"},{"name":"b","version":"2"}]}),
            json!({"ecosystem":"python","packages":[{"name":"A","version":"1","requires":["B_pkg>=1","B_pkg; extra == 'test'"]},{"name":"b-pkg","version":"1"}]}),
            json!({"ecosystem":"npm","packages":[{"path":"node_modules/a","version":"1","requires":{"b":"^2"}},{"path":"node_modules/b","version":"1"},{"path":"node_modules/a/node_modules/b","version":"2"}]}),
            json!({"ecosystem":"go","packages":[{"name":"x/a","version":"v1"},{"name":"x/b","version":"v2"}],"evidence":{"graph":["x/a@v1 x/b@v1"]}}),
            json!({"ecosystem":"cpp","packages":[{"name":"a","version":"1","requires":[],"requires_private":["b >= 1"]},{"name":"b","version":"1"}]}),
        ];
        let names = (0..5).map(|i| format!("c{i}")).collect::<Vec<_>>();
        let closures = reports
            .iter()
            .enumerate()
            .map(|(i, r)| json!({"component_index":i,"resolution":r}))
            .collect::<Vec<_>>();
        let g = closure_graph(&names, &closures).unwrap();
        let edges = g["edges"].as_array().unwrap();
        for (i, target) in [2, 1, 2, 1, 1].into_iter().enumerate() {
            assert!(edges.iter().any(|e| e["from"] == format!("package:{i}:0")
                && e["to"] == format!("package:{i}:{target}")));
        }
        assert_eq!(
            g["unresolved_native_references"].as_array().unwrap().len(),
            1
        );
        assert_eq!(g["package_edges_normalized"], false);
    }
    #[test]
    fn dependency_lock_rejects_untrusted_wheel_paths_and_hashes() {
        let row = |wheel: &str, sha: String| json!({"packages":[{"name":"sample","version":"1.0.0","wheel":wheel,"sha256":sha}]});
        let (lock, wheels) =
            lock_python(&row("sample-1.0.0-py3-none-any.whl", "a".repeat(64))).unwrap();
        assert!(lock.contains("--hash=sha256:"));
        assert_eq!(wheels.len(), 1);
        for bad in [
            "../sample-1.0.0-py3-none-any.whl",
            "sample-1.0.0-cp311-cp311-win_amd64.whl",
        ] {
            assert!(lock_python(&row(bad, "a".repeat(64))).is_err());
        }
        assert!(lock_python(&row("sample-1.0.0-py3-none-any.whl", "bad".into())).is_err());
    }
    #[test]
    fn dependency_native_metadata_refuses_incomplete_closure() {
        let report = json!({"requirements":{"alpha":"= 1.0"},"packages":[
            {"name":"alpha","version":"1.0","requires":[],"requires_private":["missing >= 2.0"]}
        ]});
        assert!(pc_metadata(&report).is_err());
    }
    #[test]
    fn dependency_native_metadata_preserves_private_edges() {
        let report = json!({"requirements":{"alpha":">= 1.0"},"packages":[
            {"name":"alpha","version":"1.0","requires":[],"requires_private":["beta >= 2.0"]},
            {"name":"beta","version":"2.1","requires":[],"requires_private":[]}
        ]});
        let files = pc_metadata(&report).unwrap();
        assert_eq!(files["alpha.requires_private"], b"beta >= 2.0\n");
        assert_eq!(files["direct.txt"], b"alpha\n");
    }
}

#[cfg(test)]
#[path = "polyglot_dependency_live_tests.rs"]
mod live_tests;
