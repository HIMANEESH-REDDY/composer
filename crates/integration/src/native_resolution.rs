//! Operator-admitted resolution-only bridge to the existing native resolver.
//! The embedded script cannot be replaced through a model-generated binding.
use crate::{VerifiedRustError, external_discovery::bounded_command_with_timeout};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path, process::Command, time::Duration};

fn refused(message: &str) -> VerifiedRustError {
    VerifiedRustError::Dependency(message.into())
}

pub fn resolve_native_dependencies(
    ecosystem: &str,
    requirements: &BTreeMap<String, String>,
    cache: &Path,
    reviewed_local_cache: bool,
) -> Result<serde_json::Value, VerifiedRustError> {
    resolve_native_dependencies_inner(
        ecosystem,
        requirements,
        cache,
        reviewed_local_cache,
        None,
        None,
    )
}
/// Bind the Go solver to the target runtime's admitted version, not the host default.
pub(crate) fn resolve_native_go_target(
    requirements: &BTreeMap<String, String>,
    cache: &Path,
    reviewed_local_cache: bool,
    target: &str,
) -> Result<serde_json::Value, VerifiedRustError> {
    resolve_native_dependencies_inner(
        "go",
        requirements,
        cache,
        reviewed_local_cache,
        None,
        Some(target),
    )
}

pub(crate) fn resolve_native_cargo_manifest(
    requirements: &BTreeMap<String, String>,
    cache: &Path,
    reviewed_local_cache: bool,
    manifest: &[u8],
) -> Result<serde_json::Value, VerifiedRustError> {
    if manifest.len() > 1024 * 1024 {
        return Err(refused("root manifest size exceeded"));
    }
    resolve_native_dependencies_inner(
        "cargo",
        requirements,
        cache,
        reviewed_local_cache,
        Some(manifest),
        None,
    )
}
fn resolve_native_dependencies_inner(
    ecosystem: &str,
    requirements: &BTreeMap<String, String>,
    cache: &Path,
    reviewed_local_cache: bool,
    manifest: Option<&[u8]>,
    go_target: Option<&str>,
) -> Result<serde_json::Value, VerifiedRustError> {
    if !reviewed_local_cache {
        return Err(refused(
            "native resolution requires explicit operator review",
        ));
    }
    if !matches!(
        ecosystem,
        "cargo" | "python" | "npm" | "go" | "cpp" | "conan" | "vcpkg"
    ) || requirements.is_empty()
        || requirements.len() > 64
        || requirements
            .iter()
            .any(|(k, v)| k.is_empty() || k.len() > 256 || v.len() > 128)
    {
        return Err(refused("unsupported native dependency request"));
    }
    let cache_root = std::env::var_os("COMPOSER_NATIVE_CACHE_ROOT")
        .ok_or_else(|| refused("operator must configure COMPOSER_NATIVE_CACHE_ROOT"))?;
    let cache_root = Path::new(&cache_root);
    if !cache_root.is_absolute() || !cache.is_absolute() {
        return Err(refused("native resolver cache paths must be absolute"));
    }
    let cache_root = cache_root.canonicalize()?;
    let cache = cache.canonicalize()?;
    if cache == cache_root || !cache.starts_with(&cache_root) || !cache.is_dir() {
        return Err(refused(
            "cache must be a reviewed child of the configured cache root",
        ));
    }
    let python = std::env::var_os("COMPOSER_NATIVE_PYTHON")
        .ok_or_else(|| refused("operator must configure COMPOSER_NATIVE_PYTHON"))?;
    let python = Path::new(&python);
    if !python.is_absolute() || !python.is_file() {
        return Err(refused(
            "configured Python must be an absolute executable path",
        ));
    }
    let work = std::env::temp_dir().join(format!("composer-native-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&work)?;
    let outcome = (|| {
        let script = work.join("resolver.py");
        let input = work.join("requirements.json");
        fs::write(
            &script,
            include_str!("../../../scripts/resolve-native-dependencies.py"),
        )?;
        fs::write(&input, serde_json::to_vec(requirements)?)?;
        let mut command = Command::new(python);
        command
            .current_dir(&work)
            .arg("-I")
            .arg(&script)
            .arg(ecosystem)
            .arg(&input)
            .arg("--cache")
            .arg(&cache)
            .arg("--reviewed-local-cache");
        if let Some(target) = go_target {
            command.env("COMPOSER_NATIVE_GO_TARGET", target);
        }
        if let Some(bytes) = manifest {
            let path = work.join("reviewed-Cargo.toml");
            fs::write(&path, bytes)?;
            fs::write(
                work.join("cargo_root_features.py"),
                include_str!("../../../scripts/cargo_root_features.py"),
            )?;
            command.arg("--cargo-root-manifest").arg(path);
        }
        let output = bounded_command_with_timeout(
            &mut command,
            "native dependency resolution",
            Duration::from_secs(180),
        )?;
        let report: serde_json::Value = serde_json::from_str(&output)?;
        if report.get("ecosystem").and_then(|v| v.as_str()) != Some(ecosystem)
            || report.get("resolution_only").and_then(|v| v.as_bool()) != Some(true)
            || report.get("behavior_verified").and_then(|v| v.as_bool()) != Some(false)
            || report.get("requirements") != Some(&serde_json::to_value(requirements)?)
        {
            return Err(refused(
                "native dependency report failed identity and assurance checks",
            ));
        }
        if let Some(bytes) = manifest {
            let expected = format!("{:x}", Sha256::digest(bytes));
            if report["evidence"]["cargo_root_manifest"]["runtime_manifest_sha256"].as_str()
                != Some(expected.as_str())
            {
                return Err(refused("native Cargo root manifest evidence mismatch"));
            }
        }
        let count = report
            .get("package_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if !(1..=4096).contains(&count)
            || report
                .get("packages")
                .and_then(|v| v.as_array())
                .map(|v| v.len() as u64)
                != Some(count)
        {
            return Err(refused("native package evidence count mismatch"));
        }
        Ok(report)
    })();
    let _ = fs::remove_dir_all(work);
    outcome
}

#[test]
fn native_resolution_refuses_unreviewed_cache_before_launch() {
    let req = BTreeMap::from([("demo".into(), "==1.0.0".into())]);
    assert!(resolve_native_dependencies("python", &req, Path::new("."), false).is_err());
}
