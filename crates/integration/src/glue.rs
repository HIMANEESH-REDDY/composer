//! Restricted, transactional glue compilation over already reviewed Rust APIs.
use crate::{
    VerifiedRustError,
    registry_provenance::verify_lock_closure,
    reviewed::validate_contract_test,
    strict_workspace::StrictWorkspace,
    verified::{
        copy_bounded_target, docker_build_strict, inspect_local_image_id, nonroot_container_user,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlueType {
    U64,
    Usize,
    Bool,
    F64,
    Str,
}
impl GlueType {
    fn rust(self) -> &'static str {
        match self {
            Self::U64 => "u64",
            Self::Usize => "usize",
            Self::Bool => "bool",
            Self::F64 => "f64",
            Self::Str => "&str",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlueApi {
    pub name: String,
    pub args: Vec<GlueType>,
    pub returns: GlueType,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlueContract {
    pub function: String,
    pub args: Vec<GlueType>,
    pub returns: GlueType,
    pub apis: Vec<GlueApi>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GlueExpr {
    Input {
        index: usize,
    },
    Call {
        api: String,
        args: Vec<GlueExpr>,
    },
    Add {
        left: Box<GlueExpr>,
        right: Box<GlueExpr>,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlueOptions {
    pub target: PathBuf,
    pub output: PathBuf,
    pub registry_cache: PathBuf,
    pub contract_test: PathBuf,
    pub archive_pins: BTreeMap<String, String>,
    pub license_reviewed: bool,
    pub contract: GlueContract,
}
fn reject(s: impl Into<String>) -> VerifiedRustError {
    VerifiedRustError::Unsafe(s.into())
}
fn identifier(s: &str) -> bool {
    // Only lower-case ASCII identifiers; no paths, escapes or raw identifiers.
    s.len() <= 64
        && s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && ![
            "as",
            "break",
            "const",
            "continue",
            "crate",
            "else",
            "enum",
            "extern",
            "false",
            "fn",
            "for",
            "if",
            "impl",
            "in",
            "let",
            "loop",
            "match",
            "mod",
            "move",
            "mut",
            "pub",
            "ref",
            "return",
            "self",
            "static",
            "struct",
            "super",
            "trait",
            "true",
            "type",
            "unsafe",
            "use",
            "where",
            "while",
            "async",
            "await",
            "dyn",
            "gen",
            "try",
            "union",
            "abstract",
            "become",
            "box",
            "do",
            "final",
            "macro",
            "override",
            "priv",
            "typeof",
            "unsized",
            "virtual",
            "yield",
            "reserved",
            "try",
            "macro_rules",
        ]
        .contains(&s)
}
pub fn render_glue(contract: &GlueContract, expr: &GlueExpr) -> Result<String, VerifiedRustError> {
    if !identifier(&contract.function)
        || contract.args.len() > 8
        || contract.returns == GlueType::Str
        || contract.apis.is_empty()
        || contract.apis.len() > 32
    {
        return Err(reject("invalid glue contract"));
    }
    let mut names = BTreeSet::new();
    for a in &contract.apis {
        if !identifier(&a.name)
            || a.name == contract.function
            || a.args.len() > 8
            || a.returns == GlueType::Str
            || !names.insert(&a.name)
        {
            return Err(reject("invalid or duplicate reviewed API"));
        }
    }
    fn emit(
        c: &GlueContract,
        e: &GlueExpr,
        depth: usize,
        count: &mut usize,
        calls: &mut usize,
    ) -> Result<(GlueType, String), VerifiedRustError> {
        *count += 1;
        if depth > 8 || *count > 64 {
            return Err(reject("glue expression exceeds bounds"));
        }
        match e {
            GlueExpr::Input { index } => Ok((
                *c.args.get(*index).ok_or_else(|| reject("unknown input"))?,
                format!("arg{index}"),
            )),
            GlueExpr::Call { api, args } => {
                let a = c
                    .apis
                    .iter()
                    .find(|a| &a.name == api)
                    .ok_or_else(|| reject("unapproved API"))?;
                if a.args.len() != args.len() {
                    return Err(reject("wrong API arity"));
                }
                let mut code = Vec::new();
                for (arg, t) in args.iter().zip(&a.args) {
                    let (actual, src) = emit(c, arg, depth + 1, count, calls)?;
                    if actual != *t {
                        return Err(reject("API argument type mismatch"));
                    }
                    code.push(src);
                }
                *calls += 1;
                Ok((a.returns, format!("crate::{}({})", a.name, code.join(", "))))
            }
            GlueExpr::Add { left, right } => {
                let (lt, l) = emit(c, left, depth + 1, count, calls)?;
                let (rt, r) = emit(c, right, depth + 1, count, calls)?;
                if lt != rt || !matches!(lt, GlueType::U64 | GlueType::Usize | GlueType::F64) {
                    return Err(reject("addition type mismatch"));
                }
                Ok((lt, format!("({l} + {r})")))
            }
        }
    }
    let (mut count, mut calls) = (0, 0);
    let (ty, body) = emit(contract, expr, 0, &mut count, &mut calls)?;
    if ty != contract.returns || calls == 0 {
        return Err(reject(
            "glue must call an approved API and return the required type",
        ));
    }
    let params = contract
        .args
        .iter()
        .enumerate()
        .map(|(i, t)| format!("arg{i}: {}", t.rust()))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "\npub fn {}({params}) -> {} {{ {body} }}\n",
        contract.function,
        contract.returns.rust()
    ))
}
fn bytes(path: &Path, max: u64) -> Result<Vec<u8>, VerifiedRustError> {
    let m = fs::symlink_metadata(path)?;
    if !m.file_type().is_file() || m.len() > max {
        return Err(reject("unsafe glue input file"));
    }
    Ok(fs::read(path)?)
}
fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn absent(p: &Path) -> bool {
    matches!(fs::symlink_metadata(p),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
}
pub fn verify_glue(o: &GlueOptions, e: &GlueExpr) -> Result<serde_json::Value, VerifiedRustError> {
    if !o.license_reviewed {
        return Err(VerifiedRustError::ReviewRequired);
    }
    let generated = render_glue(&o.contract, e)?;
    let source = o.target.canonicalize()?;
    let layout = StrictWorkspace::load(&source, None)?;
    if layout.is_workspace {
        return Err(reject(
            "glue currently supports standalone Rust libraries only",
        ));
    }
    // Glue accepts registry pins only, not reviewed Git checkout/tree pins.
    // Refuse even unused Git patches before Cargo can resolve or compile them.
    crate::strict_workspace::verify_reviewed_git_patches(
        &source,
        &source.join("Cargo.lock"),
        None,
    )?;
    let name = o
        .output
        .file_name()
        .ok_or_else(|| reject("output name missing"))?;
    let output = o
        .output
        .parent()
        .ok_or_else(|| reject("output parent missing"))?
        .canonicalize()?
        .join(name);
    // On Windows use case-insensitive comparison for canonical paths.
    let overlap = |a: &Path, b: &Path| {
        #[cfg(windows)]
        {
            let a = a.to_string_lossy().to_lowercase();
            let b = b.to_string_lossy().to_lowercase();
            Path::new(&a).starts_with(Path::new(&b))
        }
        #[cfg(not(windows))]
        {
            a.starts_with(b)
        }
    };
    if !absent(&output) || overlap(&output, &source) || overlap(&source, &output) {
        return Err(reject("output must be new and outside original target"));
    }
    validate_contract_test(&source, &o.contract_test, &o.contract.function)?;
    let contract = bytes(&source.join(&o.contract_test), 128 * 1024)?;
    let manifest = bytes(&source.join("Cargo.toml"), 1024 * 1024)?;
    let lock = bytes(&source.join("Cargo.lock"), 4 * 1024 * 1024)?;
    let lib = bytes(&source.join("src/lib.rs"), 4 * 1024 * 1024)?;
    let closure = verify_lock_closure(
        &source.join("Cargo.lock"),
        &o.registry_cache,
        &layout.local_names,
        &o.archive_pins,
        None,
    )?;
    let scratch = output
        .parent()
        .unwrap()
        .join(format!(".composer-glue-{}.tmp", Uuid::new_v4()));
    fs::create_dir(&scratch)?;
    let result = (|| {
        let staged = scratch.join("staged");
        let results = scratch.join("results");
        fs::create_dir(&staged)?;
        fs::create_dir(&results)?;
        copy_bounded_target(&source, &staged)?;
        // Preserve the earlier integration evidence, not only its executable code.
        for name in [
            "composer-contract-batch-evidence.json",
            "composer-upstream-crate-evidence.json",
            "composer-cargo-lock-graph.json",
            "composer-upstream-recovery-evidence.json",
        ] {
            let p = source.join(name);
            if !absent(&p) {
                fs::write(staged.join(name), bytes(&p, 8 * 1024 * 1024)?)?;
            }
        }
        let mut updated = lib.clone();
        updated.extend_from_slice(generated.as_bytes());
        fs::write(staged.join("src/lib.rs"), &updated)?;
        if bytes(&staged.join(&o.contract_test), 128 * 1024)? != contract
            || bytes(&staged.join("Cargo.toml"), 1024 * 1024)? != manifest
            || bytes(&staged.join("Cargo.lock"), 4 * 1024 * 1024)? != lock
        {
            return Err(reject("staged inputs changed"));
        }
        let image = inspect_local_image_id()?;
        let user = nonroot_container_user()?;
        let logs = docker_build_strict(
            &staged,
            &results,
            &o.registry_cache,
            None,
            &image,
            &user,
            false,
        )?;
        if bytes(&results.join("Cargo.lock"), 4 * 1024 * 1024)? != lock
            || verify_lock_closure(
                &results.join("Cargo.lock"),
                &o.registry_cache,
                &layout.local_names,
                &o.archive_pins,
                None,
            )? != closure
        {
            return Err(reject("dependency closure changed"));
        }
        if bytes(&source.join(&o.contract_test), 128 * 1024)? != contract
            || bytes(&staged.join(&o.contract_test), 128 * 1024)? != contract
            || bytes(&source.join("src/lib.rs"), 4 * 1024 * 1024)? != lib
            || bytes(&source.join("Cargo.toml"), 1024 * 1024)? != manifest
            || bytes(&source.join("Cargo.lock"), 4 * 1024 * 1024)? != lock
        {
            return Err(reject("original inputs changed during verification"));
        }
        let evidence = serde_json::json!({"completed":true,"contract_sha256":hash(&contract),"original_lib_sha256":hash(&lib),"generated_sha256":hash(generated.as_bytes()),"lock_sha256":hash(&lock),"registry_closure":closure,"expression":e,"image_id":image,"log_tail":logs.chars().rev().take(12000).collect::<Vec<_>>().into_iter().rev().collect::<String>()});
        let evidence_path = staged.join("composer-glue-evidence.json");
        if !absent(&evidence_path) || !absent(&output) {
            return Err(reject("publication path exists"));
        }
        fs::write(evidence_path, serde_json::to_vec_pretty(&evidence)?)?;
        fs::rename(&staged, &output)?;
        Ok(evidence)
    })();
    let _ = fs::remove_dir_all(&scratch);
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    fn contract() -> GlueContract {
        GlueContract {
            function: "combined".into(),
            args: vec![GlueType::Str, GlueType::Str],
            returns: GlueType::Usize,
            apis: vec![GlueApi {
                name: "distance".into(),
                args: vec![GlueType::Str, GlueType::Str],
                returns: GlueType::Usize,
            }],
        }
    }
    fn call() -> GlueExpr {
        GlueExpr::Call {
            api: "distance".into(),
            args: vec![GlueExpr::Input { index: 0 }, GlueExpr::Input { index: 1 }],
        }
    }
    #[test]
    fn glue_rejects_unreviewed_git_patch_before_docker() {
        let root = std::env::temp_dir().join(format!("composer-glue-git-{}", Uuid::new_v4()));
        fs::create_dir_all(root.join("target/src")).unwrap();
        let target = root.join("target");
        fs::write(target.join("Cargo.toml"), "[package]\nname='example'\nversion='0.1.0'\n[patch.crates-io]\nexample_dep={git='https://github.com/example/example_dep',branch='main'}\n").unwrap();
        fs::write(target.join("src/lib.rs"), "").unwrap();
        let output = root.join("published");
        let options = GlueOptions {
            target,
            output: output.clone(),
            registry_cache: root.join("registry"),
            contract_test: "tests/contract.rs".into(),
            archive_pins: Default::default(),
            license_reviewed: true,
            contract: contract(),
        };
        let err = verify_glue(&options, &call()).unwrap_err();
        assert!(
            err.to_string()
                .contains("Git patch requires strict closure and reviewed Git cache"),
            "{err}"
        );
        assert!(!output.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn generates_only_typed_calls() {
        let code = render_glue(
            &contract(),
            &GlueExpr::Add {
                left: Box::new(call()),
                right: Box::new(call()),
            },
        )
        .unwrap();
        assert!(code.contains("crate::distance(arg0, arg1) + crate::distance(arg0, arg1)"));
    }
    #[test]
    fn rejects_unknown_api_wrong_types_and_raw_code() {
        let mut c = contract();
        assert!(render_glue(&c, &GlueExpr::Input { index: 0 }).is_err());
        c.apis[0].name = "std::process::exit".into();
        assert!(render_glue(&c, &call()).is_err());
        assert!(
            serde_json::from_str::<GlueExpr>(r#"{"kind":"input","index":0,"code":"evil"}"#)
                .is_err()
        );
    }
}
