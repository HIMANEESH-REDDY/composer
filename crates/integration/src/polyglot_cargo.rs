//! Frozen, operator-reviewed Cargo closure for a standalone Rust capsule.
//! Reuses strict lock provenance; rebuilds vendor contents from pinned archives.
use super::{MAX_FILE, MAX_TOTAL, PolyglotDependencyRequest, atom, digest, invalid, regular};
use crate::{PolyglotError, registry_provenance::verify_lock_closure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Review {
    manifest_sha256: String,
    lock_sha256: String,
    archive_sha256: BTreeMap<String, String>,
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn directory(path: &Path) -> Result<(), PolyglotError> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err(invalid("unsafe Cargo directory"));
    }
    Ok(())
}
fn safe_cache(request: &PolyglotDependencyRequest) -> Result<PathBuf, PolyglotError> {
    let root = std::env::var_os("COMPOSER_NATIVE_CACHE_ROOT")
        .ok_or_else(|| invalid("reviewed cache root required"))?;
    let root = PathBuf::from(root);
    if !root.is_absolute() || !request.cache.is_absolute() || !request.reviewed_local_cache {
        return Err(invalid("absolute reviewed Cargo cache required"));
    }
    directory(&request.cache)?;
    let root = root.canonicalize()?;
    let cache = request.cache.canonicalize()?;
    if cache == root || !cache.starts_with(&root) {
        return Err(invalid("Cargo cache outside reviewed root"));
    }
    Ok(cache)
}
fn manifest_identity(
    bytes: &[u8],
    req: &BTreeMap<String, String>,
) -> Result<String, PolyglotError> {
    let t: toml::Value = toml::from_str(
        std::str::from_utf8(bytes).map_err(|_| invalid("invalid Cargo manifest UTF-8"))?,
    )
    .map_err(|_| invalid("invalid Cargo manifest"))?;
    let table = t
        .as_table()
        .ok_or_else(|| invalid("Cargo manifest table required"))?;
    if table
        .keys()
        .any(|k| !matches!(k.as_str(), "package" | "dependencies" | "features"))
    {
        return Err(invalid(
            "only standalone Cargo package with registry dependencies supported",
        ));
    }
    let name = t
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
        .filter(|n| atom(n))
        .ok_or_else(|| invalid("invalid Cargo root package"))?;
    let deps = t
        .get("dependencies")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| invalid("missing Cargo dependencies"))?;
    if req.is_empty()
        || req.len() != deps.len()
        || req.len() > 16
        || deps.iter().any(|(n, v)| {
            !atom(n)
                || v.as_str() != req.get(n).map(String::as_str)
                || !v.as_str().is_some_and(|v| {
                    v.strip_prefix('=')
                        .is_some_and(|v| semver::Version::parse(v).is_ok())
                })
        })
    {
        return Err(invalid(
            "Cargo direct manifest dependencies must match exact reviewed requirements",
        ));
    }
    Ok(name.into())
}
fn find_archive(registry: &Path, prefix: &str, pin: &str) -> Result<Vec<u8>, PolyglotError> {
    let cache = registry.join("cache");
    directory(&cache)?;
    let mut found = None;
    for e in fs::read_dir(cache)? {
        let e = e?;
        if !e.file_type()?.is_dir()
            || !e
                .file_name()
                .to_string_lossy()
                .starts_with("index.crates.io-")
        {
            continue;
        }
        let p = e.path().join(format!("{prefix}.crate"));
        if !p.exists() {
            continue;
        }
        let bytes = regular(&p, MAX_FILE)?;
        if found.is_some() || sha(&bytes) != pin {
            return Err(invalid("ambiguous or changed Cargo archive"));
        }
        found = Some(bytes);
    }
    found.ok_or_else(|| invalid("reviewed Cargo archive missing"))
}
fn package_files(
    bytes: &[u8],
    prefix: &str,
    total: &mut u64,
) -> Result<BTreeMap<String, Vec<u8>>, PolyglotError> {
    let mut archive = tar::Archive::new(
        flate2::read::GzDecoder::new(Cursor::new(bytes)).take(MAX_TOTAL + 8 * 1024 * 1024),
    );
    let mut files = BTreeMap::new();
    let mut names = BTreeSet::new();
    for (i, e) in archive.entries()?.enumerate() {
        let mut e = e?;
        let path = e.path()?.into_owned();
        let mut parts = path.components();
        if i >= 4096 || parts.next() != Some(Component::Normal(prefix.as_ref())) {
            return Err(invalid("invalid Cargo archive prefix or entry bound"));
        }
        let mut relative = Vec::new();
        for part in parts {
            let Component::Normal(p) = part else {
                return Err(invalid("unsafe Cargo archive path"));
            };
            let p = p
                .to_str()
                .ok_or_else(|| invalid("invalid Cargo archive filename"))?;
            if p.contains(['\\', ':']) || p == "." || p == ".." {
                return Err(invalid("unsafe Cargo archive path"));
            }
            relative.push(p);
        }
        if e.header().entry_type().is_dir() {
            continue;
        }
        let rel = relative.join("/");
        if relative.is_empty()
            || relative.len() > 24
            || rel == ".cargo-checksum.json"
            || rel == ".cargo-ok"
            || !e.header().entry_type().is_file()
            || e.size() > MAX_FILE
            || !names.insert(rel.to_ascii_lowercase())
        {
            return Err(invalid("unsupported Cargo archive member"));
        }
        *total = total.saturating_add(e.size());
        if *total > MAX_TOTAL {
            return Err(invalid("Cargo closure expanded size exceeds limit"));
        }
        let mut data = Vec::new();
        e.read_to_end(&mut data)?;
        files.insert(rel, data);
    }
    if !files.contains_key("Cargo.toml") {
        return Err(invalid("Cargo archive lacks manifest"));
    }
    Ok(files)
}
fn checksum(files: &BTreeMap<String, Vec<u8>>, pin: &str) -> Result<Vec<u8>, PolyglotError> {
    let hashes = files
        .iter()
        .map(|(path, data)| (path.clone(), sha(data)))
        .collect::<BTreeMap<_, _>>();
    Ok(serde_json::to_vec(&json!({"files":hashes,"package":pin}))?)
}
fn walk(
    root: &Path,
    at: &Path,
    paths: &mut BTreeSet<String>,
    depth: usize,
) -> Result<(), PolyglotError> {
    if depth > 24 || paths.len() > 4097 {
        return Err(invalid("Cargo vendor inventory bound"));
    }
    directory(at)?;
    for e in fs::read_dir(at)? {
        let e = e?;
        let ty = e.file_type()?;
        if ty.is_dir() {
            walk(root, &e.path(), paths, depth + 1)?;
        } else if ty.is_file() {
            let p = e
                .path()
                .strip_prefix(root)
                .map_err(|_| invalid("vendor path escape"))?
                .to_string_lossy()
                .replace('\\', "/");
            paths.insert(p);
            if paths.len() > 4097 {
                return Err(invalid("Cargo vendor inventory bound"));
            }
        } else {
            return Err(invalid("nonregular Cargo vendor entry"));
        }
    }
    Ok(())
}
pub(super) fn prepare(
    request: &PolyglotDependencyRequest,
    root: &Path,
    runtime: &Path,
) -> Result<Value, PolyglotError> {
    let cache = safe_cache(request)?;
    let review: Review =
        serde_json::from_slice(&regular(&cache.join("review.json"), 1024 * 1024)?)?;
    let lock = regular(&cache.join("Cargo.lock"), 1024 * 1024)?;
    let manifest = regular(&runtime.join("Cargo.toml"), 1024 * 1024)?;
    let local = manifest_identity(&manifest, &request.requirements)?;
    if runtime.join(".cargo").exists()
        || !digest(&review.manifest_sha256)
        || !digest(&review.lock_sha256)
        || sha(&manifest) != review.manifest_sha256
        || sha(&lock) != review.lock_sha256
        || review.archive_sha256.is_empty()
        || review.archive_sha256.len() > 32
    {
        return Err(invalid("Cargo reviewed manifest or lock mismatch"));
    }
    if runtime.join("Cargo.lock").exists()
        && regular(&runtime.join("Cargo.lock"), 1024 * 1024)? != lock
    {
        return Err(invalid("capsule Cargo lock differs from review"));
    }
    let registry = cache.join("registry");
    directory(&registry)?;
    fs::create_dir(root)?;
    fs::write(root.join("Cargo.lock"), &lock)?;
    let closure = verify_lock_closure(
        &root.join("Cargo.lock"),
        &registry,
        &BTreeSet::from([local]),
        &review.archive_sha256,
        None,
    )
    .map_err(|e| invalid(&format!("Cargo provenance refused: {e}")))?;
    let rows = closure["registry_packages"]
        .as_array()
        .ok_or_else(|| invalid("missing Cargo closure"))?;
    if rows.len() != review.archive_sha256.len() {
        return Err(invalid("reviewed pins must match exact lock closure"));
    }
    for (name, version) in &request.requirements {
        if !rows
            .iter()
            .any(|r| r["package"] == *name && r["version"].as_str() == version.strip_prefix('='))
        {
            return Err(invalid(
                "requested direct Cargo package absent from closure",
            ));
        }
    }
    fs::create_dir(root.join("archives"))?;
    fs::create_dir(root.join("vendor"))?;
    let mut total = 0;
    let mut archived = 0u64;
    for row in rows {
        let n = super::field(row, "package")?;
        let v = super::field(row, "version")?;
        let pin = super::field(row, "sha256")?;
        let prefix = format!("{n}-{v}");
        let bytes = find_archive(&registry, &prefix, pin)?;
        archived += bytes.len() as u64;
        if archived > MAX_TOTAL {
            return Err(invalid("Cargo archive aggregate bound"));
        }
        let files = package_files(&bytes, &prefix, &mut total)?;
        let dest = root.join("vendor").join(&prefix);
        fs::create_dir(&dest)?;
        for (name, data) in &files {
            let p = dest.join(name);
            fs::create_dir_all(p.parent().ok_or_else(|| invalid("invalid vendor parent"))?)?;
            use std::io::Write;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(p)?
                .write_all(data)?;
        }
        fs::write(dest.join(".cargo-checksum.json"), checksum(&files, pin)?)?;
        fs::write(root.join("archives").join(format!("{prefix}.crate")), bytes)?;
    }
    let report = json!({"ecosystem":"cargo","resolution_only":true,"behavior_verified":false,
        "requirements":request.requirements,"package_count":rows.len(),"packages":rows,
        "manifest_sha256":review.manifest_sha256,"lock_sha256":review.lock_sha256,
        "strict_registry_closure":closure});
    fs::write(
        root.join("resolution.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    validate(root, &report)?;
    Ok(report)
}
pub(super) fn validate(root: &Path, report: &Value) -> Result<(), PolyglotError> {
    let lock = regular(&root.join("Cargo.lock"), 1024 * 1024)?;
    if sha(&lock) != super::field(report, "lock_sha256")? {
        return Err(invalid("staged Cargo lock changed"));
    }
    let rows = super::rows(report)?;
    if rows.len() > 32 || report["package_count"] != json!(rows.len()) {
        return Err(invalid("Cargo closure bound mismatch"));
    }
    let archives = root.join("archives");
    let vendor = root.join("vendor");
    directory(&archives)?;
    directory(&vendor)?;
    if fs::read_dir(&archives)?.count() != rows.len()
        || fs::read_dir(&vendor)?.count() != rows.len()
    {
        return Err(invalid("unexpected Cargo closure inventory"));
    }
    let mut total = 0;
    let mut archived = 0u64;
    let mut seen = BTreeSet::new();
    for row in rows {
        let n = super::field(row, "package")?;
        let v = super::field(row, "version")?;
        let pin = super::field(row, "sha256")?;
        if !atom(n) || !atom(v) || !digest(pin) || !seen.insert(format!("{n}@{v}")) {
            return Err(invalid("invalid staged Cargo identity"));
        }
        let prefix = format!("{n}-{v}");
        let bytes = regular(&archives.join(format!("{prefix}.crate")), MAX_FILE)?;
        archived += bytes.len() as u64;
        if archived > MAX_TOTAL || sha(&bytes) != pin {
            return Err(invalid("staged Cargo archive changed"));
        }
        let files = package_files(&bytes, &prefix, &mut total)?;
        let dest = vendor.join(&prefix);
        let mut actual = BTreeSet::new();
        walk(&dest, &dest, &mut actual, 0)?;
        let expected = files
            .keys()
            .cloned()
            .chain([".cargo-checksum.json".into()])
            .collect::<BTreeSet<_>>();
        if actual != expected {
            return Err(invalid("staged Cargo vendor inventory changed"));
        }
        for (name, data) in &files {
            if regular(&dest.join(name), MAX_FILE)? != *data {
                return Err(invalid("staged Cargo vendor bytes changed"));
            }
        }
        if regular(&dest.join(".cargo-checksum.json"), 1024 * 1024)? != checksum(&files, pin)? {
            return Err(invalid("staged Cargo checksum file changed"));
        }
    }
    Ok(())
}
pub(super) const RUNTIME: &str = r#"set -eu; test "$COMPOSER_ENTRYPOINT" = Cargo.toml; mkdir -p /tmp/work; cp -R /input/. /tmp/work/; if test -f /tmp/work/Cargo.lock; then cmp /tmp/work/Cargo.lock /deps/Cargo.lock; else cp /deps/Cargo.lock /tmp/work/Cargo.lock; fi; cd /tmp/work; export CARGO_HOME=/tmp/cargo CARGO_TARGET_DIR=/tmp/target CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1 CARGO_PROFILE_DEV_DEBUG=0; cargo run --locked --offline --quiet --config 'source.crates-io.replace-with="reviewed"' --config 'source.reviewed.directory="/deps/vendor"' < /request/input.json > /case/output.json 2> /case/stderr.log; cmp Cargo.lock /deps/Cargo.lock"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cargo_manifest_requires_exact_registry_only_dependencies() {
        let req = BTreeMap::from([("strsim".into(), "=0.11.1".into())]);
        let manifest =
            b"[package]\nname='app'\nversion='0.1.0'\n[dependencies]\nstrsim='=0.11.1'\n";
        assert_eq!(manifest_identity(manifest, &req).unwrap(), "app");
        assert!(
            manifest_identity(
                manifest,
                &BTreeMap::from([("strsim".into(), "0.11.1".into())])
            )
            .is_err()
        );
        let mut bad = manifest.to_vec();
        bad.extend_from_slice(b"[patch.crates-io]\nstrsim={path='../other'}\n");
        assert!(manifest_identity(&bad, &req).is_err());
    }
    #[test]
    fn frozen_vendor_detects_mutated_bytes_and_extra_files() {
        let root =
            std::env::temp_dir().join(format!("composer-cargo-vendor-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let prefix = "sample-1.0.0";
        let data = b"[package]\nname='sample'\nversion='1.0.0'\n";
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut tar = tar::Builder::new(encoder);
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, format!("{prefix}/Cargo.toml"), &data[..])
            .unwrap();
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let pin = sha(&bytes);
        let vendor = root.join("vendor").join(prefix);
        fs::create_dir_all(&vendor).unwrap();
        fs::create_dir(root.join("archives")).unwrap();
        fs::write(
            root.join("archives").join(format!("{prefix}.crate")),
            &bytes,
        )
        .unwrap();
        fs::write(root.join("Cargo.lock"), b"frozen").unwrap();
        fs::write(vendor.join("Cargo.toml"), data).unwrap();
        let files = package_files(&bytes, prefix, &mut 0).unwrap();
        fs::write(
            vendor.join(".cargo-checksum.json"),
            checksum(&files, &pin).unwrap(),
        )
        .unwrap();
        let report = json!({"package_count":1,"lock_sha256":sha(b"frozen"),"packages":[{"package":"sample","version":"1.0.0","sha256":pin}]});
        validate(&root, &report).unwrap();
        fs::write(vendor.join("extra.rs"), b"unexpected").unwrap();
        assert!(validate(&root, &report).is_err());
        fs::remove_file(vendor.join("extra.rs")).unwrap();
        fs::write(vendor.join("Cargo.toml"), b"changed").unwrap();
        assert!(validate(&root, &report).is_err());
        fs::write(vendor.join("Cargo.toml"), data).unwrap();
        fs::write(root.join("Cargo.lock"), b"changed").unwrap();
        assert!(validate(&root, &report).is_err());
    }
}
