//! Invoke Composer's bundled, reviewed-cache provisioner from verified source
//! manifest bytes. The LLM supplies neither shell commands nor dependencies.
use crate::{VerifiedRustError, external_discovery::bounded_command_with_timeout, verify_capsule};
use serde_json::Value;
use std::{fs, path::Path, process::Command, time::Duration};

pub fn provision_verified_manifest(
    capsule: &Path,
    work: &Path,
    ecosystem: &str,
    cache: &Path,
    base: &str,
) -> Result<Value, VerifiedRustError> {
    let verified = verify_capsule(capsule)?;
    if !matches!(ecosystem, "python" | "npm") || !cache.is_dir() || !cache.is_absolute() {
        return Err(VerifiedRustError::Unsafe(
            "reviewed absolute cache required".into(),
        ));
    }
    let manifest = if ecosystem == "npm" {
        "package.json"
    } else if verified
        .manifest
        .files
        .iter()
        .any(|f| f.capsule_path.replace('\\', "/") == "context/manifests/setup.cfg")
    {
        "setup.cfg"
    } else if verified
        .manifest
        .files
        .iter()
        .any(|f| f.capsule_path.replace('\\', "/") == "context/manifests/pyproject.toml")
    {
        "pyproject.toml"
    } else if verified
        .manifest
        .files
        .iter()
        .any(|f| f.capsule_path.replace('\\', "/") == "context/manifests/setup.py")
        && !verified
            .manifest
            .files
            .iter()
            .any(|f| f.capsule_path.replace('\\', "/") == "context/manifests/requirements.txt")
    {
        "setup.py"
    } else {
        "requirements.txt"
    };
    let expected = verified
        .manifest
        .files
        .iter()
        .find(|f| {
            f.file_kind == "dependency_manifest"
                && f.capsule_path.replace('\\', "/") == format!("context/manifests/{manifest}")
        })
        .ok_or_else(|| {
            VerifiedRustError::Unsafe("verified static dependency manifest required".into())
        })?;
    fs::create_dir(work)?;
    for (name, content) in [
        (
            "provision-discovered-manifest.py",
            include_str!("../../../scripts/provision-discovered-manifest.py"),
        ),
        (
            "provision-library-runtime.py",
            include_str!("../../../scripts/provision-library-runtime.py"),
        ),
        (
            "resolve-native-dependencies.py",
            include_str!("../../../scripts/resolve-native-dependencies.py"),
        ),
    ] {
        fs::write(work.join(name), content)?;
    }
    let mut command = Command::new(if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    });
    command
        .arg("-I")
        .arg(work.join("provision-discovered-manifest.py"))
        .arg(ecosystem)
        .arg("--manifest-root")
        .arg(verified.root.join("context/manifests"))
        .arg("--cache")
        .arg(cache)
        .arg("--base-image-id")
        .arg(base)
        .arg("--reviewed-local-cache");
    let raw = bounded_command_with_timeout(
        &mut command,
        "verified manifest provisioning",
        Duration::from_secs(300),
    )?;
    let proof: Value = serde_json::from_str(&raw)?;
    let image = proof["runtime_image_id"].as_str().unwrap_or("");
    if proof["manifest"]["sha256"] != expected.sha256
        || proof["manifest"]["path"] != manifest
        || proof["ecosystem"] != ecosystem
        || proof["installation_exit_code"] != 0
        || proof["dependency_requirements_inferred_from_static_manifest"] != true
        || image.len() != 71
        || !image.starts_with("sha256:")
        || !image[7..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(VerifiedRustError::Unsafe(
            "invalid manifest provisioning evidence".into(),
        ));
    }
    Ok(proof)
}

#[cfg(test)]
mod tests {
    use super::*;
    use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
    use sha2::{Digest, Sha256};

    #[test]
    #[ignore = "requires pinned Python Docker image and exact standalone manifest bytes"]
    fn live_standalone_setup_manifest_provisioning() {
        let image = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let manifest = fs::read(std::env::var("COMPOSER_STATIC_SETUP_MANIFEST").unwrap()).unwrap();
        let root =
            std::env::temp_dir().join(format!("composer-setup-manifest-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _scratch = Scratch(root.clone());
        let cache = root.join("cache");
        fs::create_dir(&cache).unwrap();
        let capsule = |label: &str, bytes: &[u8]| {
            let source = root.join(label);
            fs::create_dir(&source).unwrap();
            fs::write(
                source.join("main.py"),
                "def sample(value):\n    return value\n",
            )
            .unwrap();
            fs::write(source.join("setup.py"), bytes).unwrap();
            fs::write(source.join("LICENSE-MIT"), "MIT License\n").unwrap();
            let graph = analyze_repository(&source).unwrap();
            let seed = graph.symbols.iter().find(|s| s.name == "sample").unwrap();
            let output = root.join(format!("{label}-capsule"));
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: label.into(),
                    description: "First-party manifest admission control".into(),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: output.clone(),
                },
            )
            .unwrap();
            output
        };
        let valid = capsule("valid", &manifest);
        let result =
            provision_verified_manifest(&valid, &root.join("valid-work"), "python", &cache, &image)
                .unwrap();
        assert_eq!(result["manifest"]["path"], "setup.py");
        assert_eq!(
            result["manifest"]["sha256"],
            format!("{:x}", Sha256::digest(&manifest))
        );
        assert_eq!(result["manifest_requirements"], serde_json::json!({}));
        assert_eq!(result["runtime_image_id"], image);
        assert_eq!(result["behavior_verified"], false);

        let invalid = capsule("dynamic", b"from setuptools import setup\nsetup(name='x', install_requires=load_requirements(), python_requires='>=3.6')\n");
        assert!(
            provision_verified_manifest(
                &invalid,
                &root.join("dynamic-work"),
                "python",
                &cache,
                &image
            )
            .is_err()
        );
        fs::write(valid.join("context/manifests/setup.py"), b"changed").unwrap();
        assert!(
            provision_verified_manifest(
                &valid,
                &root.join("tampered-work"),
                "python",
                &cache,
                &image
            )
            .is_err()
        );
        assert!(!root.join("tampered-work").exists());
    }
}
