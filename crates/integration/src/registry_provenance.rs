//! Bind a reviewed exact archive digest to the bytes Cargo will read.
//! No extraction or third-party code execution on the host.
use crate::VerifiedRustError;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
};

const MAX_ARCHIVE: u64 = 16 * 1024 * 1024;
// Bounds remain intentionally finite. The pinned Nushell 0.117.1 closure
// contains legitimate crates up to ~215 MiB unpacked, ~9.1 MiB per file and
// >2,000 files, so these limits admit that measured real-world case without
// removing archive-size, path, symlink or checksum protections.
const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_TOTAL: u64 = 256 * 1024 * 1024;
const MAX_FILES: usize = 4096;
pub(crate) const MAX_CLOSURE_PACKAGES: usize = 2048;
const MAX_CLOSURE_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_CLOSURE_EXPANDED_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_CLOSURE_FILES: usize = 250_000;
const MAX_CLOSURE_GIT_PACKAGES: usize = 128;

#[derive(Default)]
struct ClosureBudget {
    archive_bytes: u64,
    expanded_bytes: u64,
    files: usize,
}
impl ClosureBudget {
    fn charge(
        &mut self,
        archive: u64,
        expanded: u64,
        files: usize,
    ) -> Result<(), VerifiedRustError> {
        self.archive_bytes = self.archive_bytes.saturating_add(archive);
        self.expanded_bytes = self.expanded_bytes.saturating_add(expanded);
        self.files = self.files.saturating_add(files);
        if self.archive_bytes > MAX_CLOSURE_ARCHIVE_BYTES
            || self.expanded_bytes > MAX_CLOSURE_EXPANDED_BYTES
            || self.files > MAX_CLOSURE_FILES
        {
            return Err(refused(
                "aggregate registry closure resource limit exceeded",
            ));
        }
        Ok(())
    }
}
fn refused(message: &str) -> VerifiedRustError {
    VerifiedRustError::Unsafe(format!("registry provenance: {message}"))
}
pub(crate) fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn regular_bytes(path: &Path, limit: u64) -> Result<Vec<u8>, VerifiedRustError> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.file_type().is_symlink() || m.len() > limit {
        return Err(refused("nonregular or oversized file"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(refused("file exceeds byte limit"));
    }
    Ok(bytes)
}
fn inventory(
    root: &Path,
    at: &Path,
    found: &mut BTreeSet<PathBuf>,
    depth: usize,
) -> Result<(), VerifiedRustError> {
    if depth > 24 {
        return Err(refused("source tree nesting exceeds limit"));
    }
    let mut count = 0;
    for e in fs::read_dir(at)? {
        let e = e?;
        count += 1;
        if count > MAX_FILES {
            return Err(refused("source directory exceeds entry limit"));
        }
        let ty = e.file_type()?;
        if ty.is_symlink() {
            return Err(refused("symlink in extracted registry source"));
        }
        if ty.is_dir() {
            inventory(root, &e.path(), found, depth + 1)?;
        } else if ty.is_file() {
            let path = e
                .path()
                .strip_prefix(root)
                .map_err(|_| refused("source path escapes root"))?
                .to_path_buf();
            if path == Path::new(".cargo-ok") {
                continue;
            }
            found.insert(path);
            if found.len() > MAX_FILES {
                return Err(refused("too many source files"));
            }
        } else {
            return Err(refused("nonregular source tree entry"));
        }
    }
    Ok(())
}
fn compare_archive(
    bytes: &[u8],
    source: &Path,
    prefix: &str,
    budget: &mut ClosureBudget,
) -> Result<usize, VerifiedRustError> {
    budget.charge(bytes.len() as u64, 0, 0)?;
    let root = fs::symlink_metadata(source)?;
    if !root.is_dir() || root.file_type().is_symlink() {
        return Err(refused("invalid extracted source directory"));
    }
    let mut actual = BTreeSet::new();
    inventory(source, source, &mut actual, 0)?;
    let mut archive = tar::Archive::new(
        flate2::read::GzDecoder::new(Cursor::new(bytes)).take(MAX_TOTAL + 8 * 1024 * 1024),
    );
    let mut expected = BTreeSet::new();
    let mut total = 0u64;
    let mut count = 0usize;
    for entry in archive.entries()? {
        let mut entry = entry?;
        count += 1;
        if count > MAX_FILES {
            return Err(refused("too many archive entries"));
        }
        let path = entry.path()?.into_owned();
        let mut components = path.components();
        if components.next() != Some(Component::Normal(prefix.as_ref())) {
            return Err(refused("unexpected archive package root"));
        }
        let mut relative = PathBuf::new();
        for part in components {
            match part {
                Component::Normal(n) => relative.push(n),
                _ => return Err(refused("invalid archive path")),
            }
        }
        if entry.header().entry_type().is_dir() {
            continue;
        }
        if !entry.header().entry_type().is_file()
            || relative.as_os_str().is_empty()
            || relative == Path::new(".cargo-ok")
            || entry.size() > MAX_FILE
            || !expected.insert(relative.clone())
        {
            return Err(refused("unsupported, duplicate or oversized archive entry"));
        }
        budget.charge(0, entry.size(), 1)?;
        total = total.saturating_add(entry.size());
        if total > MAX_TOTAL {
            return Err(refused("archive exceeds total uncompressed limit"));
        }
        if !actual.contains(&relative) {
            return Err(refused("archive file absent from extracted source"));
        }
        let mut raw = Vec::new();
        entry.read_to_end(&mut raw)?;
        if regular_bytes(&source.join(&relative), MAX_FILE)? != raw {
            return Err(refused("extracted source differs from pinned archive"));
        }
    }
    if expected != actual || !expected.contains(Path::new("Cargo.toml")) || expected.is_empty() {
        return Err(refused(
            "extracted source file inventory differs from pinned archive",
        ));
    }
    Ok(expected.len())
}
pub(crate) fn verify_archive(
    registry: &Path,
    package: &str,
    version: &str,
    digest: &str,
) -> Result<usize, VerifiedRustError> {
    verify_archive_bounded(
        registry,
        package,
        version,
        digest,
        &mut ClosureBudget::default(),
    )
}

fn verify_archive_bounded(
    registry: &Path,
    package: &str,
    version: &str,
    digest: &str,
    budget: &mut ClosureBudget,
) -> Result<usize, VerifiedRustError> {
    if !valid_digest(digest) {
        return Err(refused("invalid independently reviewed SHA-256"));
    }
    let prefix = format!("{package}-{version}");
    let cache = registry.join("cache");
    let mut matches = Vec::new();
    for e in fs::read_dir(cache)? {
        let e = e?;
        if e.file_type()?.is_dir()
            && e.file_name()
                .to_string_lossy()
                .starts_with("index.crates.io-")
        {
            let archive = e.path().join(format!("{prefix}.crate"));
            if archive.exists() {
                matches.push((
                    archive,
                    registry.join("src").join(e.file_name()).join(&prefix),
                ));
            }
        }
    }
    if matches.len() != 1 {
        return Err(refused("exactly one cached archive is required"));
    }
    let (archive, source) = matches.pop().unwrap();
    let bytes = regular_bytes(&archive, MAX_ARCHIVE)?;
    if format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err(refused(
            "archive SHA-256 differs from independent review pin",
        ));
    }
    compare_archive(&bytes, &source, &prefix, budget)
}

/// Identify a single explicit, unambiguous reviewed replacement for an
/// unapproved registry version. This is resolution guidance only: the complete
/// lockfile and archive verification must still succeed before any build.
pub(crate) fn reviewed_resolution_retry(
    lock: &Path,
    pins: &std::collections::BTreeMap<String, String>,
) -> Result<Option<(String, String)>, VerifiedRustError> {
    let bytes = regular_bytes(lock, 4 * 1024 * 1024)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| refused("invalid lockfile UTF-8"))?;
    let parsed: toml::Value =
        toml::from_str(text).map_err(|e| VerifiedRustError::Toml(e.to_string()))?;
    let rows = parsed
        .get("package")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| refused("missing lock package list"))?;
    if rows.is_empty() || rows.len() > MAX_CLOSURE_PACKAGES {
        return Err(refused("lock package count outside strict bounds"));
    }
    for row in rows {
        if row.get("source").and_then(toml::Value::as_str)
            != Some("registry+https://github.com/rust-lang/crates.io-index")
        {
            continue;
        }
        let name = row
            .get("name")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| refused("missing package name"))?;
        let version = row
            .get("version")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| refused("missing version"))?;
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !semver::Version::parse(version).is_ok_and(|v| v.to_string() == version)
        {
            return Err(refused("invalid registry package identity"));
        }
        let key = format!("{name}@{version}");
        if pins.contains_key(&key) {
            continue;
        }
        let prefix = format!("{name}@");
        let alternatives = pins
            .iter()
            .filter_map(|(k, digest)| {
                let candidate = k.strip_prefix(&prefix)?;
                (valid_digest(digest)
                    && semver::Version::parse(candidate).is_ok_and(|v| v.to_string() == candidate))
                .then_some(candidate)
            })
            .collect::<Vec<_>>();
        if alternatives.len() != 1 {
            return Err(refused(&format!(
                "unapproved resolved dependency {key}; no unique reviewed replacement"
            )));
        }
        return Ok(Some((key, alternatives[0].to_owned())));
    }
    Ok(None)
}

#[test]
fn reviewed_resolution_retry_never_invents_an_approval() {
    let lock =
        std::env::temp_dir().join(format!("composer-approval-{}.lock", uuid::Uuid::new_v4()));
    fs::write(&lock, "[[package]]\nname='example'\nversion='1.0.2'\nsource='registry+https://github.com/rust-lang/crates.io-index'\n").unwrap();
    let mut pins = std::collections::BTreeMap::new();
    assert!(reviewed_resolution_retry(&lock, &pins).is_err());
    pins.insert("example@1.0.1".into(), "a".repeat(64));
    assert_eq!(
        reviewed_resolution_retry(&lock, &pins).unwrap(),
        Some(("example@1.0.2".into(), "1.0.1".into()))
    );
    pins.insert("example@1.0.0".into(), "b".repeat(64));
    assert!(reviewed_resolution_retry(&lock, &pins).is_err());
    pins.insert("example@1.0.2".into(), "c".repeat(64));
    assert!(reviewed_resolution_retry(&lock, &pins).unwrap().is_none());
    fs::remove_file(lock).unwrap();
}

/// Check every nonlocal lockfile package, including optional/dev dependencies.
/// Refuse alternate registries, Git dependencies, path dependencies and missing
/// pins; this strict mode currently supports one standalone root package.
pub(crate) fn verify_lock_closure(
    lock: &Path,
    registry: &Path,
    local_names: &BTreeSet<String>,
    pins: &std::collections::BTreeMap<String, String>,
    git: Option<(
        &Path,
        &std::collections::BTreeMap<String, String>,
        &serde_json::Value,
    )>,
) -> Result<serde_json::Value, VerifiedRustError> {
    let text = String::from_utf8(regular_bytes(lock, 4 * 1024 * 1024)?)
        .map_err(|_| refused("invalid lockfile UTF-8"))?;
    let parsed_lock: toml::Value =
        toml::from_str(&text).map_err(|e| VerifiedRustError::Toml(e.to_string()))?;
    let packages = parsed_lock
        .get("package")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| refused("missing lock package list"))?;
    if packages.is_empty() || packages.len() > MAX_CLOSURE_PACKAGES {
        return Err(refused("lock package count outside strict bounds"));
    }
    let mut local = BTreeSet::new();
    let mut rows = Vec::new();
    let mut git_rows = Vec::new();
    let mut seen = BTreeSet::new();
    let mut registry_checks = Vec::new();
    let mut git_checks = Vec::new();
    for p in packages {
        let name = p
            .get("name")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| refused("missing package name"))?;
        let version = p
            .get("version")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| refused("missing version"))?;
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || semver::Version::parse(version)
                .ok()
                .is_none_or(|v| v.to_string() != version)
            || !seen.insert(format!("{name}@{version}"))
        {
            return Err(refused("invalid or duplicate lock package identity"));
        }
        match p.get("source").and_then(toml::Value::as_str) {
            None if local_names.contains(name) => {
                local.insert(name.to_owned());
            }
            Some("registry+https://github.com/rust-lang/crates.io-index") => {
                let key = format!("{name}@{version}");
                let approved = pins
                    .get(&key)
                    .ok_or_else(|| refused(&format!("unapproved resolved dependency {key}")))?;
                // Parse once, including legacy Cargo.lock V1 metadata checksums.
                // Validate every identity and pin before reading any cached archive.
                let legacy_key = format!(
                    "checksum {name} {version} (registry+https://github.com/rust-lang/crates.io-index)"
                );
                let checksum = p.get("checksum").and_then(toml::Value::as_str).or_else(|| {
                    parsed_lock
                        .get("metadata")
                        .and_then(toml::Value::as_table)
                        .and_then(|t| t.get(&legacy_key))
                        .and_then(toml::Value::as_str)
                });
                if !valid_digest(approved) || checksum != Some(approved.as_str()) {
                    return Err(refused(&format!(
                        "resolved dependency checksum differs: {key}"
                    )));
                }
                registry_checks.push((name, version, approved));
            }
            Some(source) if source.starts_with("git+") && git.is_some() => {
                let (_, pins, _) = git.unwrap();
                let tree = pins
                    .get(source)
                    .ok_or_else(|| refused("unapproved Git dependency source"))?;
                if git_checks.len() >= MAX_CLOSURE_GIT_PACKAGES {
                    return Err(refused("aggregate Git package verification limit exceeded"));
                }
                git_checks.push((source, name, version, tree));
            }
            _ => {
                return Err(refused(
                    "non-registry or additional local dependency in strict closure",
                ));
            }
        }
    }
    if &local != local_names || registry_checks.is_empty() {
        return Err(refused(
            "strict closure requires every declared local package and registry dependencies",
        ));
    }
    let mut budget = ClosureBudget::default();
    for (name, version, approved) in registry_checks {
        let files = verify_archive_bounded(registry, name, version, approved, &mut budget)?;
        rows.push(serde_json::json!({"package":name,"version":version,"sha256":approved,"matched_files":files}));
    }
    if let Some((cache, _, meta)) = git {
        for (source, name, version, tree) in git_checks {
            git_rows.push(crate::strict_git::verify_git_package(
                source, name, version, tree, cache, meta,
            )?);
        }
    }
    Ok(
        serde_json::json!({"registry_packages":rows,"git_packages":git_rows,"local_roots":local.len(),"local_packages":local,"lock_package_count":packages.len()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, io::Write};
    #[test]
    fn strict_closure_rejects_unapproved_registry_and_non_registry_sources() {
        let root =
            std::env::temp_dir().join(format!("composer-lock-closure-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let lock = root.join("Cargo.lock");
        let pins = std::collections::BTreeMap::new();
        for source in [
            "registry+https://github.com/rust-lang/crates.io-index",
            "git+https://github.com/example/other",
        ] {
            fs::write(&lock,format!("version = 4\n[[package]]\nname='target'\nversion='1.0.0'\n[[package]]\nname='other'\nversion='1.0.0'\nsource='{source}'\nchecksum='{}'\n","a".repeat(64))).unwrap();
            let error = verify_lock_closure(
                &lock,
                &root,
                &BTreeSet::from(["target".to_owned()]),
                &pins,
                None,
            )
            .unwrap_err()
            .to_string();
            assert!(
                error.contains(if source.starts_with("registry+") {
                    "unapproved resolved dependency other@1.0.0"
                } else {
                    "non-registry"
                }),
                "{error}"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn large_closure_verifies_all_archives_and_refuses_missing_or_tampered_pins() {
        let root =
            std::env::temp_dir().join(format!("composer-large-closure-{}", uuid::Uuid::new_v4()));
        let cache = root.join("cache/index.crates.io-test");
        fs::create_dir_all(&cache).unwrap();
        let mut pins = std::collections::BTreeMap::new();
        let mut lock = String::from("version = 4\n[[package]]\nname='target'\nversion='1.0.0'\n");
        for i in 0..160 {
            let name = format!("fixture{i:03}");
            let prefix = format!("{name}-1.0.0");
            let source = root.join("src/index.crates.io-test").join(&prefix);
            fs::create_dir_all(&source).unwrap();
            let manifest = format!("[package]\nname='{name}'\nversion='1.0.0'\n");
            fs::write(source.join("Cargo.toml"), &manifest).unwrap();
            let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
                Vec::new(),
                flate2::Compression::default(),
            ));
            let mut header = tar::Header::new_gnu();
            header.set_size(manifest.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            archive
                .append_data(
                    &mut header,
                    format!("{prefix}/Cargo.toml"),
                    manifest.as_bytes(),
                )
                .unwrap();
            let bytes = archive.into_inner().unwrap().finish().unwrap();
            fs::write(cache.join(format!("{prefix}.crate")), &bytes).unwrap();
            let hash = format!("{:x}", Sha256::digest(&bytes));
            pins.insert(format!("{name}@1.0.0"), hash.clone());
            lock.push_str(&format!("[[package]]\nname='{name}'\nversion='1.0.0'\nsource='registry+https://github.com/rust-lang/crates.io-index'\nchecksum='{hash}'\n"));
        }
        let path = root.join("Cargo.lock");
        fs::write(&path, &lock).unwrap();
        let local = BTreeSet::from(["target".into()]);
        let report = verify_lock_closure(&path, &root, &local, &pins, None).unwrap();
        assert_eq!(report["lock_package_count"], 161);
        assert_eq!(report["registry_packages"].as_array().unwrap().len(), 160);
        let last = pins.remove("fixture159@1.0.0").unwrap();
        assert!(
            verify_lock_closure(&path, &root, &local, &pins, None)
                .unwrap_err()
                .to_string()
                .contains("unapproved resolved dependency fixture159")
        );
        pins.insert("fixture159@1.0.0".into(), "0".repeat(64));
        assert!(
            verify_lock_closure(&path, &root, &local, &pins, None)
                .unwrap_err()
                .to_string()
                .contains("checksum differs")
        );
        pins.insert("fixture159@1.0.0".into(), last);
        fs::write(
            root.join("src/index.crates.io-test/fixture159-1.0.0/Cargo.toml"),
            "changed",
        )
        .unwrap();
        assert!(
            verify_lock_closure(&path, &root, &local, &pins, None)
                .unwrap_err()
                .to_string()
                .contains("extracted source differs")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn aggregate_budget_is_fail_closed() {
        let mut b = ClosureBudget::default();
        assert!(
            b.charge(
                MAX_CLOSURE_ARCHIVE_BYTES,
                MAX_CLOSURE_EXPANDED_BYTES,
                MAX_CLOSURE_FILES
            )
            .is_ok()
        );
        assert!(b.charge(0, 0, 1).is_err());
        assert!(
            ClosureBudget::default()
                .charge(MAX_CLOSURE_ARCHIVE_BYTES + 1, 0, 0)
                .is_err()
        );
        assert!(
            ClosureBudget::default()
                .charge(0, MAX_CLOSURE_EXPANDED_BYTES + 1, 0)
                .is_err()
        );
    }

    #[test]
    fn archive_pin_and_extracted_source_are_both_enforced() {
        let root =
            std::env::temp_dir().join(format!("composer-provenance-{}", uuid::Uuid::new_v4()));
        let src = root.join("src/index.crates.io-test/example-1.0.0");
        let cache = root.join("cache/index.crates.io-test");
        fs::create_dir_all(src.join("src")).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let files = [
            ("Cargo.toml", b"[package]\nname='example'\n".as_slice()),
            ("src/lib.rs", b"pub fn one()->u8{1}".as_slice()),
        ];
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::default(),
        ));
        for (path, bytes) in files {
            fs::write(src.join(path), bytes).unwrap();
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, format!("example-1.0.0/{path}"), bytes)
                .unwrap();
        }
        let bytes = builder.into_inner().unwrap().finish().unwrap();
        fs::write(cache.join("example-1.0.0.crate"), &bytes).unwrap();
        let hash = format!("{:x}", Sha256::digest(&bytes));
        assert_eq!(verify_archive(&root, "example", "1.0.0", &hash).unwrap(), 2);
        assert!(verify_archive(&root, "example", "1.0.0", &"0".repeat(64)).is_err());
        fs::write(src.join("src/lib.rs"), b"changed").unwrap();
        assert!(verify_archive(&root, "example", "1.0.0", &hash).is_err());
        fs::write(src.join("src/lib.rs"), files[1].1).unwrap();
        fs::File::create(src.join("extra.rs"))
            .unwrap()
            .write_all(b"unexpected")
            .unwrap();
        assert!(verify_archive(&root, "example", "1.0.0", &hash).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "requires pinned Tokio checkout, lockfile and populated Cargo registry"]
    fn pinned_tokio_full_lock_closure() {
        let lock =
            PathBuf::from(std::env::var_os("COMPOSER_TOKIO_LOCK").expect("COMPOSER_TOKIO_LOCK"));
        let registry = PathBuf::from(
            std::env::var_os("COMPOSER_TOKIO_REGISTRY").expect("COMPOSER_TOKIO_REGISTRY"),
        );
        let pins_path =
            PathBuf::from(std::env::var_os("COMPOSER_TOKIO_PINS").expect("COMPOSER_TOKIO_PINS"));
        let locals_path = PathBuf::from(
            std::env::var_os("COMPOSER_TOKIO_LOCALS").expect("COMPOSER_TOKIO_LOCALS"),
        );
        let expected: usize = std::env::var("COMPOSER_TOKIO_EXPECTED_PACKAGES")
            .expect("COMPOSER_TOKIO_EXPECTED_PACKAGES")
            .parse()
            .expect("valid package count");

        let pins: BTreeMap<String, String> =
            serde_json::from_slice(&fs::read(pins_path).unwrap()).unwrap();
        let locals: BTreeSet<String> =
            serde_json::from_slice::<Vec<String>>(&fs::read(locals_path).unwrap())
                .unwrap()
                .into_iter()
                .collect();

        let evidence = verify_lock_closure(&lock, &registry, &locals, &pins, None).unwrap();
        let registry_packages = evidence["registry_packages"].as_array().unwrap();
        let git_packages = evidence["git_packages"].as_array().unwrap();

        assert_eq!(
            evidence["lock_package_count"].as_u64(),
            Some(expected as u64)
        );
        assert_eq!(evidence["local_roots"].as_u64(), Some(locals.len() as u64));
        assert_eq!(
            registry_packages.len() + git_packages.len() + locals.len(),
            expected
        );
        assert!(
            registry_packages.len() > 128,
            "Tokio must exercise the expanded strict-closure bound"
        );
        assert!(
            git_packages.is_empty(),
            "this pinned Tokio closure unexpectedly gained a Git dependency"
        );

        if let Some(path) = std::env::var_os("COMPOSER_TOKIO_EVIDENCE") {
            fs::write(path, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
        }
        println!(
            "TOKIO_PROVENANCE_EVIDENCE {}",
            serde_json::to_string(&evidence).unwrap()
        );
    }
    #[test]
    #[ignore = "requires pinned Nushell checkout and populated Cargo registry/Git caches"]
    fn pinned_nushell_full_lock_closure() {
        let lock = PathBuf::from(
            std::env::var_os("COMPOSER_NUSHELL_LOCK").expect("COMPOSER_NUSHELL_LOCK"),
        );
        let registry = PathBuf::from(
            std::env::var_os("COMPOSER_NUSHELL_REGISTRY").expect("COMPOSER_NUSHELL_REGISTRY"),
        );
        let git_cache = PathBuf::from(
            std::env::var_os("COMPOSER_NUSHELL_GIT_CACHE").expect("COMPOSER_NUSHELL_GIT_CACHE"),
        );
        let pins: BTreeMap<String, String> = serde_json::from_slice(
            &fs::read(std::env::var_os("COMPOSER_NUSHELL_PINS").expect("COMPOSER_NUSHELL_PINS"))
                .unwrap(),
        )
        .unwrap();
        let locals: BTreeSet<String> = serde_json::from_slice::<Vec<String>>(
            &fs::read(
                std::env::var_os("COMPOSER_NUSHELL_LOCALS").expect("COMPOSER_NUSHELL_LOCALS"),
            )
            .unwrap(),
        )
        .unwrap()
        .into_iter()
        .collect();
        let git_pins: BTreeMap<String, String> = serde_json::from_slice(
            &fs::read(
                std::env::var_os("COMPOSER_NUSHELL_GIT_PINS").expect("COMPOSER_NUSHELL_GIT_PINS"),
            )
            .unwrap(),
        )
        .unwrap();
        let metadata: serde_json::Value = serde_json::from_slice(
            &fs::read(
                std::env::var_os("COMPOSER_NUSHELL_METADATA").expect("COMPOSER_NUSHELL_METADATA"),
            )
            .unwrap(),
        )
        .unwrap();

        let evidence = verify_lock_closure(
            &lock,
            &registry,
            &locals,
            &pins,
            Some((&git_cache, &git_pins, &metadata)),
        )
        .unwrap();
        let registry_packages = evidence["registry_packages"].as_array().unwrap();
        let git_packages = evidence["git_packages"].as_array().unwrap();
        assert_eq!(evidence["lock_package_count"].as_u64(), Some(1011));
        assert_eq!(evidence["local_roots"].as_u64(), Some(46));
        assert_eq!(registry_packages.len(), 964);
        assert_eq!(git_packages.len(), 1);
        assert_eq!(
            git_packages[0]["commit"].as_str(),
            Some("5004447cbc728b4de325e89aca298a5e528ec54d")
        );
        assert_eq!(
            git_packages[0]["reviewed_tree"].as_str(),
            Some("3e2e9362f840fd4ade44c0103e6b5fc493a96925")
        );
        assert_eq!(git_packages[0]["matched_files"].as_u64(), Some(125));
        assert_eq!(
            git_packages[0]["mutable_manifest_selector"].as_bool(),
            Some(true)
        );
        if let Some(path) = std::env::var_os("COMPOSER_NUSHELL_EVIDENCE") {
            fs::write(path, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
        }
        println!(
            "NUSHELL_PROVENANCE_EVIDENCE {}",
            serde_json::to_string(&evidence).unwrap()
        );
    }
}
