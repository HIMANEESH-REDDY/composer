//! Typed unary library adapters, derived from the existing reviewed library-process bridge.
//! The model selects observed callable IDs, never source code, paths or contracts.
use crate::{
    CompositionModel,
    library_process::{PythonRoots, python_roots},
};
use composer_integration::{
    PolyglotComponent, PolyglotContractCase, PolyglotDependencyRequest, verify_capsule,
};
use composer_intelligence::{CapsuleFile, SourceLanguage};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryScalar {
    Text,
    Integer,
    Boolean,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryProcessInterface {
    pub input: LibraryScalar,
    pub output: LibraryScalar,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    candidate_id: Option<String>,
}
fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !matches!(
            s,
            "constructor" | "prototype" | "main" | "self" | "super" | "crate"
        )
}
fn kind(k: LibraryScalar) -> &'static str {
    match k {
        LibraryScalar::Text => "text",
        LibraryScalar::Integer => "integer",
        LibraryScalar::Boolean => "boolean",
    }
}
fn rust_type(k: LibraryScalar) -> &'static str {
    match k {
        LibraryScalar::Text => "String",
        LibraryScalar::Integer => "i64",
        LibraryScalar::Boolean => "bool",
    }
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn python_module(entry: &str) -> Result<String, String> {
    let parts = entry
        .strip_suffix(".py")
        .ok_or("Python source extension required")?
        .split('/')
        .collect::<Vec<_>>();
    if parts.is_empty() || parts.len() > 8 || parts.iter().any(|p| !ident(p)) {
        return Err("unsupported Python package module path".into());
    }
    Ok(parts.join("."))
}
fn python_entry(entry: &Path) -> Result<String, String> {
    if !entry
        .components()
        .all(|p| matches!(p, std::path::Component::Normal(_)))
    {
        return Err("unsafe Python module path".into());
    }
    let normalized = entry
        .to_str()
        .ok_or("invalid Python path")?
        .replace('\\', "/");
    python_module(&normalized)?;
    Ok(normalized)
}
fn python(
    entry: &str,
    symbol: &str,
    i: &LibraryProcessInterface,
    plan: Option<&PythonRoots>,
) -> Result<String, String> {
    let legacy_module = python_module(entry)?;
    let (module, roots) = if let Some(plan) = plan {
        (plan.module.as_str(), plan.roots.clone())
    } else {
        // Standalone renderer tests only; production always supplies a verified plan.
        (legacy_module.as_str(), vec![".".into()])
    };
    if !ident(symbol) {
        return Err("invalid Python callable".into());
    }
    let spec = json!({"entry":entry,"module":module,"roots":roots,"symbol":symbol,"input":kind(i.input),"output":kind(i.output)});
    let spec = serde_json::to_string(&spec.to_string()).map_err(|e| e.to_string())?;
    Ok(format!(
        r#"import json,sys,importlib,pathlib
spec=json.loads({spec})
def valid(v,k):
    return (k=="integer" and type(v) is int and abs(v)<=9007199254740991) or (k=="boolean" and type(v) is bool) or (k=="text" and type(v) is str)
raw=sys.stdin.buffer.read(1048577)
if len(raw)>1048576: raise ValueError("request too large")
req=json.loads(raw)
if not valid(req,spec["input"]): raise ValueError("wrong input type")
root=pathlib.Path(__file__).resolve().parent
p=root/spec["entry"]
# Add only roots derived from the verified capsule, not caller PYTHONPATH.
for relative in reversed(spec["roots"]):
    candidate=(root/relative).resolve()
    if not candidate.is_relative_to(root) or not candidate.is_dir(): raise ValueError("invalid verified package root")
    sys.path.insert(0,str(candidate))
module=importlib.import_module(spec["module"])
if pathlib.Path(module.__file__).resolve()!=p.resolve(): raise ValueError("wrong module origin")
result=getattr(module,spec["symbol"])(req)
if not valid(result,spec["output"]): raise ValueError("wrong result type")
out=json.dumps(result,allow_nan=False,separators=(",",":"))
if len(out.encode())>1048576: raise ValueError("output too large")
print(out)
"#
    ))
}
fn rust(
    crate_key: &str,
    symbol: &str,
    i: &LibraryProcessInterface,
    borrow: bool,
) -> Result<String, String> {
    if !ident(crate_key) || !ident(symbol) {
        return Err("invalid Rust library identity".into());
    }
    if borrow && !matches!(i.input, LibraryScalar::Text) {
        return Err("only text may be borrowed".into());
    }
    let input = rust_type(i.input);
    let output = rust_type(i.output);
    let arg = if borrow { "input.as_str()" } else { "input" };
    let input_guard = if matches!(i.input, LibraryScalar::Integer) {
        "if !(-9007199254740991..=9007199254740991).contains(&input) { return Err(\"unsafe integer\".into()); }"
    } else {
        ""
    };
    let output_guard = if matches!(i.output, LibraryScalar::Integer) {
        "if !(-9007199254740991..=9007199254740991).contains(&result) { return Err(\"unsafe integer\".into()); }"
    } else {
        ""
    };
    Ok(format!(
        r#"use std::io::{{self,Read}};
fn main() -> Result<(),Box<dyn std::error::Error>> {{
 let mut bytes=Vec::new(); io::stdin().take(1048577).read_to_end(&mut bytes)?;
 if bytes.len()>1048576 {{ return Err("request too large".into()); }}
 let input:{input}=serde_json::from_slice(&bytes)?;
 {input_guard}
 let result:{output}={crate_key}::{symbol}({arg});
 {output_guard}
 let encoded=serde_json::to_vec(&result)?;
 if encoded.len()>1048576 {{ return Err("output too large".into()); }}
 println!("{{}}",std::str::from_utf8(&encoded)?); Ok(())
}}
"#
    ))
}
fn rust_manifest(raw: &str, dep: &PolyglotDependencyRequest) -> Result<(String, String), String> {
    let v: toml::Value = toml::from_str(raw).map_err(|e| e.to_string())?;
    let root = v.as_table().ok_or("invalid upstream manifest")?;
    if root
        .keys()
        .any(|k| !matches!(k.as_str(), "package" | "dependencies" | "features"))
    {
        return Err("unsupported upstream Cargo manifest features, targets or workspace".into());
    }
    let p = root
        .get("package")
        .and_then(|v| v.as_table())
        .ok_or("missing package")?;
    if p.keys().any(|k| {
        !matches!(
            k.as_str(),
            "name"
                | "version"
                | "edition"
                | "license"
                | "description"
                | "authors"
                | "repository"
                | "homepage"
                | "documentation"
                | "readme"
                | "keywords"
                | "categories"
                | "publish"
                | "rust-version"
        )
    }) || p.get("edition").and_then(|v| v.as_str()) != Some("2021")
    {
        return Err("unsupported Cargo package settings or edition".into());
    }
    let name = p
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("missing name")?;
    let key = name.replace('-', "_");
    let version = p
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or("missing version")?;
    if !ident(&key)
        || key == "serde_json"
        || !version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c))
    {
        return Err("unsafe package identity".into());
    }
    let original = root.get("dependencies").and_then(|d| d.as_table());
    for (n, req) in original.into_iter().flatten() {
        let value = dep
            .requirements
            .get(n)
            .ok_or("missing original Cargo dependency")?;
        let expected = if value.starts_with('{') {
            serde_json::from_str::<serde_json::Value>(value).map_err(|e| e.to_string())?
        } else {
            json!(value)
        };
        if serde_json::to_value(req).map_err(|e| e.to_string())? != expected {
            return Err("reviewed Rust adapter dependency changes upstream constraint".into());
        }
    }
    if dep.ecosystem != "cargo"
        || !dep.reviewed_local_cache
        || !dep.requirements.get("serde_json").is_some_and(|s| {
            s.starts_with('=') && s[1..].chars().all(|c| c.is_ascii_digit() || c == '.')
        })
        || dep
            .requirements
            .keys()
            .any(|n| n != "serde_json" && !original.is_some_and(|o| o.contains_key(n)))
    {
        return Err(
            "adapter requires exact reviewed serde_json and unchanged original dependencies".into(),
        );
    }
    let mut out = format!(
        "[package]\nname = {}\nversion = {}\nedition = \"2021\"\npublish = false\n[dependencies]\n",
        json!(name),
        json!(version)
    );
    if let Some(msrv) = p.get("rust-version") {
        let msrv = msrv.as_str().ok_or("invalid rust-version")?;
        // Retain the source MSRV; never silently discard it.
        out = out.replacen(
            "[dependencies]",
            &format!("rust-version = {}\n[dependencies]", json!(msrv)),
            1,
        );
    }
    for (n, v) in &dep.requirements {
        if v.starts_with('{') {
            let fields: std::collections::BTreeMap<String, serde_json::Value> =
                serde_json::from_str(v).map_err(|e| e.to_string())?;
            if fields.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "version" | "features" | "default-features" | "optional"
                )
            }) {
                return Err("unsupported dependency feature table".into());
            }
            let version = fields
                .get("version")
                .and_then(|v| v.as_str())
                .ok_or("feature table requires version")?;
            if version.is_empty() {
                return Err("empty feature table version".into());
            }
            let mut parts = vec![format!("version = {}", json!(version))];
            if let Some(f) = fields.get("features") {
                let features = f.as_array().ok_or("invalid features")?;
                if features.iter().any(|v| !v.is_string()) {
                    return Err("invalid feature name".into());
                }
                parts.push(format!("features = {}", f));
            }
            if let Some(f) = fields.get("default-features") {
                let enabled = f.as_bool().ok_or("invalid default-features")?;
                parts.push(format!("default-features = {enabled}"));
            }
            if let Some(f) = fields.get("optional") {
                let enabled = f.as_bool().ok_or("invalid optional flag")?;
                parts.push(format!("optional = {enabled}"));
            }
            out.push_str(&format!("{} = {{ {} }}\n", json!(n), parts.join(", ")));
        } else {
            out.push_str(&format!("{} = {}\n", json!(n), json!(v)));
        }
    }
    if let Some(features) = root.get("features") {
        let features = features.as_table().ok_or("invalid root feature graph")?;
        out.push_str("\n[features]\n");
        for (name, members) in features {
            let members = members.as_array().ok_or("invalid feature member list")?;
            if members.iter().any(|v| !v.is_str()) {
                return Err("invalid feature member".into());
            }
            out.push_str(&format!(
                "{} = {}\n",
                json!(name),
                serde_json::to_value(members).map_err(|e| e.to_string())?
            ));
        }
    }
    Ok((key, out))
}

pub(crate) fn api_matches_interface(
    api: &composer_integration::PublicUnaryApi,
    language: SourceLanguage,
    interface: &LibraryProcessInterface,
) -> bool {
    match language {
        SourceLanguage::Python => {
            (api.input == "unknown" || api.input == kind(interface.input))
                && (api.output == "unknown" || api.output == kind(interface.output))
        }
        SourceLanguage::Rust => {
            (api.input == rust_type(interface.input)
                || (matches!(interface.input, LibraryScalar::Text)
                    && matches!(api.input.as_str(), "&str" | "AsRef<str>" | "AsRef<[u8]>")))
                && api.output == rust_type(interface.output)
        }
        _ => false,
    }
}
fn validate_python_project(
    raw: &str,
    dep: Option<&PolyglotDependencyRequest>,
) -> Result<(), String> {
    let doc: toml::Value = toml::from_str(raw).map_err(|e| e.to_string())?;
    let project = doc
        .get("project")
        .and_then(|p| p.as_table())
        .ok_or("only static PEP 621 project metadata is supported")?;
    if project.get("dynamic").is_some_and(|v| {
        v.as_array().is_none_or(|a| {
            a.iter()
                .any(|v| matches!(v.as_str(), Some("dependencies" | "optional-dependencies")))
        })
    }) {
        return Err("dynamic Python dependency metadata is unsupported".into());
    }
    let deps = match project.get("dependencies") {
        Some(v) => v.as_array().ok_or("invalid Python dependencies")?.clone(),
        None => vec![],
    };
    let normalize = |s: &str| s.to_ascii_lowercase().replace(['_', '.'], "-");
    let mut expected = std::collections::BTreeMap::new();
    for req in deps {
        let raw = req.as_str().ok_or("invalid Python dependency")?;
        if raw.contains([';', '@', '[', ']']) {
            return Err("conditional, URL and extra dependencies require separate review".into());
        }
        let split = raw
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
            .unwrap_or(raw.len());
        let (name, version) = raw.split_at(split);
        if name.is_empty()
            || expected
                .insert(
                    normalize(name),
                    version
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect::<String>(),
                )
                .is_some()
        {
            return Err("duplicate or invalid Python dependency".into());
        }
    }
    let actual = if let Some(dep) = dep {
        if dep.ecosystem != "python" || !dep.reviewed_local_cache {
            return Err("Python wheel closure requires explicit review".into());
        }
        let mut actual = std::collections::BTreeMap::new();
        for (name, version) in &dep.requirements {
            if actual
                .insert(
                    normalize(name),
                    version
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect::<String>(),
                )
                .is_some()
            {
                return Err("duplicate canonical Python dependency".into());
            }
        }
        actual
    } else {
        Default::default()
    };
    if actual != expected {
        return Err(
            "reviewed Python dependency constraints differ from pinned project metadata".into(),
        );
    }
    Ok(())
}
pub(crate) struct UnaryLibraryRequest<'a> {
    pub original: &'a Path,
    pub derived: &'a Path,
    pub entry: &'a Path,
    pub language: SourceLanguage,
    pub symbols: &'a [String],
    pub selected_api: Option<&'a composer_integration::PublicUnaryApi>,
    pub interface: &'a LibraryProcessInterface,
    pub purpose: &'a str,
    pub image: &'a str,
    pub cases: &'a [PolyglotContractCase],
    pub dependency: Option<&'a PolyglotDependencyRequest>,
}

pub(crate) fn prepare_library_process(
    model: &dyn CompositionModel,
    request: UnaryLibraryRequest<'_>,
) -> Result<PolyglotComponent, String> {
    let UnaryLibraryRequest {
        original,
        derived,
        entry,
        language,
        symbols,
        selected_api,
        interface,
        purpose,
        image,
        cases,
        dependency,
    } = request;
    let verified = verify_capsule(original).map_err(|e| e.to_string())?;
    let mut manifest = verified.manifest.clone();
    if !manifest
        .included_source_files
        .contains(&entry.to_path_buf())
        || cases.is_empty()
    {
        return Err("verified library source and independent cases required".into());
    }
    let names = symbols
        .iter()
        .filter(|s| ident(s))
        .cloned()
        .collect::<BTreeSet<_>>();
    if names.is_empty() || names.len() > 16 {
        return Err("unsupported bounded callable inventory".into());
    }
    let mut python_plan = None;
    let rust_plan = if language == SourceLanguage::Rust {
        if entry != Path::new("src/lib.rs") {
            return Err("root Rust library required".into());
        }
        let dep = dependency.ok_or("reviewed Cargo closure required for Rust JSON adapter")?;
        let item = manifest
            .files
            .iter()
            .find(|f| {
                f.file_kind == "dependency_manifest"
                    && f.source_path.as_deref() == Some(Path::new("Cargo.toml"))
            })
            .ok_or("missing verified Cargo.toml")?;
        let raw = fs::read_to_string(verified.root.join(&item.capsule_path))
            .map_err(|e| e.to_string())?;
        Some(rust_manifest(&raw, dep)?)
    } else if language == SourceLanguage::Python {
        let path = python_entry(entry)?;
        python_plan = Some(python_roots(&manifest, &path)?);
        for project in manifest
            .files
            .iter()
            .filter(|f| f.file_kind == "dependency_manifest")
        {
            let Some(path) = project.source_path.as_deref() else {
                return Err("missing verified dependency manifest identity".into());
            };
            let nested = path.parent().is_some_and(|p| !p.as_os_str().is_empty());
            if path.file_name().and_then(|n| n.to_str()) == Some("pyproject.toml") {
                let raw = fs::read_to_string(verified.root.join(&project.capsule_path))
                    .map_err(|e| e.to_string())?;
                // Existing provisioner supports only the root project closure.
                // Nested static projects must be dependency-free until a separate
                // multi-manifest dependency review/provisioner is implemented.
                validate_python_project(&raw, if nested { None } else { dependency })?;
            } else if nested
                && matches!(
                    path.file_name().and_then(|n| n.to_str()),
                    Some("setup.py" | "setup.cfg" | "requirements.txt")
                )
            {
                return Err("nested Python dependency manifests require separate review".into());
            }
        }
        None
    } else {
        return Err("unary library synthesis currently supports Python and Rust".into());
    };
    let (symbol, borrow) = if let Some(api) = selected_api {
        let path = entry
            .to_str()
            .ok_or("invalid API entrypoint")?
            .replace('\\', "/");
        if api.path != path
            || !names.contains(&api.symbol)
            || !api_matches_interface(api, language, interface)
        {
            return Err("selected API does not match exact reviewed interface".into());
        }
        (
            api.symbol.clone(),
            matches!(api.input.as_str(), "&str" | "AsRef<str>" | "AsRef<[u8]>"),
        )
    } else {
        let mut candidates = Vec::new();
        for name in names {
            candidates.push((name.clone(), false));
            if language == SourceLanguage::Rust && matches!(interface.input, LibraryScalar::Text) {
                candidates.push((name, true));
            }
        }
        let options=candidates.iter().enumerate().map(|(i,(symbol,borrow))|json!({"candidate_id":format!("call-{i}"),"symbol":symbol,"argument":if *borrow{"borrowed text"}else{"value"}})).collect::<Vec<_>>();
        let selected = crate::assisted::retry_json::<Choice, _>(
            model,
            crate::unified_construction::SELECT_STAGE,
            json!({"purpose":purpose,"interface":interface,"candidates":options}),
            |c| {
                let Some(id) = c.candidate_id else {
                    return Ok(None);
                };
                (0..candidates.len())
                    .find(|i| id == format!("call-{i}"))
                    .map(Some)
                    .ok_or("invalid library callable selection".into())
            },
        )?
        .ok_or("model declined library interface")?;
        candidates[selected].clone()
    };
    let (name, code) = match &rust_plan {
        Some((key, _)) => {
            let mut code = rust(key, &symbol, interface, borrow)?;
            if selected_api.is_some_and(|a| a.input == "AsRef<[u8]>") {
                code = code.replace(
                    &format!("{key}::{symbol}(input.as_str())"),
                    &format!("{key}::{symbol}(input.as_bytes())"),
                );
            }
            ("src/main.rs", code)
        }
        None => (
            "composer_library_process.py",
            python(
                &python_entry(entry)?,
                &symbol,
                interface,
                python_plan.as_ref(),
            )?,
        ),
    };
    if manifest.files.iter().any(|f| {
        f.source_path.as_ref().is_some_and(|p| {
            p.to_string_lossy()
                .replace('\\', "/")
                .eq_ignore_ascii_case(name)
        }) || f
            .capsule_path
            .eq_ignore_ascii_case(&format!("source/{name}"))
    }) {
        return Err("generated adapter collision".into());
    }
    fs::create_dir(derived).map_err(|e| e.to_string())?;
    for file in &manifest.files {
        let dest = derived.join(&file.capsule_path);
        fs::create_dir_all(dest.parent().ok_or("invalid capsule path")?)
            .map_err(|e| e.to_string())?;
        fs::copy(verified.root.join(&file.capsule_path), dest).map_err(|e| e.to_string())?;
    }
    if let Some((_, generated)) = &rust_plan {
        let original = manifest
            .files
            .iter_mut()
            .find(|f| {
                f.file_kind == "dependency_manifest"
                    && f.source_path.as_deref() == Some(Path::new("Cargo.toml"))
            })
            .ok_or("missing original manifest")?;
        original.file_kind = "upstream_manifest_evidence".into();
        let rel = "generated/Cargo.toml";
        if manifest
            .files
            .iter()
            .any(|f| f.capsule_path.eq_ignore_ascii_case(rel))
        {
            return Err("generated manifest collision".into());
        }
        fs::create_dir_all(derived.join("generated")).map_err(|e| e.to_string())?;
        fs::write(derived.join(rel), generated).map_err(|e| e.to_string())?;
        manifest.files.push(CapsuleFile {
            source_path: Some("Cargo.toml".into()),
            capsule_path: rel.into(),
            file_kind: "dependency_manifest".into(),
            size_bytes: generated.len() as u64,
            sha256: hash(generated.as_bytes()),
        });
    }
    let rel = format!("source/{name}");
    let dest = derived.join(&rel);
    fs::create_dir_all(dest.parent().ok_or("invalid adapter path")?).map_err(|e| e.to_string())?;
    fs::write(dest, &code).map_err(|e| e.to_string())?;
    manifest.files.push(CapsuleFile {
        source_path: Some(name.into()),
        capsule_path: rel,
        file_kind: "source".into(),
        size_bytes: code.len() as u64,
        sha256: hash(code.as_bytes()),
    });
    manifest.included_source_files.push(name.into());
    let manifest_digest = rust_plan
        .as_ref()
        .map(|(_, m)| hash(m.as_bytes()))
        .unwrap_or_default();
    manifest.capsule_id = format!(
        "library-{}",
        hash(
            format!(
                "{}{}{}",
                verified.verification.manifest_sha256,
                hash(code.as_bytes()),
                manifest_digest
            )
            .as_bytes()
        )
    );
    manifest.boundary_warnings.push(format!("Generated scalar adapter and any transport manifest are derived, not upstream commit content; parent manifest {}",verified.verification.manifest_sha256));
    fs::write(
        derived.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    verify_capsule(derived).map_err(|e| e.to_string())?;
    Ok(PolyglotComponent {
        capsule_root: derived.into(),
        language,
        entrypoint: if rust_plan.is_some() {
            PathBuf::from("Cargo.toml")
        } else {
            name.into()
        },
        runtime_image_id: image.into(),
        contract_cases: cases.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_renderers_and_dependency_guards() {
        let i = LibraryProcessInterface {
            input: LibraryScalar::Text,
            output: LibraryScalar::Text,
        };
        assert!(
            python("library.py", "normalize", &i, None)
                .unwrap()
                .contains("getattr(module,spec")
        );
        assert!(python("../library.py", "normalize", &i, None).is_err());
        assert!(
            python("package/nested/library.py", "normalize", &i, None)
                .unwrap()
                .contains("importlib.import_module")
        );
        assert!(python("package/../library.py", "normalize", &i, None).is_err());
        assert!(
            rust("upstream", "digest", &i, true)
                .unwrap()
                .contains("upstream::digest(input.as_str())")
        );
        assert!(rust("upstream", "digest;evil", &i, true).is_err());
        let mut d = PolyglotDependencyRequest {
            component_index: 0,
            ecosystem: "cargo".into(),
            requirements: std::collections::BTreeMap::from([
                ("serde_json".into(), "=1.0.154".into()),
                ("itoa".into(), "1".into()),
            ]),
            cache: "unused".into(),
            reviewed_local_cache: true,
        };
        let raw = "[package]\nname='some-lib'\nversion='1.0.0'\nedition='2021'\n[dependencies]\nitoa='1'\n";
        assert_eq!(rust_manifest(raw, &d).unwrap().0, "some_lib");
        d.requirements.insert("itoa".into(), "2".into());
        assert!(rust_manifest(raw, &d).is_err());
        d.requirements.insert("itoa".into(), "1".into());
        assert!(
            rust_manifest(&format!("{raw}\n[features]\ndefault=[]"), &d)
                .unwrap()
                .1
                .contains("[features]")
        );
        assert!(rust_manifest(&format!("{raw}\n[workspace]"), &d).is_err());
    }
    #[test]
    #[ignore = "requires immutable local Python Docker image"]
    fn live_unary_split_workspace_checkout() {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        struct Select;
        impl CompositionModel for Select {
            fn complete(&self, _: &str, _: &serde_json::Value) -> Result<String, String> {
                Ok(r#"{"candidate_id":"call-0"}"#.into())
            }
        }
        let root = std::env::temp_dir().join(format!(
            "composer-unary-roots-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = root.join("source");
        for (path, body) in [
            ("LICENSE", "MIT License"),
            (
                "modules/cart/pyproject.toml",
                "[project]\nname='cart'\nversion='1.0'\ndependencies=[]\n",
            ),
            ("modules/cart/src/cart/__init__.py", ""),
            (
                "modules/cart/src/cart/entry.py",
                "from .pricing import subtotal\nfrom rates.tax import tax\ndef total(n: int) -> int:\n    return subtotal(n) + tax(subtotal(n))\n",
            ),
            (
                "modules/cart/src/cart/pricing.py",
                "def subtotal(n):\n    return n * 100 - (50 if n >= 3 else 0)\n",
            ),
            (
                "modules/rates/pyproject.toml",
                "[project]\nname='rates'\nversion='1.0'\ndependencies=[]\n",
            ),
            ("modules/rates/rates/__init__.py", ""),
            (
                "modules/rates/rates/tax.py",
                "def tax(amount):\n    return amount // 10\n",
            ),
        ] {
            let file = source.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, body).unwrap();
        }
        let graph = analyze_repository(&source).unwrap();
        let seed = graph
            .symbols
            .iter()
            .find(|s| s.name == "total")
            .unwrap()
            .id
            .clone();
        let capsule = root.join("capsule");
        let proof = create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "unary-checkout".into(),
                description: "Compute checkout total with volume discount and tax".into(),
                seed_symbol_ids: vec![seed],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        assert!(
            proof
                .manifest
                .included_source_files
                .contains(&PathBuf::from("modules/rates/rates/tax.py"))
        );
        let image = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let cases = [(0, 0), (1, 110), (2, 220), (3, 275), (10, 1045)]
            .into_iter()
            .map(|(n, out)| PolyglotContractCase {
                input: json!(n),
                expected_output: json!(out),
            })
            .collect::<Vec<_>>();
        let component = prepare_library_process(
            &Select,
            UnaryLibraryRequest {
                original: &capsule,
                derived: &root.join("derived"),
                entry: Path::new("modules/cart/src/cart/entry.py"),
                language: SourceLanguage::Python,
                symbols: &["total".into()],
                selected_api: None,
                interface: &LibraryProcessInterface {
                    input: LibraryScalar::Integer,
                    output: LibraryScalar::Integer,
                },
                purpose: "Compute checkout total",
                image: &image,
                cases: &cases,
                dependency: None,
            },
        )
        .unwrap();
        composer_integration::preflight_verified_process_component(
            &component,
            &root.join("preflight"),
        )
        .unwrap();
        let mut incorrect = component.clone();
        incorrect.contract_cases[0].expected_output = json!(1);
        assert!(matches!(
            composer_integration::preflight_verified_process_component(
                &incorrect,
                &root.join("wrong")
            ),
            Err(composer_integration::PolyglotError::OutputMismatch { .. })
        ));
        println!("UNARY_FIXTURE={}", root.display());
    }

    #[test]
    fn python_project_constraints_must_match_review() {
        let raw = "[project]\nname='fixture'\nversion='0.1.0'\ndependencies=['requests==2.32.5']\n";
        let mut dep = PolyglotDependencyRequest {
            component_index: 0,
            ecosystem: "python".into(),
            requirements: std::collections::BTreeMap::from([(
                "requests".into(),
                "==2.32.5".into(),
            )]),
            cache: "unused".into(),
            reviewed_local_cache: true,
        };
        assert!(validate_python_project(raw, Some(&dep)).is_ok());
        assert!(validate_python_project(raw, None).is_err());
        dep.requirements.insert("requests".into(), "==2.0.0".into());
        assert!(validate_python_project(raw, Some(&dep)).is_err());
        assert!(validate_python_project("[project]\ndynamic=['dependencies']", None).is_err());
    }
    #[test]
    #[ignore = "requires pinned Python source fixture, reviewed Cargo cache and immutable Docker images"]
    fn live_generated_unary_library_pipeline() {
        use composer_integration::{
            PolyglotOptions, PolyglotPipelineCase, compose_verified_polyglot_with_dependencies,
        };
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        use std::collections::BTreeMap;
        struct SelectFirst;
        impl CompositionModel for SelectFirst {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                assert!(!input.to_string().contains("expected_output"));
                Ok(r#"{"candidate_id":"call-0"}"#.into())
            }
        }
        let base = PathBuf::from(std::env::var_os("COMPOSER_UNARY_LIBRARY_FIXTURE").unwrap());
        let py = base.join("python");
        let rust_source = base.join("rust");
        let build = |root: &Path, id: &str, symbol: &str| {
            let graph = analyze_repository(root).unwrap();
            let seed = graph
                .symbols
                .iter()
                .find(|s| s.name == symbol)
                .unwrap()
                .id
                .clone();
            let output = base.join(format!("capsule-{id}"));
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: id.into(),
                    description: format!("diagnostic {id}"),
                    seed_symbol_ids: vec![seed],
                    output_dir: output.clone(),
                },
            )
            .unwrap();
            output
        };
        let py_cap = build(&py, "upstream-word-reverse", "reverse");
        let rust_cap = build(&rust_source, "rust-length-fixture", "length");
        let text = LibraryScalar::Text;
        let integer = LibraryScalar::Integer;
        let py_dep = PolyglotDependencyRequest {
            component_index: 0,
            ecosystem: "python".into(),
            requirements: BTreeMap::from([("requests".into(), "==2.32.5".into())]),
            cache: PathBuf::from(std::env::var_os("COMPOSER_UNARY_PYTHON_WHEELHOUSE").unwrap()),
            reviewed_local_cache: true,
        };
        let dep = PolyglotDependencyRequest {
            component_index: 1,
            ecosystem: "cargo".into(),
            requirements: BTreeMap::from([
                ("serde_json".into(), "=1.0.154".into()),
                (
                    "serde".into(),
                    r#"{"version":"=1.0.229","features":["alloc"],"default-features":false,"optional":true}"#
                        .into(),
                ),
            ]),
            cache: PathBuf::from(std::env::var_os("COMPOSER_CARGO_LOCAL_REGISTRY").unwrap()),
            reviewed_local_cache: true,
        };
        // Bind the concrete callable from static inspection instead of allowing
        // a second model choice to drift to another function.
        let py_api = composer_integration::inspect_unary_source(
            "Python",
            "pkg/entry.py",
            &fs::read_to_string(py.join("pkg/entry.py")).unwrap(),
        )
        .into_iter()
        .find(|api| api.symbol == "reverse")
        .unwrap();
        let rust_api = composer_integration::inspect_unary_source(
            "Rust",
            "src/lib.rs",
            &fs::read_to_string(rust_source.join("src/lib.rs")).unwrap(),
        )
        .into_iter()
        .find(|api| api.symbol == "length")
        .unwrap();
        let py_component = prepare_library_process(
            &SelectFirst,
            UnaryLibraryRequest {
                original: &py_cap,
                derived: &base.join("derived-python"),
                entry: Path::new("pkg/entry.py"),
                language: SourceLanguage::Python,
                symbols: &["reverse".into()],
                selected_api: Some(&py_api),
                interface: &LibraryProcessInterface {
                    input: text,
                    output: text,
                },
                purpose: "reverse words",
                image: &std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap(),
                cases: &[PolyglotContractCase {
                    input: json!("red%20blue"),
                    expected_output: json!("blue red"),
                }],
                dependency: Some(&py_dep),
            },
        )
        .unwrap();
        let rust_component = prepare_library_process(
            &SelectFirst,
            UnaryLibraryRequest {
                original: &rust_cap,
                derived: &base.join("derived-rust"),
                entry: Path::new("src/lib.rs"),
                language: SourceLanguage::Rust,
                symbols: &["length".into()],
                selected_api: Some(&rust_api),
                interface: &LibraryProcessInterface {
                    input: text,
                    output: integer,
                },
                purpose: "count bytes of input String",
                image: &std::env::var("COMPOSER_RUST_IMAGE_ID").unwrap(),
                cases: &[PolyglotContractCase {
                    input: json!("abcd"),
                    expected_output: json!(4),
                }],
                dependency: Some(&dep),
            },
        )
        .unwrap();
        assert!(
            verify_capsule(&rust_component.capsule_root)
                .unwrap()
                .manifest
                .files
                .iter()
                .any(|f| f.file_kind == "upstream_manifest_evidence")
        );
        let target = base.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("README.md"), "unchanged").unwrap();
        let options = PolyglotOptions {
            components: vec![py_component, rust_component],
            pipeline_cases: vec![
                PolyglotPipelineCase {
                    input: json!("a%20%20%20%20b"),
                    expected_output: json!(3),
                },
                PolyglotPipelineCase {
                    input: json!("%20alpha%20beta%20"),
                    expected_output: json!(10),
                },
            ],
            target_root: target.clone(),
            output_root: base.join("published"),
            license_reviewed: true,
        };
        let result = compose_verified_polyglot_with_dependencies(&options, &[py_dep, dep]).unwrap();
        assert_eq!(result.pipeline_cases_passed, 2);
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "unchanged"
        );
        println!(
            "Generated adapter diagnostic: exact API binding, pinned Python source, authored feature-gated Rust library, actual root Cargo resolution, AsRef<[u8]> specialization and real Python wheel dependency. 2 component and 2 pipeline cases passed; not requirements-only construction."
        );
    }
}
