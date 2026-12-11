//! Staging of a reviewed Cargo closure for a simple single-package Rust binary.
use super::*;

fn index_path(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    match n.len() {
        1 | 2 => format!("index/{}/{n}", n.len()),
        3 => format!("index/3/{}/{n}", &n[..1]),
        _ => format!("index/{}/{}/{n}", &n[..2], &n[2..4]),
    }
}

type RegistryStagePlan = (BTreeMap<String, Vec<u8>>, BTreeMap<String, String>);

fn plan(report: &serde_json::Value) -> Result<RegistryStagePlan, PolyglotError> {
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut archives = BTreeMap::new();
    let lock = field(&report["evidence"], "cargo_lock")?;
    if lock.len() > 1024 * 1024
        || format!("{:x}", Sha256::digest(lock.as_bytes()))
            != field(&report["evidence"], "cargo_lock_sha256")?
    {
        return Err(invalid("Cargo lock digest mismatch"));
    }
    for row in rows(report)? {
        let n = field(row, "name")?;
        let v = field(row, "version")?;
        let sha = field(row, "sha256")?;
        let record = &row["index_record"];
        if !atom(n)
            || !atom(v)
            || !digest(sha)
            || record["name"] != n
            || record["vers"] != v
            || record["cksum"] != sha
            || archives
                .insert(format!("{n}-{v}.crate"), sha.to_owned())
                .is_some()
        {
            return Err(invalid("invalid or duplicate Cargo registry identity"));
        }
        let bytes = files.entry(index_path(n)).or_default();
        bytes.extend(serde_json::to_vec(record)?);
        bytes.push(b'\n');
        if bytes.len() > 1024 * 1024 {
            return Err(invalid("Cargo index size exceeded"));
        }
    }
    files.insert("probe.lock".into(), lock.as_bytes().to_vec());
    Ok((files, archives))
}

pub(super) fn stage(
    report: &serde_json::Value,
    cache: &Path,
    root: &Path,
) -> Result<(), PolyglotError> {
    let (files, archives) = plan(report)?;
    for (name, bytes) in files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().ok_or_else(|| invalid("Cargo staging path"))?)?;
        fs::write(path, bytes)?;
    }
    let mut total = 0;
    for (name, sha) in archives {
        let bytes = regular(&cache.join(&name), MAX_FILE)?;
        total += bytes.len() as u64;
        if total > MAX_TOTAL || format!("{:x}", Sha256::digest(&bytes)) != sha {
            return Err(invalid("Cargo staged archive mismatch"));
        }
        fs::write(root.join(name), bytes)?;
    }
    Ok(())
}

pub(super) fn validate(report: &serde_json::Value, root: &Path) -> Result<(), PolyglotError> {
    let (files, archives) = plan(report)?;
    for (name, bytes) in files {
        if regular(&root.join(name), 1024 * 1024)? != bytes {
            return Err(invalid("Cargo staged index or lock mismatch"));
        }
    }
    let mut total = 0;
    for (name, sha) in archives {
        let bytes = regular(&root.join(name), MAX_FILE)?;
        total += bytes.len() as u64;
        if total > MAX_TOTAL || format!("{:x}", Sha256::digest(&bytes)) != sha {
            return Err(invalid("Cargo staged archive mismatch"));
        }
    }
    Ok(())
}

pub(super) fn validate_manifest(
    manifest: &Path,
    report: &serde_json::Value,
    root: &Path,
    staging: bool,
) -> Result<(), PolyglotError> {
    let bytes = regular(manifest, 1024 * 1024)?;
    // New reports resolve the actual verified root manifest. Never rewrite the
    // Cargo lock root or approximate default/optional feature activation.
    if let Some(evidence) = report["evidence"].get("cargo_root_manifest") {
        let actual = format!("{:x}", Sha256::digest(&bytes));
        if evidence["schema_version"] != 1
            || evidence["runtime_manifest_sha256"].as_str() != Some(actual.as_str())
        {
            return Err(invalid("reviewed Cargo root manifest changed"));
        }
        let lock = field(&report["evidence"], "cargo_lock")?;
        let parsed: toml::Value = toml::from_str(lock).map_err(|_| invalid("Cargo lock syntax"))?;
        let package = &evidence["plan"]["package"];
        let roots = parsed
            .get("package")
            .and_then(|p| p.as_array())
            .ok_or_else(|| invalid("Cargo lock package list"))?
            .iter()
            .filter(|p| p.get("source").is_none())
            .collect::<Vec<_>>();
        if roots.len() != 1
            || roots[0].get("name").and_then(|v| v.as_str()) != package["name"].as_str()
            || roots[0].get("version").and_then(|v| v.as_str()) != package["version"].as_str()
        {
            return Err(invalid("Cargo exact root lock identity mismatch"));
        }
        let path = root.join("component.lock");
        if path.exists() {
            if regular(&path, 1024 * 1024)? != lock.as_bytes() {
                return Err(invalid("Cargo exact root lock changed"));
            }
        } else if staging {
            fs::write(path, lock)?;
        } else {
            return Err(invalid("Cargo component lock missing"));
        }
        return Ok(());
    }
    let source = std::str::from_utf8(&bytes).map_err(|_| invalid("Cargo manifest encoding"))?;
    let doc: toml::Value = toml::from_str(source).map_err(|_| invalid("Cargo manifest syntax"))?;
    let table = doc
        .as_table()
        .ok_or_else(|| invalid("Cargo manifest table"))?;
    if table
        .keys()
        .any(|k| !matches!(k.as_str(), "package" | "dependencies"))
    {
        return Err(invalid(
            "Cargo dependency runtime supports only simple package and dependencies tables",
        ));
    }
    let package = table
        .get("package")
        .and_then(|v| v.as_table())
        .ok_or_else(|| invalid("Cargo package missing"))?;
    if package
        .keys()
        .any(|k| !matches!(k.as_str(), "name" | "version" | "edition" | "publish"))
        || package.get("edition").and_then(|v| v.as_str()) != Some("2021")
    {
        return Err(invalid(
            "Cargo dependency runtime requires simple edition 2021 package",
        ));
    }
    let name = package
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|n| atom(n))
        .ok_or_else(|| invalid("Cargo package name"))?;
    let version = package
        .get("version")
        .and_then(|v| v.as_str())
        .filter(|v| semver::Version::parse(v).is_ok())
        .ok_or_else(|| invalid("Cargo package version"))?;
    let deps = table
        .get("dependencies")
        .and_then(|v| v.as_table())
        .ok_or_else(|| invalid("Cargo dependencies missing"))?;
    let requested = report["requirements"]
        .as_object()
        .ok_or_else(|| invalid("Cargo requirements missing"))?;
    if deps.len() != requested.len() || rows(report)?.iter().any(|r| r["name"] == name) {
        return Err(invalid("Cargo manifest differs from reviewed requirements"));
    }
    for (key, value) in deps {
        let constraint = requested
            .get(key)
            .and_then(|v| v.as_str())
            .ok_or_else(|| invalid("Cargo requirement missing"))?;
        let expected = if constraint.starts_with('{') {
            serde_json::from_str::<serde_json::Value>(constraint)?
        } else {
            serde_json::json!(constraint)
        };
        if serde_json::to_value(value)? != expected {
            return Err(invalid(
                "Cargo dependency features or version differ from reviewed requirements",
            ));
        }
    }
    let lock = field(&report["evidence"], "cargo_lock")?;
    let mut parsed: toml::Value = toml::from_str(lock).map_err(|_| invalid("Cargo lock syntax"))?;
    let packages = parsed
        .get_mut("package")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| invalid("Cargo lock package list"))?;
    let mut found = false;
    for p in packages.iter_mut() {
        if p.get("name").and_then(|v| v.as_str()) == Some("composer-native-resolver-probe")
            && p.get("source").is_none()
        {
            let t = p.as_table_mut().ok_or_else(|| invalid("Cargo lock root"))?;
            t.insert("name".into(), toml::Value::String(name.into()));
            t.insert("version".into(), toml::Value::String(version.into()));
            found = true;
        }
    }
    if !found {
        return Err(invalid("Cargo lock root missing"));
    }
    let expected = toml::to_string(&parsed).map_err(|_| invalid("Cargo lock serialization"))?;
    let path = root.join("component.lock");
    if path.exists() {
        if regular(&path, 1024 * 1024)? != expected.as_bytes() {
            return Err(invalid("Cargo component lock mismatch"));
        }
    } else if staging {
        fs::write(path, expected)?;
    } else {
        return Err(invalid("Cargo component lock missing"));
    }
    Ok(())
}

pub(super) fn runtime_script() -> String {
    r#"set -eu; mkdir -p /tmp/work /tmp/cargo; cp -R /input/. /tmp/work/; cd /tmp/work; test "$COMPOSER_ENTRYPOINT" = Cargo.toml; test ! -e .cargo; cp /deps/component.lock Cargo.lock; printf '%s\n' '[source.crates-io]' 'replace-with = "reviewed"' '[source.reviewed]' 'local-registry = "/deps"' > /tmp/cargo/config.toml; export CARGO_HOME=/tmp/cargo CARGO_TARGET_DIR=/tmp/target CARGO_NET_OFFLINE=true; cargo run --locked --offline --quiet --manifest-path Cargo.toml < /request/input.json > /case/output.json 2> /case/stderr.log"#.into()
}
