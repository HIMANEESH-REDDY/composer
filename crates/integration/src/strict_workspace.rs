//! Shared strict workspace layout for registry batch verification.
//! Bounded member expansion; Cargo metadata remains the final authority.
use crate::{VerifiedRustError, upstream_git::checked_virtual_member_path};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
const MAX_WORKSPACE_MEMBERS: usize = 128;
const MAX_METADATA_PACKAGES: usize = crate::registry_provenance::MAX_CLOSURE_PACKAGES;
#[derive(Debug, Clone)]
pub(crate) struct StrictWorkspace {
    pub target_dir: PathBuf,
    pub relative_dir: PathBuf,
    pub member_roots: Vec<String>,
    pub local_names: BTreeSet<String>,
    local_manifest_paths: BTreeMap<String, String>,
    pub virtual_root: bool,
    pub is_workspace: bool,
}
fn reject(s: &str) -> VerifiedRustError {
    VerifiedRustError::Unsafe(s.into())
}
fn read_manifest(path: &Path) -> Result<toml::Value, VerifiedRustError> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.file_type().is_symlink() || m.len() > 1024 * 1024 {
        return Err(reject("unsafe workspace manifest"));
    }
    toml::from_str(&fs::read_to_string(path)?).map_err(|e| VerifiedRustError::Toml(e.to_string()))
}
// Expand one path segment at a time, never following directory symlinks.
// Cargo's sandboxed metadata must still confirm the exact resulting set.
fn expand_members(root: &Path, cargo: &toml::Value) -> Result<Vec<PathBuf>, VerifiedRustError> {
    let Some(workspace) = cargo.get("workspace") else {
        return Ok(Vec::new());
    };
    let patterns = |key: &str| -> Result<Vec<&str>, VerifiedRustError> {
        match workspace.get(key) {
            None => Ok(Vec::new()),
            Some(v) => v
                .as_array()
                .ok_or_else(|| reject("invalid workspace path list"))?
                .iter()
                .map(|v| v.as_str().ok_or_else(|| reject("invalid workspace path")))
                .collect(),
        }
    };
    let mut members = BTreeSet::new();
    let mut inspected = 0usize;
    for pattern in patterns("members")? {
        if pattern == "." {
            continue;
        }
        let parts: Vec<_> = pattern.split('/').collect();
        if parts.len() > 4
            || pattern.len() > 100
            || parts.iter().any(|p| {
                p.is_empty()
                    || p.starts_with('.')
                    || p.contains("**")
                    || !p
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_*?[]".contains(&b))
            })
        {
            return Err(reject("unsafe or unsupported workspace pattern"));
        }
        let mut paths = vec![PathBuf::new()];
        for part in parts {
            let matcher = glob::Pattern::new(part).map_err(|_| reject("invalid workspace glob"))?;
            let mut next = Vec::new();
            for base in paths {
                for entry in fs::read_dir(root.join(&base))? {
                    let entry = entry?;
                    inspected += 1;
                    if inspected > 8192 {
                        return Err(reject("workspace scan limit exceeded"));
                    }
                    let name = entry.file_name();
                    let Some(name) = name.to_str() else {
                        continue;
                    };
                    if !matcher.matches(name) {
                        continue;
                    }
                    let path = base.join(name);
                    let normalized = path.to_string_lossy().replace('\\', "/");
                    let ty = entry.file_type()?;
                    if ty.is_symlink() {
                        return Err(reject("symlinked workspace member refused"));
                    }
                    if ty.is_dir() {
                        checked_virtual_member_path(&normalized)?;
                        next.push(path);
                    }
                }
            }
            paths = next;
        }
        if paths.is_empty() {
            return Err(reject("workspace member pattern has no directory matches"));
        }
        members.extend(paths);
        if members.len() > MAX_WORKSPACE_MEMBERS {
            return Err(reject("too many Cargo workspace members"));
        }
    }
    let exclusions = exclusion_patterns(cargo)?;
    members.retain(|p| !is_excluded(p, &exclusions));
    Ok(members.into_iter().collect())
}

fn exclusion_patterns(cargo: &toml::Value) -> Result<Vec<glob::Pattern>, VerifiedRustError> {
    let Some(value) = cargo.get("workspace").and_then(|w| w.get("exclude")) else {
        return Ok(Vec::new());
    };
    value
        .as_array()
        .ok_or_else(|| reject("invalid workspace exclusion list"))?
        .iter()
        .map(|v| {
            let p = v
                .as_str()
                .ok_or_else(|| reject("invalid workspace exclusion"))?;
            if p.starts_with('/') || p.contains('\\') || p.split('/').any(|s| s == "..") {
                return Err(reject("unsafe workspace exclusion"));
            }
            glob::Pattern::new(p).map_err(|_| reject("invalid workspace exclusion"))
        })
        .collect()
}
fn is_excluded(path: &Path, patterns: &[glob::Pattern]) -> bool {
    let path = path.to_string_lossy().replace('\\', "/");
    patterns.iter().any(|e| {
        e.matches_with(
            &path,
            glob::MatchOptions {
                case_sensitive: true,
                require_literal_separator: true,
                require_literal_leading_dot: true,
            },
        )
    })
}
fn local_dependency_dir(base: &Path, raw: &str) -> Result<PathBuf, VerifiedRustError> {
    use std::path::Component;
    if raw.is_empty() || raw.contains('\\') || raw.contains(':') {
        return Err(reject("unsafe local dependency path"));
    }
    let mut path = base.to_path_buf();
    for part in Path::new(raw).components() {
        match part {
            Component::Normal(n) => path.push(n),
            Component::CurDir => (),
            Component::ParentDir if path.pop() => (),
            _ => return Err(reject("local dependency escapes workspace")),
        }
    }
    if !path.as_os_str().is_empty() {
        checked_virtual_member_path(&path.to_string_lossy().replace('\\', "/"))?;
    }
    Ok(path)
}
fn safe_member_manifest(root: &Path, relative: &Path) -> Result<toml::Value, VerifiedRustError> {
    let mut current = root.to_path_buf();
    for part in relative.components() {
        current.push(part);
        let m = fs::symlink_metadata(&current)?;
        if !m.is_dir() || m.file_type().is_symlink() {
            return Err(reject("symlinked or invalid local dependency directory"));
        }
    }
    read_manifest(&current.join("Cargo.toml"))
}
fn dependency_tables(manifest: &toml::Value) -> Vec<&toml::map::Map<String, toml::Value>> {
    let mut tables = Vec::new();
    for section in [Some(manifest)].into_iter().flatten().chain(
        manifest
            .get("target")
            .and_then(toml::Value::as_table)
            .into_iter()
            .flat_map(|t| t.values()),
    ) {
        for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
            if let Some(table) = section.get(key).and_then(toml::Value::as_table) {
                tables.push(table);
            }
        }
    }
    tables
}
// Cargo automatically makes in-tree path dependencies workspace members.
// Follow only actual references, not every unused workspace dependency.
fn discover_members(root: &Path, cargo: &toml::Value) -> Result<Vec<PathBuf>, VerifiedRustError> {
    let mut members: BTreeSet<_> = expand_members(root, cargo)?.into_iter().collect();
    if cargo.get("package").is_some() {
        members.insert(PathBuf::new());
    }
    if cargo.get("workspace").is_none() {
        return Ok(members.into_iter().collect());
    }
    let exclusions = exclusion_patterns(cargo)?;
    let inherited = cargo
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(toml::Value::as_table);
    let mut queue: Vec<_> = members.iter().cloned().collect();
    while let Some(dir) = queue.pop() {
        let manifest = safe_member_manifest(root, &dir)?;
        for table in dependency_tables(&manifest) {
            for (key, dependency) in table {
                let (dependency, base) =
                    if dependency.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
                        let d = inherited
                            .and_then(|t| t.get(key))
                            .ok_or_else(|| reject("missing inherited workspace dependency"))?;
                        (d, Path::new(""))
                    } else {
                        (dependency, dir.as_path())
                    };
                let Some(raw) = dependency.get("path").and_then(toml::Value::as_str) else {
                    continue;
                };
                let path = local_dependency_dir(base, raw)?;
                if is_excluded(&path, &exclusions) {
                    continue;
                }
                if members.insert(path.clone()) {
                    if members.len() > MAX_WORKSPACE_MEMBERS {
                        return Err(reject("too many Cargo workspace members"));
                    }
                    queue.push(path);
                }
            }
        }
    }
    Ok(members.into_iter().collect())
}

// Local crates.io overrides are permitted only for already discovered members.
// A GitHub Git override may be admitted syntactically here, but it is not
// trusted here: strict lock-closure verification must later bind Cargo.lock's
// full commit to an independently reviewed Git tree before any build executes.
fn valid_git_patch(fields: &toml::map::Map<String, toml::Value>) -> bool {
    let Some(url) = fields.get("git").and_then(toml::Value::as_str) else {
        return false;
    };
    if composer_repository::GitHubRepository::parse(url).is_err() {
        return false;
    }
    let branch = fields.get("branch").and_then(toml::Value::as_str);
    let rev = fields.get("rev").and_then(toml::Value::as_str);
    match (branch, rev) {
        (Some(branch), None) => {
            fields.len() == 2
                && !branch.is_empty()
                && branch.len() <= 100
                && !branch.starts_with('.')
                && !branch.starts_with('/')
                && !branch.ends_with('/')
                && !branch.contains("..")
                && branch
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_'))
        }
        (None, Some(rev)) => {
            fields.len() == 2
                && rev.len() == 40
                && rev
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }
        _ => false,
    }
}
fn verify_local_overrides(
    root: &Path,
    cargo: &toml::Value,
    members: &[PathBuf],
) -> Result<(), VerifiedRustError> {
    if cargo.get("replace").is_some() {
        return Err(reject("Cargo replace overrides are unsupported"));
    }
    let Some(patch) = cargo.get("patch") else {
        return Ok(());
    };
    let registries = patch
        .as_table()
        .ok_or_else(|| reject("invalid Cargo patch table"))?;
    for (registry, values) in registries {
        if registry != "crates-io" {
            return Err(reject("non-crates.io override refused"));
        }
        let entries = values
            .as_table()
            .ok_or_else(|| reject("invalid Cargo patch entries"))?;
        for (name, value) in entries {
            let fields = value
                .as_table()
                .ok_or_else(|| reject("invalid Cargo patch entry"))?;
            if let Some(path) = fields.get("path").and_then(toml::Value::as_str) {
                if fields.len() != 1 {
                    return Err(reject("local patch may contain only path"));
                }
                let dir = local_dependency_dir(Path::new(""), path)?;
                if !members.contains(&dir) {
                    return Err(reject("patch path is not a discovered workspace member"));
                }
                let manifest = safe_member_manifest(root, &dir)?;
                if manifest
                    .get("package")
                    .and_then(|p| p.get("name"))
                    .and_then(toml::Value::as_str)
                    != Some(name)
                {
                    return Err(reject("local patch name differs from package identity"));
                }
            } else if fields.contains_key("git") {
                if !valid_git_patch(fields) {
                    return Err(reject(
                        "Git patch requires canonical GitHub URL and branch or exact 40-hex rev",
                    ));
                }
            } else {
                return Err(reject("unsupported Cargo patch source"));
            }
        }
    }
    Ok(())
}

/// Topology discovery stays read-only. Before any execution, require a reviewed
/// exact lock source for every declared Git patch, including mutable branches.
pub(crate) fn verify_reviewed_git_patches(
    root: &Path,
    lock_path: &Path,
    pins: Option<&BTreeMap<String, String>>,
) -> Result<(), VerifiedRustError> {
    let cargo = read_manifest(&root.join("Cargo.toml"))?;
    let Some(entries) = cargo
        .get("patch")
        .and_then(|p| p.get("crates-io"))
        .and_then(toml::Value::as_table)
    else {
        return Ok(());
    };
    for (name, value) in entries {
        let Some(fields) = value.as_table() else {
            return Err(reject("invalid patch entry"));
        };
        if !fields.contains_key("git") {
            continue;
        }
        if !valid_git_patch(fields) {
            return Err(reject("invalid Git patch declaration"));
        }
        let pins =
            pins.ok_or_else(|| reject("Git patch requires strict closure and reviewed Git cache"))?;
        let lock_meta = fs::symlink_metadata(lock_path)?;
        if !lock_meta.is_file()
            || lock_meta.file_type().is_symlink()
            || lock_meta.len() > 4 * 1024 * 1024
        {
            return Err(reject("unsafe Git patch lockfile"));
        }
        let lock: toml::Value = toml::from_str(&fs::read_to_string(lock_path)?)
            .map_err(|e| VerifiedRustError::Toml(e.to_string()))?;
        let url = fields["git"].as_str().unwrap();
        let selector = if let Some(branch) = fields.get("branch").and_then(toml::Value::as_str) {
            format!("branch={branch}")
        } else {
            format!("rev={}", fields["rev"].as_str().unwrap())
        };
        let prefix = format!("git+{url}?{selector}#");
        let matches: Vec<_> = lock
            .get("package")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter(|p| p.get("name").and_then(toml::Value::as_str) == Some(name.as_str()))
            .filter_map(|p| p.get("source").and_then(toml::Value::as_str))
            .filter(|source| source.starts_with(&prefix))
            .collect();
        if matches.len() != 1 || pins.keys().filter(|s| s.starts_with(&prefix)).count() != 1 {
            return Err(reject(
                "Git patch requires one reviewed exact locked commit and tree",
            ));
        }
        crate::strict_git::parse_lock_source(matches[0])?;
        if !pins.get(matches[0]).is_some_and(|tree| {
            tree.len() == 40
                && tree
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            return Err(reject("Git patch missing reviewed tree pin"));
        }
    }
    Ok(())
}

impl StrictWorkspace {
    pub(crate) fn load(root: &Path, member: Option<&str>) -> Result<Self, VerifiedRustError> {
        let cargo = read_manifest(&root.join("Cargo.toml"))?;
        let is_workspace = cargo.get("workspace").is_some();
        let virtual_root = cargo.get("package").is_none();
        let expanded = discover_members(root, &cargo)?;
        verify_local_overrides(root, &cargo, &expanded)?;
        let member_roots = expanded
            .iter()
            .filter_map(|p| p.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let relative_dir = member
            .map(checked_virtual_member_path)
            .transpose()?
            .unwrap_or_default();
        if (!is_workspace && member.is_some()) || (virtual_root && member.is_none()) {
            return Err(reject(
                "virtual workspace requires an explicitly selected member",
            ));
        }
        let declared = expanded;
        if !declared.contains(&relative_dir) {
            return Err(reject(
                "selected package is not a declared workspace member",
            ));
        }
        let mut local_names = BTreeSet::new();
        let mut local_manifest_paths = BTreeMap::new();
        for d in declared {
            let mut current = root.to_path_buf();
            for component in d.components() {
                current.push(component);
                let meta = fs::symlink_metadata(&current)?;
                if !meta.is_dir() || meta.file_type().is_symlink() {
                    return Err(reject("symlinked workspace member refused"));
                }
            }
            let m = read_manifest(&current.join("Cargo.toml"))?;
            let name = m
                .get("package")
                .and_then(|p| p.get("name"))
                .and_then(toml::Value::as_str)
                .ok_or_else(|| reject("missing member package name"))?;
            if name.is_empty()
                || name.len() > 64
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                || !local_names.insert(name.to_owned())
            {
                return Err(reject("invalid or duplicate member package name"));
            }
            let relative = d.join("Cargo.toml").to_string_lossy().replace('\\', "/");
            local_manifest_paths.insert(name.to_owned(), format!("/work/{relative}"));
        }
        Ok(Self {
            target_dir: root.join(&relative_dir),
            relative_dir,
            member_roots,
            local_names,
            local_manifest_paths,
            virtual_root,
            is_workspace,
        })
    }
    /// Compare the exact declared workspace member paths with Cargo's own
    /// offline metadata. A name match alone is insufficient to admit a local
    /// path dependency outside the explicitly copied members.
    pub(crate) fn verify_metadata(
        &self,
        metadata: &serde_json::Value,
    ) -> Result<(), VerifiedRustError> {
        let members = metadata
            .get("workspace_members")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| reject("missing Cargo workspace member identities"))?;
        let packages = metadata
            .get("packages")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| reject("missing Cargo package metadata"))?;
        if members.len() != self.local_names.len() || packages.len() > MAX_METADATA_PACKAGES {
            return Err(reject(
                "Cargo workspace member count differs from declared layout",
            ));
        }
        let mut seen = BTreeSet::new();
        for package in packages.iter().filter(|p| p["source"].is_null()) {
            let name = package["name"]
                .as_str()
                .ok_or_else(|| reject("missing local package name"))?;
            let id = package["id"]
                .as_str()
                .ok_or_else(|| reject("missing local package identity"))?;
            let path = package["manifest_path"]
                .as_str()
                .ok_or_else(|| reject("missing local package manifest path"))?;
            if self.local_manifest_paths.get(name).map(String::as_str) != Some(path)
                || !members.iter().any(|m| m.as_str() == Some(id))
                || !seen.insert(name.to_owned())
            {
                return Err(reject(
                    "Cargo local package path or membership differs from declared workspace",
                ));
            }
        }
        if seen != self.local_names {
            return Err(reject("Cargo omitted a declared local package"));
        }
        Ok(())
    }
    pub(crate) fn copy(&self, source: &Path, output: &Path) -> Result<(), VerifiedRustError> {
        crate::verified::copy_bounded_target_with_workspace_member(
            source,
            output,
            &self.member_roots,
            self.virtual_root,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn git_patch_execution_requires_exact_reviewed_lock_source() {
        let root = std::env::temp_dir().join(format!(
            "composer-git-patch-review-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Cargo.toml"),"[patch.crates-io]\nreedline={git='https://github.com/nushell/reedline',branch='main'}\n").unwrap();
        let lock = root.join("Cargo.lock");
        let source = format!(
            "git+https://github.com/nushell/reedline?branch=main#{}",
            "a".repeat(40)
        );
        fs::write(
            &lock,
            format!("[[package]]\nname='reedline'\nversion='0.53.0'\nsource='{source}'\n"),
        )
        .unwrap();
        assert!(verify_reviewed_git_patches(&root, &lock, None).is_err());
        let pins = BTreeMap::from([(source.clone(), "b".repeat(40))]);
        assert!(verify_reviewed_git_patches(&root, &lock, Some(&pins)).is_ok());
        let changed = source.replace(&"a".repeat(40), &"c".repeat(40));
        fs::write(
            &lock,
            format!("[[package]]\nname='reedline'\nversion='0.53.0'\nsource='{changed}'\n"),
        )
        .unwrap();
        assert!(verify_reviewed_git_patches(&root, &lock, Some(&pins)).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn local_patch_requires_matching_in_workspace_package() {
        let root = std::env::temp_dir().join(format!("composer-patch-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("member")).unwrap();
        fs::write(
            root.join("member/Cargo.toml"),
            "[package]\nname='member'\nversion='1.0.0'\n",
        )
        .unwrap();
        for (patch, valid) in [
            ("member={path='member'}", true),
            ("wrong={path='member'}", false),
            ("member={path='../escape'}", false),
            (
                "remote={git='https://github.com/nushell/reedline',branch='main'}",
                true,
            ),
            (
                "remote={git='https://github.com/nushell/reedline',rev='aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'}",
                true,
            ),
            (
                "remote={git='https://github.com/nushell/reedline',tag='v1'}",
                false,
            ),
            (
                "remote={git='http://github.com/nushell/reedline',branch='main'}",
                false,
            ),
        ] {
            fs::write(
                root.join("Cargo.toml"),
                format!("[workspace]\nmembers=['member']\n[patch.crates-io]\n{patch}\n"),
            )
            .unwrap();
            assert_eq!(
                StrictWorkspace::load(&root, Some("member")).is_ok(),
                valid,
                "{patch}"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn follows_inherited_and_target_specific_path_dependencies() {
        let root = std::env::temp_dir().join(format!("composer-implicit-{}", uuid::Uuid::new_v4()));
        for name in ["app", "helper", "nested"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers=['app']\n[workspace.dependencies]\nhelper={path='helper'}\n",
        )
        .unwrap();
        fs::write(
            root.join("app/Cargo.toml"),
            "[package]\nname='app'\nversion='1.0.0'\n[dependencies]\nhelper.workspace=true\n",
        )
        .unwrap();
        fs::write(root.join("helper/Cargo.toml"), "[package]\nname='helper'\nversion='1.0.0'\n[target.'cfg(unix)'.dev-dependencies]\nnested={path='../nested'}\n").unwrap();
        fs::write(
            root.join("nested/Cargo.toml"),
            "[package]\nname='nested'\nversion='1.0.0'\n",
        )
        .unwrap();
        let layout = StrictWorkspace::load(&root, Some("app")).unwrap();
        assert_eq!(
            layout.local_names,
            BTreeSet::from(["app".into(), "helper".into(), "nested".into()])
        );
        assert!(local_dependency_dir(Path::new("app"), "../../escape").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    // Read-only comparison: independently generated Cargo --no-deps metadata.
    // Does not claim dependency resolution, compilation or behavioral success.
    #[test]
    #[ignore = "requires five pinned upstream checkouts and Cargo metadata files"]
    fn public_workspace_topology_matches_cargo() {
        let base =
            PathBuf::from(std::env::var_os("COMPOSER_ARCHITECTURE_HELDOUT").expect("fixture path"));
        let mut failures = Vec::new();
        for name in ["tokio", "tower", "bevy", "rustls", "nushell"] {
            let root = base.join(name);
            let result = (|| -> Result<usize, Box<dyn std::error::Error>> {
                let text = fs::read_to_string(base.join(format!("{name}.metadata.json")))?;
                let metadata: serde_json::Value =
                    serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
                let cargo = read_manifest(&root.join("Cargo.toml"))?;
                let discovered = discover_members(&root, &cargo)?;
                let member = if cargo.get("package").is_none() {
                    Some(
                        discovered
                            .first()
                            .ok_or("empty workspace")?
                            .to_string_lossy()
                            .replace('\\', "/"),
                    )
                } else {
                    None
                };
                let layout = StrictWorkspace::load(&root, member.as_deref())?;
                assert_eq!(layout.local_names.len(), discovered.len());
                let actual = discovered
                    .into_iter()
                    .map(|p| p.join("Cargo.toml").to_string_lossy().replace('\\', "/"))
                    .collect::<BTreeSet<_>>();
                let expected = metadata["packages"]
                    .as_array()
                    .ok_or("missing packages")?
                    .iter()
                    .map(|p| {
                        let path =
                            Path::new(p["manifest_path"].as_str().ok_or("missing manifest")?);
                        Ok(path
                            .strip_prefix(&root)?
                            .to_string_lossy()
                            .replace('\\', "/"))
                    })
                    .collect::<Result<BTreeSet<_>, Box<dyn std::error::Error>>>()?;
                if actual != expected {
                    return Err(format!(
                        "missing {:?}; extra {:?}",
                        expected.difference(&actual),
                        actual.difference(&expected)
                    )
                    .into());
                }
                Ok(actual.len())
            })();
            match result {
                Ok(count) => println!("TOPOLOGY PASS {name}: {count} members"),
                Err(err) => {
                    println!("TOPOLOGY FAIL {name}: {err}");
                    failures.push(name);
                }
            }
        }
        assert!(failures.is_empty(), "failed topology: {failures:?}");
    }

    #[test]
    fn expands_globs_and_exclusions_without_accepting_traversal() {
        let root = std::env::temp_dir().join(format!("composer-glob-{}", uuid::Uuid::new_v4()));
        for n in ["one", "two", "excluded"] {
            let dir = root.join("crates").join(n);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("Cargo.toml"),
                format!("[package]\nname='{n}'\nversion='1.0.0'\n"),
            )
            .unwrap();
        }
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers=['crates/*']\nexclude=['crates/excluded']\n",
        )
        .unwrap();
        let layout = StrictWorkspace::load(&root, Some("crates/one")).unwrap();
        assert_eq!(
            layout.local_names,
            BTreeSet::from(["one".into(), "two".into()])
        );
        assert!(StrictWorkspace::load(&root, Some("crates/excluded")).is_err());
        fs::write(root.join("Cargo.toml"), "[workspace]\nmembers=['../*']\n").unwrap();
        assert!(StrictWorkspace::load(&root, Some("crates/one")).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "requires pinned Bevy checkout and Cargo --no-deps metadata"]
    fn pinned_bevy_workspace_matches_cargo() {
        let root =
            PathBuf::from(std::env::var_os("COMPOSER_BEVY_ROOT").expect("COMPOSER_BEVY_ROOT"));
        let metadata_path = PathBuf::from(
            std::env::var_os("COMPOSER_BEVY_METADATA").expect("COMPOSER_BEVY_METADATA"),
        );
        let metadata: serde_json::Value = serde_json::from_str(
            fs::read_to_string(metadata_path)
                .unwrap()
                .trim_start_matches('\u{feff}'),
        )
        .unwrap();
        let cargo = read_manifest(&root.join("Cargo.toml")).unwrap();
        let discovered = discover_members(&root, &cargo).unwrap();
        assert_eq!(
            discovered.len(),
            101,
            "pinned Bevy workspace member count changed"
        );
        assert!(
            discovered.contains(&PathBuf::new()),
            "root Bevy package missing"
        );
        assert!(
            !discovered.contains(&PathBuf::from("crates/bevy_ecs/fuzz")),
            "excluded fuzz crate was admitted"
        );
        assert!(
            !discovered.contains(&PathBuf::from("tests-integration")),
            "excluded integration tests were admitted"
        );

        let packages = metadata["packages"].as_array().expect("metadata packages");
        let package_by_id = packages
            .iter()
            .map(|package| {
                (
                    package["id"].as_str().expect("package id"),
                    package["manifest_path"].as_str().expect("manifest path"),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let expected = metadata["workspace_members"]
            .as_array()
            .expect("workspace members")
            .iter()
            .map(|id| {
                let path = Path::new(package_by_id[id.as_str().expect("workspace member id")]);
                path.strip_prefix(&root)
                    .expect("workspace manifest outside pinned Bevy root")
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect::<BTreeSet<_>>();
        let actual = discovered
            .iter()
            .map(|path| path.join("Cargo.toml").to_string_lossy().replace('\\', "/"))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            actual, expected,
            "Composer topology differs from Cargo metadata"
        );

        let layout = StrictWorkspace::load(&root, None).unwrap();
        assert!(layout.is_workspace && !layout.virtual_root);
        assert_eq!(layout.local_names.len(), 101);
        for excluded in ["crates/bevy_ecs/fuzz", "tests-integration"] {
            assert!(StrictWorkspace::load(&root, Some(excluded)).is_err());
        }
        println!(
            "BEVY_TOPOLOGY_EVIDENCE {}",
            serde_json::json!({
                "workspace_members": actual.len(),
                "metadata_agrees": true,
                "excluded_fuzz_rejected": true,
                "excluded_integration_tests_rejected": true,
                "root_package_included": true,
                "dependency_resolution_claimed": false,
                "compilation_claimed": false
            })
        );
    }

    #[test]
    fn explicit_virtual_members_required_and_all_members_recorded() {
        let root = std::env::temp_dir().join(format!(
            "composer-workspace-layout-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(root.join("crates/one")).unwrap();
        fs::create_dir_all(root.join("crates/two")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers=['crates/one','crates/two']\n",
        )
        .unwrap();
        for n in ["one", "two"] {
            fs::write(
                root.join("crates").join(n).join("Cargo.toml"),
                format!("[package]\nname='{n}'\nversion='1.0.0'\n"),
            )
            .unwrap();
        }
        assert!(StrictWorkspace::load(&root, None).is_err());
        let valid = StrictWorkspace::load(&root, Some("crates/one")).unwrap();
        assert!(valid.virtual_root && valid.is_workspace);
        assert_eq!(
            valid.local_names,
            BTreeSet::from(["one".into(), "two".into()])
        );
        assert_eq!(valid.target_dir, root.join("crates/one"));
        for bad in ["crates/missing", "crates/../one", "crates/*"] {
            assert!(StrictWorkspace::load(&root, Some(bad)).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
