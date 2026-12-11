//! Locked npm and Go package artifacts. No host package installation.
use super::*;
use sha2::Sha512;

pub(super) struct Plan {
    files: BTreeMap<String, Vec<u8>>,
    archives: BTreeMap<String, String>,
    sha512: bool,
}

fn valid_rel(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 512
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.starts_with('-')
                && !part.ends_with('.')
                && !part.ends_with(' ')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.@!+-".contains(&b))
        })
}
fn hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn b64_to_hex(value: &str) -> Option<String> {
    // Strict standard base64, exactly 64 bytes for SHA-512.
    let input = value.strip_prefix("sha512-")?.as_bytes();
    if input.len() != 88 || &input[86..] != b"==" {
        return None;
    }
    let mut out = Vec::new();
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut acc = 0u32;
    let mut bits = 0usize;
    for ch in &input[..86] {
        let digit = alphabet.iter().position(|x| x == ch)? as u32;
        acc = (acc << 6) | digit;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    if out.len() != 64 || acc & 0xf != 0 {
        return None;
    }
    Some(
        out.iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(""),
    )
}
fn npm_name(name: &str) -> bool {
    let parts = name.split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        [name] => atom(name),
        [scope, name] => scope.strip_prefix('@').is_some_and(atom) && atom(name),
        _ => false,
    }
}
fn npm_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("node_modules/") else {
        return false;
    };
    rest.split("/node_modules/").all(npm_name)
}
fn npm_plan(report: &serde_json::Value) -> Result<Plan, PolyglotError> {
    let evidence = &report["evidence"];
    let lock = &evidence["lock"];
    let manifest = &evidence["manifest"];
    if manifest["dependencies"] != report["requirements"]
        || lock["packages"][""]["dependencies"] != report["requirements"]
        || manifest["name"] != "composer-resolution"
        || manifest["private"] != true
        || lock["lockfileVersion"].as_u64() != Some(3)
    {
        return Err(invalid("npm manifest or lock identity mismatch"));
    }
    let lock_rows = lock["packages"]
        .as_object()
        .ok_or_else(|| invalid("missing npm lock package map"))?;
    if lock_rows.len() != rows(report)?.len() + 1 {
        return Err(invalid("npm closure count mismatch"));
    }
    let mut archives = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for row in rows(report)? {
        let path = field(row, "path")?;
        let version = field(row, "version")?;
        let sha = field(row, "archive_sha512")?;
        let integrity = field(row, "integrity")?;
        let item = lock_rows
            .get(path)
            .ok_or_else(|| invalid("npm package absent from lock"))?;
        let resolved = field(item, "resolved")?;
        if !npm_path(path)
            || !atom(version)
            || !hex(sha, 128)
            || b64_to_hex(integrity).as_deref() != Some(sha)
            || !seen.insert(path)
            || item["integrity"] != integrity
            || item["version"] != version
            || !resolved.starts_with("https://registry.npmjs.org/")
            || resolved.contains(['\r', '\n', '\\'])
            || item["link"].as_bool() == Some(true)
            || item["optional"].as_bool() == Some(true)
            || ["os", "cpu", "libc"].iter().any(|k| item.get(*k).is_some())
        {
            return Err(invalid(
                "unsafe, optional, platform-specific or unlocked npm archive",
            ));
        }
        archives.insert(
            format!(
                "_cacache/content-v2/sha512/{}/{}/{}",
                &sha[..2],
                &sha[2..4],
                &sha[4..]
            ),
            sha.into(),
        );
    }
    let mut files = BTreeMap::new();
    files.insert("package.json".into(), serde_json::to_vec_pretty(manifest)?);
    files.insert("package-lock.json".into(), serde_json::to_vec_pretty(lock)?);
    Ok(Plan {
        files,
        archives,
        sha512: true,
    })
}
fn go_plan(report: &serde_json::Value) -> Result<Plan, PolyglotError> {
    let evidence = &report["evidence"];
    let gomod = field(evidence, "go_mod")?;
    let gosum = field(evidence, "go_sum")?;
    if gomod.len() > 64 * 1024
        || !gomod.starts_with("module composer.invalid/resolution\n")
        || gomod.lines().any(|line| {
            matches!(
                line.split_whitespace().next(),
                Some("replace" | "exclude" | "toolchain" | "tool")
            )
        })
        || !digest(field(evidence, "go_sum_sha256")?)
        || format!("{:x}", Sha256::digest(gosum.as_bytes())) != field(evidence, "go_sum_sha256")?
    {
        return Err(invalid("invalid resolved Go module lock"));
    }
    let mut modules = BTreeSet::new();
    let mut archive_requirements = BTreeSet::new();
    for row in rows(report)? {
        let name = field(row, "name")?;
        let version = field(row, "version")?;
        let sum = field(row, "sum")?;
        let modsum = field(row, "go_mod_sum")?;
        if !valid_rel(name)
            || !name.contains('/')
            || !atom(version)
            || !sum.starts_with("h1:")
            || !modsum.starts_with("h1:")
            || !gosum
                .lines()
                .any(|l| l == format!("{name} {version} {sum}"))
            || !gosum
                .lines()
                .any(|l| l == format!("{name} {version}/go.mod {modsum}"))
            || !modules.insert(format!("{name} {version}"))
        {
            return Err(invalid("invalid Go module identity or checksum"));
        }
        let escape = |s: &str| -> String {
            s.chars()
                .flat_map(|c| {
                    if c.is_ascii_uppercase() {
                        vec!['!', c.to_ascii_lowercase()]
                    } else {
                        vec![c]
                    }
                })
                .collect()
        };
        for ext in ["mod", "info", "zip"] {
            archive_requirements.insert(format!("{}/@v/{}.{}", escape(name), escape(version), ext));
        }
    }
    let mut archives = BTreeMap::new();
    let mut casefold = BTreeSet::new();
    let inventory = evidence["proxy_files"]
        .as_object()
        .ok_or_else(|| invalid("missing Go proxy artifacts"))?;
    if inventory.is_empty() || inventory.len() > 512 {
        return Err(invalid("Go proxy file bound"));
    }
    for (path, value) in inventory {
        let sha = value
            .as_str()
            .ok_or_else(|| invalid("invalid proxy digest"))?;
        if !valid_rel(path)
            || !path.contains("/@v/")
            || ![".mod", ".info", ".zip"].iter().any(|s| path.ends_with(s))
            || !digest(sha)
            || !casefold.insert(path.to_ascii_lowercase())
        {
            return Err(invalid("unsafe Go proxy file identity"));
        }
        archives.insert(path.clone(), sha.into());
    }
    if archive_requirements
        .iter()
        .any(|p| !archives.contains_key(p))
    {
        return Err(invalid("Go selected module archive closure incomplete"));
    }
    let mut files = BTreeMap::new();
    files.insert("go.mod".into(), gomod.as_bytes().to_vec());
    files.insert("go.sum".into(), gosum.as_bytes().to_vec());
    files.insert(
        "modules.txt".into(),
        (modules.into_iter().collect::<Vec<_>>().join("\n") + "\n").into_bytes(),
    );
    Ok(Plan {
        files,
        archives,
        sha512: false,
    })
}
pub(super) fn plan(report: &serde_json::Value) -> Result<Plan, PolyglotError> {
    match field(report, "ecosystem")? {
        "npm" => npm_plan(report),
        "go" => go_plan(report),
        _ => Err(invalid("unsupported module archive ecosystem")),
    }
}
fn safe_read(root: &Path, relative: &str) -> Result<Vec<u8>, PolyglotError> {
    // All archive parents must be plain directories, not junctions/symlinks.
    let mut current = root.to_path_buf();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        current.push(part);
        if parts.peek().is_some() {
            let meta = fs::symlink_metadata(&current)?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(invalid("archive junction refused"));
                }
            }
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err(invalid("archive directory link refused"));
            }
        }
    }
    regular(&current, MAX_FILE)
}
fn check_bytes(plan: &Plan, bytes: &[u8], expected: &str) -> bool {
    if plan.sha512 {
        format!("{:x}", Sha512::digest(bytes)) == expected
    } else {
        format!("{:x}", Sha256::digest(bytes)) == expected
    }
}
pub(super) fn stage(plan: &Plan, cache: &Path, root: &Path) -> Result<(), PolyglotError> {
    for (file, bytes) in &plan.files {
        fs::write(root.join(file), bytes)?;
    }
    let staged = root.join("archives");
    fs::create_dir(&staged)?;
    let mut total = 0u64;
    for (path, sha) in &plan.archives {
        let bytes = safe_read(cache, path)?;
        total += bytes.len() as u64;
        if total > MAX_TOTAL || !check_bytes(plan, &bytes, sha) {
            return Err(invalid("module archive digest or size mismatch"));
        }
        let dest = staged.join(path);
        fs::create_dir_all(
            dest.parent()
                .ok_or_else(|| invalid("archive parent missing"))?,
        )?;
        fs::write(dest, bytes)?;
    }
    Ok(())
}
pub(super) fn validate(plan: &Plan, root: &Path) -> Result<(), PolyglotError> {
    let mut total = 0u64;
    for (file, expected) in &plan.files {
        if regular(&root.join(file), 1024 * 1024)? != *expected {
            return Err(invalid("module lock changed"));
        }
    }
    let archive_root = root.join("archives");
    let meta = fs::symlink_metadata(&archive_root)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(invalid("archive root reparse point refused"));
        }
    }
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(invalid("unsafe archive root"));
    }
    // No extra cache file can enter an offline resolver.
    let mut stack = vec![archive_root.clone()];
    let mut found = BTreeSet::new();
    let mut visited = 0usize;
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            visited += 1;
            if visited > 8192 {
                return Err(invalid("archive inventory bound"));
            }
            let meta = fs::symlink_metadata(entry.path())?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(invalid("archive reparse point refused"));
                }
            }
            if meta.file_type().is_symlink() {
                return Err(invalid("archive link refused"));
            }
            if meta.is_dir() {
                stack.push(entry.path());
                continue;
            }
            let path = entry.path();
            let rel = path
                .strip_prefix(&archive_root)
                .map_err(|_| invalid("archive escaped root"))?
                .to_str()
                .ok_or_else(|| invalid("archive path UTF8"))?
                .replace('\\', "/");
            let sha = plan
                .archives
                .get(&rel)
                .ok_or_else(|| invalid("unreviewed archive file"))?;
            let bytes = regular(&path, MAX_FILE)?;
            total += bytes.len() as u64;
            if total > MAX_TOTAL || !check_bytes(plan, &bytes, sha) || !found.insert(rel) {
                return Err(invalid("staged archive digest mismatch"));
            }
        }
    }
    if found.len() != plan.archives.len() {
        return Err(invalid("missing archive file"));
    }
    Ok(())
}
pub(super) fn runtime_script(language: SourceLanguage) -> Result<String, PolyglotError> {
    match language {
        SourceLanguage::JavaScript | SourceLanguage::TypeScript => {
            let prefix = r#"set -eu; mkdir -p /tmp/npm-work/source /tmp/npm-cache; cp -R /deps/archives/. /tmp/npm-cache/; cp /deps/package.json /deps/package-lock.json /tmp/npm-work/; cp -R /input/. /tmp/npm-work/source/; test -z "$(find /tmp/npm-work/source -name node_modules -print -quit)"; cd /tmp/npm-work; export NPM_CONFIG_USERCONFIG=/tmp/empty-user.npmrc NPM_CONFIG_GLOBALCONFIG=/tmp/empty-global.npmrc; npm ci --offline --ignore-scripts --no-audit --no-fund --cache /tmp/npm-cache > /case/dependencies.log 2>&1; cmp package-lock.json /deps/package-lock.json; npm ls --all --offline >> /case/dependencies.log 2>&1; "#;
            let exec = if language == SourceLanguage::TypeScript { "node --experimental-strip-types" } else { "node" };
            Ok(format!(r#"{prefix}{exec} "/tmp/npm-work/source/$COMPOSER_ENTRYPOINT" < /request/input.json > /case/output.json 2> /case/stderr.log"#))
        }
        SourceLanguage::Go => Ok(r#"set -eu; mkdir -p /tmp/go-work; cp /deps/go.mod /deps/go.sum /tmp/go-work/; cp "/input/$COMPOSER_ENTRYPOINT" /tmp/go-work/main.go; cd /tmp/go-work; export GOCACHE=/tmp/go-build GOPATH=/tmp/go GOMODCACHE=/tmp/go-modules GOPROXY=file:///deps/archives GOSUMDB=off GOTOOLCHAIN=local GOWORK=off GOENV=off GOVCS='*:off' CGO_ENABLED=0; go mod download all > /case/dependencies.log 2>&1; go list -m -f '{{if not .Main}}{{.Path}} {{.Version}}{{end}}' all > /tmp/modules-raw; sed '/^$/d' /tmp/modules-raw | LC_ALL=C sort > /tmp/modules; cmp /tmp/modules /deps/modules.txt; go mod verify >> /case/dependencies.log 2>&1; cmp go.mod /deps/go.mod; cmp go.sum /deps/go.sum; go build -mod=readonly -o /tmp/component main.go >> /case/dependencies.log 2>&1; cmp go.mod /deps/go.mod; cmp go.sum /deps/go.sum; /tmp/component < /request/input.json > /case/output.json 2> /case/stderr.log"#.into()),
        _ => Err(invalid("unsupported module runtime")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_sha512_decodes_only_canonical_integrity() {
        let good = format!("sha512-{}AA==", "A".repeat(84));
        assert_eq!(b64_to_hex(&good), Some("0".repeat(128)));
        assert!(b64_to_hex("sha512-not-base64").is_none());
        assert!(!valid_rel("../escape"));
        assert!(!npm_path("node_modules/../../bad"));
        assert!(npm_path("node_modules/@scope/foo/node_modules/bar"));
    }
}
