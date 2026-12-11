//! Read-only measurement of trusted, frozen local staging directories.
//! This is pre-execution evidence, not a claim that a process loaded these
//! bytes, that the dependency closure is sufficient, or that execution is approved.
use super::{ProcessAdapterReview, hex, read_contracts, valid_entrypoint, verify_capsule};
use crate::external_discovery::bounded_command_with_timeout;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const MAX_TOTAL: u64 = 64 * 1024 * 1024;
const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_MANIFEST: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_DEPTH: usize = 16;
const MAX_PATH: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PortableArtifactMeasurement {
    pub repository_url: String,
    pub commit_sha: String,
    pub manifest_sha256: String,
    pub implementation_sha256: String,
    pub runtime_image_id: String,
    pub dependency_staging_sha256: String,
    pub contracts_sha256: String,
    pub capsule_files: usize,
    pub dependency_files: usize,
}

#[derive(Debug, Serialize)]
struct MeasuredFile {
    bytes: u64,
    sha256: String,
}
type Inventory = BTreeMap<String, MeasuredFile>;

fn ordinary(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        !m.file_type().is_symlink() && m.file_attributes() & 0x400 == 0
    }
    #[cfg(not(windows))]
    {
        !m.file_type().is_symlink()
    }
}
fn root_path(path: &Path) -> Result<PathBuf, String> {
    let m = fs::symlink_metadata(path).map_err(|_| "staging root unavailable")?;
    if !ordinary(&m) || !m.is_dir() {
        return Err("unsafe staging root".into());
    }
    path.canonicalize()
        .map_err(|_| "staging root unavailable".into())
}
fn component(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.ends_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+@".contains(&b))
}
fn portable_path(path: &Path) -> Result<String, String> {
    let mut pieces = Vec::new();
    for part in path.components() {
        let std::path::Component::Normal(part) = part else {
            return Err("unsafe artifact path".into());
        };
        let s = part
            .to_str()
            .filter(|s| component(s))
            .ok_or("unsupported artifact path")?;
        pieces.push(s);
    }
    let result = pieces.join("/");
    if result.is_empty() || result.len() > MAX_PATH || pieces.len() > MAX_DEPTH {
        return Err("artifact path exceeds limit".into());
    }
    Ok(result)
}

fn hash_file(path: &Path, expected: u64, maximum: u64) -> Result<MeasuredFile, String> {
    if expected > maximum {
        return Err("artifact byte limit exceeded".into());
    }
    let mut file = File::open(path)
        .map_err(|_| "artifact unavailable")?
        .take(maximum + 1);
    let mut buffer = [0u8; 8192];
    let mut hash = Sha256::new();
    let mut count = 0u64;
    loop {
        let n = file.read(&mut buffer).map_err(|_| "artifact read failed")?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > maximum {
            return Err("artifact byte limit exceeded".into());
        }
        hash.update(&buffer[..n]);
    }
    if count != expected {
        return Err("artifact size changed during measurement".into());
    }
    Ok(MeasuredFile {
        bytes: count,
        sha256: format!("{:x}", hash.finalize()),
    })
}
#[derive(Default)]
struct Walk {
    files: Inventory,
    seen: BTreeSet<String>,
    entries: usize,
    bytes: u64,
}
impl Walk {
    fn visit(&mut self, root: &Path, dir: &Path, depth: usize) -> Result<(), String> {
        if depth >= MAX_DEPTH {
            return Err("artifact depth limit exceeded".into());
        }
        for item in fs::read_dir(dir).map_err(|_| "staging inventory unavailable")? {
            let path = item.map_err(|_| "staging entry unavailable")?.path();
            self.entries += 1;
            if self.entries > MAX_ENTRIES {
                return Err("artifact count limit exceeded".into());
            }
            let key = portable_path(
                path.strip_prefix(root)
                    .map_err(|_| "unsafe artifact path")?,
            )?;
            if !self.seen.insert(key.to_ascii_lowercase()) {
                return Err("ambiguous artifact path".into());
            }
            let m = fs::symlink_metadata(&path).map_err(|_| "staging entry unavailable")?;
            if !ordinary(&m) {
                return Err("linked or reparse artifact refused".into());
            }
            if m.is_dir() {
                self.visit(root, &path, depth + 1)?;
            } else if m.is_file() {
                let max = if key == "manifest.json" {
                    MAX_MANIFEST
                } else {
                    MAX_FILE
                };
                let max = max.min(MAX_TOTAL.saturating_sub(self.bytes));
                let entry = hash_file(&path, m.len(), max)?;
                self.bytes += entry.bytes;
                self.files.insert(key, entry);
            } else {
                return Err("nonregular staging artifact refused".into());
            }
        }
        Ok(())
    }
}
fn inventory(root: &Path) -> Result<Inventory, String> {
    let mut walk = Walk::default();
    walk.visit(root, root, 0)?;
    Ok(walk.files)
}
fn fingerprint<T: Serialize>(domain: &str, value: &T) -> Result<String, String> {
    let bytes = serde_json::to_vec(value).map_err(|_| "artifact fingerprint encoding failed")?;
    let mut hash = Sha256::new();
    hash.update(domain.as_bytes());
    hash.update(b"\0");
    hash.update(bytes);
    Ok(format!("{:x}", hash.finalize()))
}

/// Measure the reviewed capsule and all regular files in a separate frozen
/// dependency staging directory (explicit empty directory for no staged deps).
/// Roots and ancestors must be trusted and immutable during measurement and
/// use. No protection against concurrent host-side path replacement is claimed.
/// This function inspects an already-local image; never pulls or starts one.
pub fn measure_portable_artifacts(
    capsule: &Path,
    dependencies: &Path,
    contracts: &Path,
    review: &ProcessAdapterReview,
) -> Result<PortableArtifactMeasurement, String> {
    measure(capsule, dependencies, contracts, review, |id| {
        let mut cmd = Command::new("docker");
        cmd.args(["image", "inspect", "--format", "{{.Id}}", id]);
        bounded_command_with_timeout(
            &mut cmd,
            "portable runtime image inspection",
            Duration::from_secs(10),
        )
        .map(|s| s.trim().to_owned())
        .map_err(|_| "immutable runtime inspection failed".into())
    })
}
pub(super) fn measure(
    capsule: &Path,
    dependencies: &Path,
    contracts: &Path,
    r: &ProcessAdapterReview,
    inspect: impl FnOnce(&str) -> Result<String, String>,
) -> Result<PortableArtifactMeasurement, String> {
    if !hex(&r.manifest_sha256, 64)
        || !hex(&r.contracts_sha256, 64)
        || !hex(&r.commit_sha, 40)
        || !r
            .runtime_image_id
            .strip_prefix("sha256:")
            .is_some_and(|s| hex(s, 64))
    {
        return Err("review lacks exact artifact pins".into());
    }
    let capsule = root_path(capsule)?;
    let dependencies = root_path(dependencies)?;
    if capsule.starts_with(&dependencies) || dependencies.starts_with(&capsule) {
        return Err("staging roots overlap".into());
    }
    let files = inventory(&capsule)?;
    let manifest = files
        .get("manifest.json")
        .ok_or("capsule manifest missing")?;
    if manifest.sha256 != r.manifest_sha256 {
        return Err("reviewed manifest differs".into());
    }
    // The existing verifier runs only after bounded inventory and exact reviewed
    // manifest hash. The host must keep the staged roots frozen throughout.
    let verified = verify_capsule(&capsule).map_err(|_| "capsule verification failed")?;
    if verified.verification.manifest_sha256 != manifest.sha256
        || verified.manifest.source_repository_url.as_deref() != Some(r.repository_url.as_str())
        || verified.manifest.source_commit_sha.as_deref() != Some(r.commit_sha.as_str())
        || !valid_entrypoint(r, &verified.manifest)
    {
        return Err("reviewed source or entrypoint differs".into());
    }
    let mut expected = BTreeSet::from(["manifest.json".to_owned()]);
    for f in &verified.manifest.files {
        let key = portable_path(Path::new(&f.capsule_path))?;
        let actual = files.get(&key).ok_or("manifest artifact missing")?;
        if !expected.insert(key)
            || actual.bytes != f.size_bytes
            || !actual.sha256.eq_ignore_ascii_case(&f.sha256)
        {
            return Err("manifest artifact differs".into());
        }
    }
    if expected.len() != files.len() {
        return Err("unlisted capsule artifact refused".into());
    }
    let m = fs::symlink_metadata(contracts).map_err(|_| "contracts unavailable")?;
    if !ordinary(&m) || !m.is_file() {
        return Err("unsafe contracts file".into());
    }
    let (contracts_sha256, _) = read_contracts(contracts).map_err(|_| "contracts rejected")?;
    if contracts_sha256 != r.contracts_sha256 {
        return Err("reviewed contracts differ".into());
    }
    let deps = inventory(&dependencies)?;
    let entrypoint = portable_path(&r.entrypoint)?;
    let implementation_sha256 = fingerprint(
        "composer-portable-reviewed-implementation-v2",
        &(&files, &entrypoint, &r.source, &r.target, &contracts_sha256),
    )?;
    let dependency_staging_sha256 = fingerprint("composer-portable-dependency-staging-v1", &deps)?;
    let runtime_image_id = inspect(&r.runtime_image_id)?;
    if runtime_image_id != r.runtime_image_id {
        return Err("observed runtime differs".into());
    }
    Ok(PortableArtifactMeasurement {
        repository_url: r.repository_url.clone(),
        commit_sha: r.commit_sha.clone(),
        manifest_sha256: manifest.sha256.clone(),
        implementation_sha256,
        runtime_image_id,
        dependency_staging_sha256,
        contracts_sha256,
        capsule_files: files.len(),
        dependency_files: deps.len(),
    })
}
