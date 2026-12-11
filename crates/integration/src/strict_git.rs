//! Validate an exact reviewed Git source against Cargo's resolved checkout.
//! Git object/byte checks only; never build or run checkout code on host.
use crate::{
    VerifiedRustError,
    upstream_git::{git_read, tracked_blob_matches},
};
use std::{collections::BTreeSet, fs, path::Path};
fn reject(s: impl Into<String>) -> VerifiedRustError {
    VerifiedRustError::Unsafe(format!("strict Git provenance: {}", s.into()))
}
fn valid_oid(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn safe_part(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.len() <= 160
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}
fn actual_files(
    root: &Path,
    at: &Path,
    depth: usize,
    files: &mut BTreeSet<String>,
    bytes: &mut u64,
) -> Result<(), VerifiedRustError> {
    if depth > 16 {
        return Err(reject("checkout nesting limit"));
    }
    let mut entries = 0;
    for e in fs::read_dir(at)? {
        let e = e?;
        entries += 1;
        if entries > 512 {
            return Err(reject("checkout entry limit"));
        }
        let name = e.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| reject("non UTF-8 checkout path"))?;
        if at == root && matches!(name, ".git" | ".cargo-ok") {
            continue;
        }
        if !safe_part(name) {
            return Err(reject("unsupported checkout path"));
        }
        let ty = e.file_type()?;
        if ty.is_symlink() {
            return Err(reject("checkout symlink"));
        }
        if ty.is_dir() {
            actual_files(root, &e.path(), depth + 1, files, bytes)?;
        } else if ty.is_file() {
            let n = e.metadata()?.len();
            *bytes = bytes.saturating_add(n);
            let path = e
                .path()
                .strip_prefix(root)
                .map_err(|_| reject("checkout path outside root"))?
                .to_string_lossy()
                .replace('\\', "/");
            if n > 4 * 1024 * 1024 || *bytes > 32 * 1024 * 1024 || files.len() >= 512 {
                return Err(reject("checkout byte/file limit"));
            }
            files.insert(path);
        } else {
            return Err(reject("nonregular checkout entry"));
        }
    }
    Ok(())
}
fn safe_branch(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 100
        && !branch.starts_with('.')
        && !branch.starts_with('/')
        && !branch.ends_with('/')
        && !branch.contains("..")
        && branch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_'))
}
pub(crate) fn parse_lock_source(source: &str) -> Result<(&str, &str, bool), VerifiedRustError> {
    let (urlquery, rev) = source
        .strip_prefix("git+")
        .and_then(|s| s.rsplit_once('#'))
        .ok_or_else(|| reject("invalid Git lock source"))?;
    if !valid_oid(rev) {
        return Err(reject("Git lock source requires full 40-hex commit"));
    }
    let (url, query) = urlquery
        .split_once('?')
        .ok_or_else(|| reject("Git lock source requires an explicit selector"))?;
    if composer_repository::GitHubRepository::parse(url).is_err() {
        return Err(reject("Git source must be canonical HTTPS GitHub"));
    }
    if let Some(requested) = query.strip_prefix("rev=") {
        if requested != rev {
            return Err(reject("Git rev selector differs from locked commit"));
        }
        return Ok((url, rev, false));
    }
    if let Some(branch) = query.strip_prefix("branch=") {
        if !safe_branch(branch) {
            return Err(reject("unsafe Git branch selector"));
        }
        return Ok((url, rev, true));
    }
    Err(reject(
        "only exact rev or branch Git selectors are supported",
    ))
}
pub(crate) fn verify_git_package(
    source: &str,
    name: &str,
    version: &str,
    tree: &str,
    cache: &Path,
    metadata: &serde_json::Value,
) -> Result<serde_json::Value, VerifiedRustError> {
    if !valid_oid(tree) {
        return Err(reject("invalid reviewed tree pin"));
    }
    let (_url, rev, mutable_selector) = parse_lock_source(source)?;
    let packages = metadata
        .get("packages")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| reject("Cargo metadata missing packages"))?;
    let matches = packages
        .iter()
        .filter(|p| p["name"] == name && p["version"] == version && p["source"] == source)
        .collect::<Vec<_>>();
    if matches.len() != 1 {
        return Err(reject(
            "Git package missing or ambiguous in resolved Cargo metadata",
        ));
    }
    let path = matches[0]["manifest_path"]
        .as_str()
        .ok_or_else(|| reject("missing Git manifest path"))?;
    let parts = path
        .strip_prefix("/tmp/cargo/git/checkouts/")
        .ok_or_else(|| reject("resolved Git source is not in mounted Cargo checkouts"))?
        .split('/')
        .collect::<Vec<_>>();
    if parts.len() < 3
        || parts.len() > 8
        || parts.last() != Some(&"Cargo.toml")
        || !parts.iter().all(|s| safe_part(s))
        || !rev.starts_with(parts[1])
        || parts[1].len() < 7
    {
        return Err(reject("invalid Cargo Git checkout path"));
    }
    let mut checkout = cache.to_path_buf();
    for segment in ["checkouts", parts[0], parts[1]] {
        checkout.push(segment);
        let meta = fs::symlink_metadata(&checkout)?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(reject("symlinked Git cache directory"));
        }
    }
    // Use independent tree pin and the actual bytes from the exact checkout
    // identified by Cargo. Reject extra/modified files, submodules and links.
    let git_dir = fs::symlink_metadata(checkout.join(".git"))?;
    if !git_dir.is_dir() || git_dir.file_type().is_symlink() {
        return Err(reject("regular Git metadata directory required"));
    }
    if git_read(&checkout, &["rev-parse", "--verify", "HEAD^{commit}"])? != rev
        || git_read(&checkout, &["rev-parse", "--verify", "HEAD^{tree}"])? != tree
    {
        return Err(reject(
            "Git cache commit/tree differs from independently reviewed pin",
        ));
    }
    let listing = git_read(&checkout, &["ls-tree", "-r", tree])?;
    let mut expected = BTreeSet::new();
    let mut actual = BTreeSet::new();
    let mut bytes = 0;
    actual_files(&checkout, &checkout, 0, &mut actual, &mut bytes)?;
    for line in listing.lines() {
        let (prefix, path) = line
            .split_once('\t')
            .ok_or_else(|| reject("invalid Git tree listing"))?;
        let fields = prefix.split_whitespace().collect::<Vec<_>>();
        if fields.len() != 3
            || !matches!(fields[0], "100644" | "100755")
            || fields[1] != "blob"
            || !valid_oid(fields[2])
            || !path.split('/').all(safe_part)
            || !expected.insert(path.to_owned())
            || !actual.contains(path)
        {
            return Err(reject("unsupported or missing reviewed Git tree entry"));
        }
        if tracked_blob_matches(&checkout, rev, path)? != fields[2] {
            return Err(reject("cached Git blob differs"));
        }
    }
    if expected.is_empty() || expected != actual {
        return Err(reject(
            "cached Git checkout file inventory differs from reviewed tree",
        ));
    }
    let manifest = parts[2..].join("/");
    if !expected.contains(&manifest) {
        return Err(reject("resolved manifest absent from reviewed tree"));
    }
    Ok(
        serde_json::json!({"package":name,"version":version,"source":source,"commit":rev,"reviewed_tree":tree,"matched_files":expected.len(),"mutable_manifest_selector":mutable_selector}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn git_lock_source_requires_full_commit_and_safe_selector() {
        let rev = "a".repeat(40);
        let exact = format!("git+https://github.com/example/repo.git?rev={rev}#{rev}");
        let branch = format!("git+https://github.com/example/repo?branch=main#{rev}");
        assert!(!parse_lock_source(&exact).unwrap().2);
        assert!(parse_lock_source(&branch).unwrap().2);
        for source in [
            "git+https://github.com/example/repo.git?branch=main#aaaaaaa".into(),
            format!("git+https://github.com/example/repo?rev=aaaaaaa#{rev}"),
            "git+https://github.com/example/repo?branch=../main#aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            format!("git+https://github.com/example/repo?tag=v1#{rev}"),
            format!("git+file:///tmp/repo?rev={rev}#{rev}"),
        ] {
            assert!(parse_lock_source(&source).is_err(), "{source}");
        }
    }

    #[test]
    fn git_provenance_refuses_manifest_path_escape() {
        let rev = "a".repeat(40);
        let tree = "b".repeat(40);
        let valid = format!("git+https://github.com/example/repo.git?rev={rev}#{rev}");
        let metadata = serde_json::json!({"packages":[{"name":"example","version":"1.0.0","source":valid,"manifest_path":"/tmp/cargo/git/checkouts/repo-123/aaaaaaa/../../Cargo.toml"}]});
        let err = verify_git_package(
            &valid,
            "example",
            "1.0.0",
            &tree,
            Path::new("unused"),
            &metadata,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("invalid Cargo Git checkout path"), "{err}");
    }
}
