//! Deterministic scalar library bridge. Model chooses only enumerated callable
//! identifiers and argument permutations; it never supplies executable code.
use crate::{CompositionModel, ReviewedProcessInterface};
use composer_integration::{ApiScalar, PolyglotComponent, PolyglotContractCase, verify_capsule};
use composer_intelligence::{CapsuleFile, SourceLanguage};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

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
        && !matches!(s, "constructor" | "prototype")
}
fn callable_ident(language: SourceLanguage, symbol: &str) -> bool {
    ident(symbol)
        || (language == SourceLanguage::Python
            && symbol
                .split_once('.')
                .is_some_and(|(class, method)| ident(class) && ident(method)))
}
fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn kind(k: ApiScalar) -> &'static str {
    match k {
        ApiScalar::Integer => "integer",
        ApiScalar::Boolean => "boolean",
        ApiScalar::Text => "text",
    }
}
// The source inventory is already hash-verified by verify_capsule. Derive
// conventional flat/src roots from static manifest locations without importing
// source or executing build metadata.
#[derive(Debug)]
pub(crate) struct PythonRoots {
    pub(crate) roots: Vec<String>,
    pub(crate) module: String,
    direct: bool,
}

fn inventory_path(path: &Path) -> Result<String, String> {
    let value = path
        .to_str()
        .ok_or("invalid Python inventory path")?
        .replace('\\', "/");
    if value.split('/').any(|p| {
        p.is_empty()
            || matches!(p, "." | "..")
            || p.ends_with('.')
            || !p
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    }) {
        return Err("unsafe Python inventory path".into());
    }
    Ok(value)
}

fn parent_path(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

pub(crate) fn python_roots(
    manifest: &composer_intelligence::CapsuleManifest,
    entry: &str,
) -> Result<PythonRoots, String> {
    let mut anchors = BTreeSet::new();
    let mut sources = BTreeSet::new();
    for file in &manifest.files {
        if !matches!(file.file_kind.as_str(), "source" | "dependency_manifest") {
            continue;
        }
        let path = inventory_path(
            file.source_path
                .as_deref()
                .ok_or("missing source identity")?,
        )?;
        if file.file_kind == "dependency_manifest" {
            if matches!(
                path.rsplit('/').next(),
                Some("pyproject.toml" | "setup.cfg" | "setup.py")
            ) {
                if file.capsule_path.replace('\\', "/") != format!("context/manifests/{path}") {
                    return Err("unexpected Python manifest artifact path".into());
                }
                anchors.insert(parent_path(&path).to_owned());
            }
        } else if path.ends_with(".py")
            && (file.capsule_path.replace('\\', "/") != format!("source/{path}")
                || !sources.insert(path))
        {
            return Err("unexpected or duplicate Python source artifact".into());
        }
    }
    if !sources.contains(entry) {
        return Err("missing verified Python entrypoint".into());
    }
    let mut roots = BTreeSet::new();
    let mut modules = BTreeMap::<String, (String, bool)>::new();
    let mut selected = None;
    for path in &sources {
        let mut anchor = parent_path(path);
        loop {
            if anchors.contains(anchor) {
                break;
            }
            if anchor.is_empty() {
                // Preserve the established root/legacy src layout for
                // capsules without packaging metadata.
                if !anchors.is_empty() {
                    return Err("Python source lacks a verified package manifest".into());
                }
                break;
            }
            anchor = parent_path(anchor);
        }
        let rel = if anchor.is_empty() {
            path.as_str()
        } else {
            path.strip_prefix(anchor)
                .and_then(|p| p.strip_prefix('/'))
                .ok_or("invalid Python anchor")?
        };
        if rel == "setup.py" {
            continue;
        }
        let src_init = if anchor.is_empty() {
            "src/__init__.py".to_owned()
        } else {
            format!("{anchor}/src/__init__.py")
        };
        let (root, module_path) = if let Some(rest) = rel
            .strip_prefix("src/")
            .filter(|_| !sources.contains(&src_init))
        {
            (
                if anchor.is_empty() {
                    "src".to_owned()
                } else {
                    format!("{anchor}/src")
                },
                rest,
            )
        } else {
            (anchor.to_owned(), rel)
        };
        let stem = module_path
            .strip_suffix(".py")
            .ok_or("invalid Python source")?;
        let parts = stem.split('/').collect::<Vec<_>>();
        let package = parts.last() == Some(&"__init__");
        let names = if package {
            &parts[..parts.len() - 1]
        } else {
            &parts[..]
        };
        if names.is_empty()
            || names.iter().any(|n| {
                n.is_empty()
                    || !n.as_bytes()[0].is_ascii_alphabetic() && n.as_bytes()[0] != b'_'
                    || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        {
            return Err("unsupported Python module path".into());
        }
        let module = names.join(".");
        if modules
            .insert(module.clone(), (root.clone(), package))
            .is_some()
        {
            return Err("conflicting Python module identity".into());
        }
        roots.insert(root.clone());
        if path == entry {
            if package {
                return Err("package initializer is not a callable entrypoint".into());
            }
            for i in 1..names.len() {
                let parent = names[..i].join("/");
                let init = if root.is_empty() {
                    format!("{parent}/__init__.py")
                } else {
                    format!("{root}/{parent}/__init__.py")
                };
                if !sources.contains(&init) {
                    return Err("verified nested package initializers required".into());
                }
            }
            selected = Some((module, root.is_empty() && names.len() == 1));
        }
    }
    // Refuse a regular package/module that would hide contributions from a
    // different import root, or a module that is also a package prefix.
    for (module, (root, package)) in &modules {
        let prefix = format!("{module}.");
        if modules.iter().any(|(other, (other_root, _))| {
            other.starts_with(&prefix) && (!package || root != other_root)
        }) {
            return Err("ambiguous Python package shadowing".into());
        }
    }
    let (module, direct) = selected.ok_or("missing verified callable module")?;
    Ok(PythonRoots {
        roots: roots
            .into_iter()
            .map(|p| if p.is_empty() { ".".into() } else { p })
            .collect(),
        module,
        direct,
    })
}

fn render(
    language: SourceLanguage,
    entry: &str,
    symbol: &str,
    fields: &[(String, ApiScalar)],
    output: &(String, ApiScalar),
    plan: Option<&PythonRoots>,
) -> Result<String, String> {
    let ext = match language {
        SourceLanguage::Python => ".py",
        SourceLanguage::JavaScript => ".js",
        _ => return Err("unsupported library language".into()),
    };
    let valid_path = entry.strip_suffix(ext).is_some_and(|name| {
        let parts = name.split('/').collect::<Vec<_>>();
        (if language == SourceLanguage::Python {
            composer_integration::valid_python_entry(entry)
        } else {
            parts.len() == 1 || composer_integration::valid_javascript_entry(entry)
        }) && parts.iter().enumerate().all(|(i, s)| {
            if language == SourceLanguage::JavaScript && i + 1 < parts.len() {
                s.split('-').all(ident)
            } else {
                ident(s)
            }
        })
    });
    if !valid_path
        || !callable_ident(language, symbol)
        || fields.len() > 4
        || !ident(&output.0)
        || fields.iter().any(|f| !ident(&f.0))
        || fields.iter().map(|f| &f.0).collect::<BTreeSet<_>>().len() != fields.len()
    {
        return Err("invalid scalar library interface".into());
    }
    let mut spec = json!({"entry":entry,"symbol":symbol,"fields":fields.iter().map(|(n,k)|json!([n,kind(*k)])).collect::<Vec<_>>(),"output":[output.0,kind(output.1)]});
    if language == SourceLanguage::Python {
        if let Some(plan) = plan {
            spec["python_roots"] = json!(plan.roots);
            spec["python_module"] = json!(plan.module);
            spec["python_direct"] = json!(plan.direct);
        } else if !entry.contains('/') {
            // Standalone renderer tests use a single file, not a capsule.
            spec["python_roots"] = json!(["."]);
            spec["python_module"] = json!(entry.trim_end_matches(".py"));
            spec["python_direct"] = json!(true);
        } else {
            return Err("verified Python package root plan required".into());
        }
    }
    // All interpolated data is serialized JSON containing only validated ASCII identifiers.
    let s = serde_json::to_string(&spec.to_string()).map_err(|e| e.to_string())?;
    let code = match language {
        SourceLanguage::Python => format!(
            r#"import json,sys,importlib,importlib.util,pathlib
spec=json.loads({s})
def unique(pairs):
    d={{}}
    for k,v in pairs:
        if k in d: raise ValueError("duplicate key")
        d[k]=v
    return d
def valid(v,k):
    return (k=="integer" and type(v) is int and abs(v)<=9007199254740991) or (k=="boolean" and type(v) is bool) or (k=="text" and type(v) is str)
raw=sys.stdin.buffer.read(1048577)
if len(raw)>1048576: raise ValueError("request too large")
req=json.loads(raw,object_pairs_hook=unique)
if type(req) is not dict or set(req)!=set(n for n,k in spec["fields"]): raise ValueError("wrong fields")
if not all(valid(req[n],k) for n,k in spec["fields"]): raise ValueError("wrong types")
root=pathlib.Path(__file__).resolve().parent
p=root/spec["entry"]
for relative in reversed(spec["python_roots"]):
    candidate=(root/relative).resolve()
    if not candidate.is_relative_to(root) or not candidate.is_dir(): raise ValueError("invalid verified package root")
    sys.path.insert(0,str(candidate))
if not spec["python_direct"]:
    module=importlib.import_module(spec["python_module"])
    if pathlib.Path(module.__file__).resolve()!=p.resolve(): raise ValueError("unexpected module origin")
else:
    m=importlib.util.spec_from_file_location("composer_upstream",p)
    module=importlib.util.module_from_spec(m)
    sys.modules[m.name]=module
    m.loader.exec_module(module)
symbol=spec["symbol"]
if "." in symbol:
    owner,method=symbol.split(".")
    cls=vars(module)[owner]
    if type(cls) is not type: raise ValueError("unsupported class")
    descriptor=vars(cls)[method]
    if type(descriptor) is staticmethod:
        fn=descriptor.__func__
    else:
        import types,functools
        init=vars(cls).get("__init__")
        if cls.__bases__!=(object,) or type(descriptor) is not types.FunctionType or type(init) is not types.FunctionType:
            raise ValueError("unsupported instance method")
        if any(name in vars(cls) for name in ("__new__","__getattribute__","__getattr__","__setattr__","__delattr__","__del__")):
            raise ValueError("unsupported class lifecycle")
        code=init.__code__
        if code.co_argcount!=1 or code.co_kwonlyargcount or code.co_flags & (4|8|32|128|512) or code.co_varnames[0]!="self":
            raise ValueError("unsupported constructor shape")
        code=descriptor.__code__
        if code.co_argcount<2 or code.co_argcount>9 or code.co_kwonlyargcount or code.co_flags & (4|8|32|128|512) or code.co_varnames[0]!="self" or len(descriptor.__defaults__ or ())!=code.co_argcount-2:
            raise ValueError("unsupported instance method shape")
        instance=cls()
        if type(instance) is not cls: raise ValueError("unexpected instance type")
        fn=functools.partial(descriptor,instance)
else:
    fn=getattr(module,symbol)
result=fn(*(req[n] for n,k in spec["fields"]))
name,k=spec["output"]
if not valid(result,k): raise ValueError("wrong result type")
out=json.dumps({{name:result}},allow_nan=False,separators=(",",":"))
if len(out.encode())>1048576: raise ValueError("output too large")
print(out)
"#
        ),
        SourceLanguage::JavaScript => format!(
            r#"const fs=require("node:fs"),path=require("node:path"),url=require("node:url");
const spec=JSON.parse({s});
function valid(v,k){{return k==="integer"?Number.isSafeInteger(v):k==="boolean"?typeof v==="boolean":k==="text"&&typeof v==="string";}}
let phase="request";
(async()=>{{
 const raw=fs.readFileSync(0); if(raw.length>1048576) throw Error("request too large");
 const req=JSON.parse(raw);
 if(!req||Array.isArray(req)||typeof req!=="object"||Object.keys(req).length!==spec.fields.length||!spec.fields.every(([n,k])=>Object.hasOwn(req,n)&&valid(req[n],k))) throw Error("wrong request");
 phase="module_import";
 const module=await import(url.pathToFileURL(path.join(__dirname,spec.entry)).href);
 phase="export_lookup";
 const fn=spec.symbol==="default"?module.default:(Object.hasOwn(module,spec.symbol)?module[spec.symbol]:(module.default&&Object.hasOwn(module.default,spec.symbol)?module.default[spec.symbol]:undefined));
 if(typeof fn!=="function") throw Error("unsupported export");
 phase="call";
 const result=await fn(...spec.fields.map(([n])=>req[n]));
 phase="result_validation";
 const [name,k]=spec.output;
 if(!valid(result,k)) throw Error("wrong result type");
 const out=JSON.stringify({{[name]:result}});
 if(Buffer.byteLength(out)>1048576) throw Error("output too large");
 process.stdout.write(out);
}})().catch(()=>{{process.stderr.write("COMPOSER_BRIDGE_FAILURE:"+phase+"\n");process.exitCode=1;}});
"#
        ),
        _ => unreachable!(),
    };
    Ok(code)
}

// Offer only a bounded list-of-text length projection for a reviewed count
// contract. The static array hint is not proof of element type or behavior.
const LIST_LENGTH_MAX_ITEMS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListProjection {
    Length,
    Nonempty,
}
impl ListProjection {
    fn name(self) -> &'static str {
        match self {
            Self::Length => "list_length",
            Self::Nonempty => "list_nonempty",
        }
    }
    fn scalar(self) -> ApiScalar {
        match self {
            Self::Length => ApiScalar::Integer,
            Self::Nonempty => ApiScalar::Boolean,
        }
    }
}

fn reviewed_list_projection(interface: &ReviewedProcessInterface) -> Option<ListProjection> {
    let words = interface
        .description
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .take(33)
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    let operation = match words
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["count", ..] => ListProjection::Length,
        ["check" | "determine", "whether", "any", rest @ ..]
            if words.len() <= 32
                && rest
                    .iter()
                    .position(|w| matches!(*w, "exist" | "exists"))
                    .is_some_and(|i| i > 0)
                && !rest
                    .iter()
                    .any(|w| matches!(*w, "not" | "never" | "without" | "except" | "unless")) =>
        {
            ListProjection::Nonempty
        }
        _ => return None,
    };
    list_projection_allowed(interface, operation).then_some(operation)
}

fn list_projection_allowed(
    interface: &ReviewedProcessInterface,
    operation: ListProjection,
) -> bool {
    use composer_core::{
        CAPABILITY_CONTRACT_VERSION, CapabilityContract, CapabilityDependency,
        CapabilityOutputProjection, ContractField, ContractType, NetworkRequirement,
        OutputTransform, RuntimeRequirements, StorageRequirement,
    };
    if interface.input.len() != 1
        || interface.output.len() != 1
        || !matches!(interface.input[0].kind, ApiScalar::Text)
        || kind(interface.output[0].kind) != kind(operation.scalar())
    {
        return false;
    }
    let field = |name: &str, data_type| ContractField {
        name: name.into(),
        description: "adapter boundary".into(),
        data_type,
        unit: None,
    };
    let source = CapabilityContract {
        schema_version: CAPABILITY_CONTRACT_VERSION,
        capability_id: "library-source".into(),
        revision: 1,
        description: "statically observed candidate shape".into(),
        inputs: vec![field(&interface.input[0].name, ContractType::Text)],
        outputs: vec![field(
            "items",
            ContractType::List {
                item: Box::new(ContractType::Text),
            },
        )],
        dependencies: vec![],
        runtime: RuntimeRequirements {
            network: NetworkRequirement::None,
            storage: StorageRequirement::None,
            minimum_memory_bytes: None,
            maximum_duration_ms: None,
        },
    };
    let source_id = CapabilityDependency {
        capability_id: source.capability_id.clone(),
        revision: 1,
    };
    let mut destination = source.clone();
    destination.capability_id = "library-projection".into();
    destination.dependencies = vec![source_id.clone()];
    destination.outputs = vec![field(
        &interface.output[0].name,
        match operation {
            ListProjection::Length => ContractType::Integer {
                minimum: 0,
                maximum: LIST_LENGTH_MAX_ITEMS as i64,
            },
            ListProjection::Nonempty => ContractType::Boolean,
        },
    )];
    CapabilityOutputProjection {
        source: source_id,
        destination: CapabilityDependency {
            capability_id: destination.capability_id.clone(),
            revision: 1,
        },
        source_field: "items".into(),
        destination_field: interface.output[0].name.clone(),
        transform: match operation {
            ListProjection::Length => OutputTransform::ListLength {
                max_items: LIST_LENGTH_MAX_ITEMS,
            },
            ListProjection::Nonempty => OutputTransform::ListNonempty {
                max_items: LIST_LENGTH_MAX_ITEMS,
            },
        },
    }
    .validate(&source, &destination)
    .is_ok()
}

pub(crate) fn python_projection_symbols(
    interface: &ReviewedProcessInterface,
    entry: &str,
    source: &str,
) -> BTreeSet<String> {
    if reviewed_list_projection(interface).is_none() {
        return BTreeSet::new();
    }
    composer_integration::inspect_python_text_list_source(entry, source)
        .into_iter()
        .map(|api| api.symbol)
        .collect()
}

fn render_python_list_projection(
    entry: &str,
    symbol: &str,
    fields: &[(String, ApiScalar)],
    output: &(String, ApiScalar),
    operation: ListProjection,
    plan: Option<&PythonRoots>,
) -> Result<String, String> {
    if fields.len() != 1
        || !matches!(fields[0].1, ApiScalar::Text)
        || kind(output.1) != kind(operation.scalar())
        || symbol.contains('.')
    {
        return Err(
            "Python list projection requires plain unary text callable and matching scalar".into(),
        );
    }
    let direct = render(SourceLanguage::Python, entry, symbol, fields, output, plan)?;
    let anchor = "result=fn(*(req[n] for n,k in spec[\"fields\"]))";
    if direct.matches(anchor).count() != 1 {
        return Err("unexpected Python bridge template".into());
    }
    let expression = match operation {
        ListProjection::Length => "length",
        ListProjection::Nonempty => "length>0",
    };
    let projection = format!(
        r#"collection=fn(*(req[n] for n,k in spec["fields"]))
if type(collection) is not list or len(collection)>{LIST_LENGTH_MAX_ITEMS}: raise ValueError("wrong collection shape")
length=len(collection)
total=0
for item in collection:
    if type(item) is not str or len(item)>1048576: raise ValueError("wrong collection item")
    total+=len(item.encode("utf-8",errors="strict"))
    if total>1048560: raise ValueError("collection too large")
result={expression}"#
    );
    Ok(direct.replacen(anchor, &projection, 1))
}

fn render_list_projection(
    entry: &str,
    symbol: &str,
    fields: &[(String, ApiScalar)],
    output: &(String, ApiScalar),
    operation: ListProjection,
) -> Result<String, String> {
    if fields.len() != 1
        || !matches!(fields[0].1, ApiScalar::Text)
        || kind(output.1) != kind(operation.scalar())
    {
        return Err("list projection requires unary text and matching scalar output".into());
    }
    let direct = render(
        SourceLanguage::JavaScript,
        entry,
        symbol,
        fields,
        output,
        None,
    )?;
    let anchor = " const result=await fn(...spec.fields.map(([n])=>req[n]));";
    if direct.matches(anchor).count() != 1 {
        return Err("unexpected bridge template".into());
    }
    let expression = match operation {
        ListProjection::Length => "length",
        ListProjection::Nonempty => "length>0",
    };
    let projection = format!(
        r#" const collection=await fn(...spec.fields.map(([n])=>req[n]));
 phase="result_validation";
 if(!Array.isArray(collection)||collection.length>{LIST_LENGTH_MAX_ITEMS}) throw Error("wrong collection shape");
 const length=collection.length;
 let bytes=0;
 for(let i=0;i<length;i++){{
   const item=Object.getOwnPropertyDescriptor(collection,String(i));
   if(!item||!Object.hasOwn(item,"value")||typeof item.value!=="string"||item.value.length>1048576) throw Error("wrong collection item");
   const encoded=Buffer.from(item.value,"utf8");
   if(encoded.toString("utf8")!==item.value) throw Error("invalid collection text");
   bytes+=encoded.length;
   if(bytes>1048560) throw Error("collection too large");
 }}
 const result={expression};"#
    );
    Ok(direct.replacen(anchor, &projection, 1))
}

/// Draft a unary scalar bridge from a verified parent capsule. Selection is
/// deterministic only when exactly one statically observed callable matches.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallableDraftRequest {
    pub capsule_root: std::path::PathBuf,
    pub capsule_manifest_sha256: String,
    pub entrypoint: std::path::PathBuf,
    pub interface: ReviewedProcessInterface,
    #[serde(default)]
    pub symbol: Option<String>,
    pub output_root: std::path::PathBuf,
}

pub fn draft_prepared_callable(req: &CallableDraftRequest) -> Result<serde_json::Value, String> {
    crate::inferred_polyglot_graph::validate_interface(&req.interface)?;
    if req.interface.input.len() != 1 || req.interface.output.len() != 1 {
        return Err("draft requires one scalar input and output".into());
    }
    let parent = verify_capsule(&req.capsule_root).map_err(|e| e.to_string())?;
    if parent.verification.manifest_sha256 != req.capsule_manifest_sha256 {
        return Err("parent capsule manifest digest mismatch".into());
    }
    if !req.output_root.is_absolute() || req.output_root.exists() {
        return Err("draft requires new absolute output destination".into());
    }
    let output = req
        .output_root
        .parent()
        .ok_or("missing output parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join(req.output_root.file_name().ok_or("missing output name")?);
    if output.starts_with(&parent.root) || parent.root.starts_with(&output) {
        return Err("draft output overlaps parent capsule".into());
    }
    let entry = inventory_path(&req.entrypoint)?;
    let language =
        SourceLanguage::from_path(&req.entrypoint).ok_or("unsupported draft language")?;
    let label = match language {
        SourceLanguage::Python => "Python",
        SourceLanguage::JavaScript => "JavaScript",
        _ => return Err("unsupported draft language".into()),
    };
    let file = parent
        .manifest
        .files
        .iter()
        .find(|f| {
            f.file_kind == "source" && f.source_path.as_deref() == Some(req.entrypoint.as_path())
        })
        .ok_or("entrypoint not in verified parent capsule")?;
    if file.size_bytes > 128 * 1024 {
        return Err("callable source exceeds static inspection limit".into());
    }
    let bytes = fs::read(parent.root.join(&file.capsule_path)).map_err(|e| e.to_string())?;
    if hash(&bytes) != file.sha256.to_ascii_lowercase() {
        return Err("callable source changed".into());
    }
    let source = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
    let input = &req.interface.input[0];
    let out = &req.interface.output[0];
    let inventory = composer_integration::inspect_unary_source(label, &entry, source);
    let compatible = |observed: &str, expected: ApiScalar| {
        observed == "unknown"
            || observed == kind(expected)
            || (matches!(expected, ApiScalar::Text) && matches!(observed, "str" | "string"))
            || (matches!(expected, ApiScalar::Integer) && observed == "int")
            || (matches!(expected, ApiScalar::Boolean) && observed == "bool")
    };
    let names = inventory
        .iter()
        .filter(|a| {
            callable_ident(language, &a.symbol)
                && compatible(&a.input, input.kind)
                && compatible(&a.output, out.kind)
        })
        .map(|a| a.symbol.clone())
        .collect::<BTreeSet<_>>();
    let symbol = match &req.symbol {
        Some(name) if names.contains(name) => name.clone(),
        Some(_) => return Err("requested callable is not in compatible static inventory".into()),
        None if names.len() == 1 => names.iter().next().unwrap().clone(),
        None => {
            return Err(
                "ambiguous or empty compatible callable inventory; explicit selection required"
                    .into(),
            );
        }
    };
    let plan = if language == SourceLanguage::Python {
        Some(python_roots(&parent.manifest, &entry)?)
    } else {
        None
    };
    let code = render(
        language,
        &entry,
        &symbol,
        &[(input.name.clone(), input.kind)],
        &(out.name.clone(), out.kind),
        plan.as_ref(),
    )?;
    let name = if language == SourceLanguage::Python {
        "composer_library_process.py"
    } else {
        "composer_library_process.cjs"
    };
    let mut manifest = parent.manifest.clone();
    let rel = format!("source/{name}");
    if manifest.files.iter().any(|f| {
        f.capsule_path.replace('\\', "/").eq_ignore_ascii_case(&rel)
            || f.source_path
                .as_ref()
                .is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(name))
    }) {
        return Err("generated adapter collision".into());
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let stage = output
        .parent()
        .unwrap()
        .join(format!(".composer-draft-{}-{nonce}", std::process::id()));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    struct DraftScratch(std::path::PathBuf);
    impl Drop for DraftScratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let scratch = DraftScratch(stage);
    let capsule = scratch.0.join("capsule");
    fs::create_dir(&capsule).map_err(|e| e.to_string())?;
    for f in &manifest.files {
        let dest = capsule.join(&f.capsule_path);
        fs::create_dir_all(dest.parent().ok_or("invalid artifact parent")?)
            .map_err(|e| e.to_string())?;
        fs::copy(parent.root.join(&f.capsule_path), dest).map_err(|e| e.to_string())?;
    }
    fs::write(capsule.join(&rel), &code).map_err(|e| e.to_string())?;
    let bridge_hash = hash(code.as_bytes());
    manifest.files.push(CapsuleFile {
        source_path: Some(name.into()),
        capsule_path: rel,
        file_kind: "source".into(),
        size_bytes: code.len() as u64,
        sha256: bridge_hash.clone(),
    });
    manifest.included_source_files.push(name.into());
    manifest.capsule_id = format!(
        "library-{}",
        hash(format!("{}{}", req.capsule_manifest_sha256, bridge_hash).as_bytes())
    );
    manifest.boundary_warnings.push(format!(
        "Generated scalar bridge is derived, not upstream commit content; parent manifest {}",
        req.capsule_manifest_sha256
    ));
    fs::write(
        capsule.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let verified = verify_capsule(&capsule).map_err(|e| e.to_string())?;
    let result = json!({"draft_only":true,"execution_authorized":false,"behavior_verified":false,"review_granted":false,
        "parent_manifest_sha256":req.capsule_manifest_sha256,"derived_manifest_sha256":verified.verification.manifest_sha256,
        "source_entrypoint":req.entrypoint,"generated_entrypoint":name,"generated_sha256":bridge_hash,
        "capsule_root":output.join("capsule"),"symbol":symbol,"interface":req.interface,
        "source_repository_url":manifest.source_repository_url,"source_commit_sha":manifest.source_commit_sha,
        "static_callable_inventory":names,"verified_files":verified.verification.verified_files,
        "scope":"static unary scalar bridge draft; exact derived capsule, contracts, runtime and dependencies require independent review"});
    fs::write(
        scratch.0.join("draft.json"),
        serde_json::to_vec_pretty(&result).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if output.exists() {
        return Err("draft destination already exists".into());
    }
    fs::rename(&scratch.0, &output).map_err(|e| e.to_string())?;
    Ok(result)
}

pub(crate) struct LibraryProcessRequest<'a> {
    pub original: &'a Path,
    pub derived: &'a Path,
    pub entry: &'a Path,
    pub language: SourceLanguage,
    pub symbols: &'a [String],
    pub interface: &'a ReviewedProcessInterface,
    pub runtime_image_id: &'a str,
    pub cases: &'a [PolyglotContractCase],
    pub preflight_cases: Option<&'a [PolyglotContractCase]>,
}

// Only fixed, payload-free categories are surfaced. The sandbox can write
// arbitrary stderr, so a matching marker is advisory, never acceptance evidence.
fn bridge_failure_category(reason: &str) -> &'static str {
    let Some((_, stderr)) = reason.split_once("; stderr=") else {
        return "unknown";
    };
    let stderr = stderr.split_once("; docker=").map_or(stderr, |(s, _)| s);
    let mut markers = stderr.lines().filter_map(|line| match line.trim() {
        "COMPOSER_BRIDGE_FAILURE:request" => Some("request"),
        "COMPOSER_BRIDGE_FAILURE:module_import" => Some("module_import"),
        "COMPOSER_BRIDGE_FAILURE:export_lookup" => Some("export_lookup"),
        "COMPOSER_BRIDGE_FAILURE:call" => Some("call"),
        "COMPOSER_BRIDGE_FAILURE:result_validation" => Some("result_validation"),
        _ => None,
    });
    match (markers.next(), markers.next()) {
        (Some(category), None) => category,
        _ => "unknown",
    }
}

pub(crate) fn prepare_library_process(
    provider: &dyn CompositionModel,
    request: LibraryProcessRequest<'_>,
) -> Result<PolyglotComponent, String> {
    let LibraryProcessRequest {
        original,
        derived,
        entry,
        language,
        symbols,
        interface,
        runtime_image_id,
        cases,
        preflight_cases,
    } = request;
    if interface.input.len() > 4 || interface.output.len() != 1 || cases.is_empty() {
        return Err("library adapter requires bounded independent scalar contract".into());
    }
    let entry_text = entry
        .to_str()
        .ok_or("invalid library path")?
        .replace('\\', "/");
    let entry = entry_text.as_str();
    let fields = interface
        .input
        .iter()
        .map(|f| (f.name.clone(), f.kind))
        .collect::<Vec<_>>();
    let output = (interface.output[0].name.clone(), interface.output[0].kind);
    let mut names = symbols
        .iter()
        .filter(|n| callable_ident(language, n))
        .cloned()
        .collect::<BTreeSet<_>>();
    if language == SourceLanguage::JavaScript
        && symbols
            .iter()
            .any(|s| s == "module.exports" || s == "default")
    {
        names.insert("default".into());
    }
    let mut evidenced_default = false;
    let mut projected_names = BTreeSet::new();
    let projection = reviewed_list_projection(interface);
    if language == SourceLanguage::JavaScript {
        let verified = verify_capsule(original).map_err(|e| e.to_string())?;
        let file = verified
            .manifest
            .files
            .iter()
            .find(|f| f.file_kind == "source" && f.source_path.as_deref() == Some(Path::new(entry)))
            .ok_or("missing verified callable source")?;
        let source = fs::read_to_string(verified.root.join(&file.capsule_path))
            .map_err(|e| e.to_string())?;
        if preflight_cases.is_some_and(|cases| !cases.is_empty()) && projection.is_some() {
            // Use only exact acquired source bytes and exported unary evidence.
            projected_names.extend(
                composer_intelligence::inspect_js_unary_callables(&source)
                    .into_iter()
                    .filter(|api| api.output.as_deref() == Some("array"))
                    .map(|api| api.symbol),
            );
        }
        if let Some(declared) = composer_intelligence::inspect_js_esm_default_binding(&source)
            .or_else(|| composer_intelligence::inspect_js_commonjs_default_binding(&source))
            && names.remove(&declared)
        {
            names.insert("default".into());
            evidenced_default = true;
        }
    }
    if language == SourceLanguage::Python
        && preflight_cases.is_some_and(|cases| !cases.is_empty())
        && projection.is_some()
    {
        let verified = verify_capsule(original).map_err(|e| e.to_string())?;
        let file = verified
            .manifest
            .files
            .iter()
            .find(|f| f.file_kind == "source" && f.source_path.as_deref() == Some(Path::new(entry)))
            .ok_or("missing verified callable source")?;
        let source = fs::read_to_string(verified.root.join(&file.capsule_path))
            .map_err(|e| e.to_string())?;
        projected_names.extend(python_projection_symbols(interface, entry, &source));
    }
    if names.iter().any(|name| name.contains('.')) {
        let verified = verify_capsule(original).map_err(|e| e.to_string())?;
        let file = verified
            .manifest
            .files
            .iter()
            .find(|f| f.file_kind == "source" && f.source_path.as_deref() == Some(Path::new(entry)))
            .ok_or("missing verified callable source")?;
        let source = fs::read_to_string(verified.root.join(&file.capsule_path))
            .map_err(|e| e.to_string())?;
        let inventory = composer_integration::inspect_unary_source("Python", entry, &source);
        names.retain(|name| {
            !name.contains('.')
                || (fields.len() == 1 && inventory.iter().any(|api| api.symbol == *name))
        });
    }
    if names.is_empty() || names.len() > 16 {
        return Err("no bounded callable inventory".into());
    }
    fn permutations(v: &mut Vec<usize>, n: usize, out: &mut Vec<Vec<usize>>) {
        if v.len() == n {
            out.push(v.clone());
            return;
        }
        for i in 0..n {
            if !v.contains(&i) {
                v.push(i);
                permutations(v, n, out);
                v.pop();
            }
        }
    }
    let mut orders = vec![];
    permutations(&mut vec![], fields.len(), &mut orders);
    let mut candidates = names
        .iter()
        .flat_map(|n| orders.iter().map(move |o| (n, o, None)))
        .collect::<Vec<_>>();
    // Append rather than renumber the original direct candidates.
    if orders.len() == 1 {
        candidates.extend(
            names
                .intersection(&projected_names)
                .map(|n| (n, &orders[0], projection)),
        );
    }
    if candidates.len() > 64 {
        return Err("library call candidate budget exceeded".into());
    }
    let mut rejected = BTreeSet::new();
    let max_attempts = if preflight_cases.is_some() { 3 } else { 1 };
    let mut last_failure = None;
    for attempt in 0..max_attempts {
        let choices = candidates.iter().enumerate().filter(|(i, _)| !rejected.contains(i))
            .map(|(i,(n,o,projected))|{ let mut choice=json!({"candidate_id":format!("call-{i}"),"symbol":n,"argument_order":o.iter().map(|&i|&fields[i].0).collect::<Vec<_>>()}); if let Some(operation) = projected { choice["output_projection"]=json!({"operation":operation.name(),"max_items":LIST_LENGTH_MAX_ITEMS,"item_type":"text"}); } choice }).collect::<Vec<_>>();
        if choices.is_empty() {
            break;
        }
        // After a failed behavioral preflight, reserve a recovery attempt
        // for a source-evidenced default export with unambiguous argument order.
        // This is not acceptance: the same independent contracts must pass.
        let evidenced_retry = if attempt > 0 && evidenced_default && orders.len() == 1 {
            candidates
                .iter()
                .enumerate()
                .find(|(i, (name, _, _))| !rejected.contains(i) && name.as_str() == "default")
                .map(|(i, _)| i)
        } else {
            None
        };
        let i = if let Some(i) = evidenced_retry {
            i
        } else {
            crate::assisted::retry_json::<Choice,_>(provider,crate::unified_construction::SELECT_STAGE,
            json!({"purpose":interface.description,"input_fields":interface.input,"output_fields":interface.output,"candidates":choices}),
            |c| match c.candidate_id{None=>Ok(None),Some(id)=>candidates.iter().enumerate().find(|(i,_)|!rejected.contains(i)&&id==format!("call-{i}")).map(|(i,_)|Some(i)).ok_or("invalid library call candidate".into())})?.ok_or("model declined library interface")?
        };
        let retry_path = derived.with_extension(format!("retry-{attempt}"));
        let derived = if attempt == 0 {
            derived
        } else {
            retry_path.as_path()
        };
        let build = || -> Result<PolyglotComponent, String> {
            let (symbol, order, projected) = candidates[i];
            let ordered = order.iter().map(|&i| fields[i].clone()).collect::<Vec<_>>();
            let verified = verify_capsule(original).map_err(|e| e.to_string())?;
            let plan = if language == SourceLanguage::Python {
                Some(python_roots(&verified.manifest, entry)?)
            } else {
                None
            };
            let code = if let Some(operation) = projected {
                if !preflight_cases.is_some_and(|cases| !cases.is_empty()) {
                    return Err("projection requires independent preflight".into());
                }
                match language {
                    SourceLanguage::Python => render_python_list_projection(
                        entry,
                        symbol,
                        &ordered,
                        &output,
                        operation,
                        plan.as_ref(),
                    )?,
                    SourceLanguage::JavaScript => {
                        render_list_projection(entry, symbol, &ordered, &output, operation)?
                    }
                    _ => return Err("unsupported projection language".into()),
                }
            } else {
                render(language, entry, symbol, &ordered, &output, plan.as_ref())?
            };
            let name = if language == SourceLanguage::Python {
                "composer_library_process.py"
            } else {
                "composer_library_process.cjs"
            };
            let mut manifest = verified.manifest.clone();
            if !manifest.included_source_files.contains(&entry.into())
                || manifest.files.iter().any(|f| {
                    f.source_path
                        .as_ref()
                        .is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(name))
                        || f.capsule_path
                            .eq_ignore_ascii_case(&format!("source/{name}"))
                })
            {
                return Err("unverified entry or generated adapter collision".into());
            }
            fs::create_dir(derived).map_err(|e| e.to_string())?;
            for file in &manifest.files {
                let dest = derived.join(&file.capsule_path);
                fs::create_dir_all(dest.parent().ok_or("invalid artifact path")?)
                    .map_err(|e| e.to_string())?;
                fs::copy(verified.root.join(&file.capsule_path), dest)
                    .map_err(|e| e.to_string())?;
            }
            let rel = format!("source/{name}");
            fs::write(derived.join(&rel), &code).map_err(|e| e.to_string())?;
            let digest = hash(code.as_bytes());
            manifest.files.push(CapsuleFile {
                source_path: Some(name.into()),
                capsule_path: rel,
                file_kind: "source".into(),
                size_bytes: code.len() as u64,
                sha256: digest.clone(),
            });
            manifest.included_source_files.push(name.into());
            manifest.capsule_id = format!(
                "library-{}",
                hash(format!("{}{}", verified.verification.manifest_sha256, digest).as_bytes())
            );
            manifest.boundary_warnings.push(format!(
        "Generated scalar bridge is derived, not upstream commit content; parent manifest {}",
        verified.verification.manifest_sha256
    ));
            fs::write(
                derived.join("manifest.json"),
                serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            verify_capsule(derived).map_err(|e| e.to_string())?;
            Ok(PolyglotComponent {
                capsule_root: derived.into(),
                language,
                entrypoint: name.into(),
                runtime_image_id: runtime_image_id.into(),
                contract_cases: cases.to_vec(),
            })
        };
        let component = build()?;
        if let Some(preflight_cases) = preflight_cases {
            let mut preflight = component.clone();
            preflight.contract_cases = preflight_cases.to_vec();
            match crate::construction_timing::measure("callable_preflight", || {
                composer_integration::preflight_verified_process_component(
                    &preflight,
                    &derived.with_extension(format!("preflight-{attempt}")),
                )
            }) {
                Ok(()) => return Ok(component),
                Err(composer_integration::PolyglotError::OutputMismatch { case_index, .. }) => {
                    rejected.insert(i);
                    last_failure = Some(format!(
                        "library callable output mismatch at independent case {case_index}"
                    ));
                }
                Err(composer_integration::PolyglotError::ContractFailed {
                    case_index,
                    reason,
                    ..
                }) => {
                    rejected.insert(i);
                    last_failure = Some(format!(
                        "library callable execution failed at independent case {case_index}; advisory_runtime_phase={}",
                        bridge_failure_category(&reason)
                    ));
                }
                Err(_) => {
                    return Err("library preflight infrastructure or integrity failure".into());
                }
            }
        } else {
            return Ok(component);
        }
    }
    Err(last_failure.unwrap_or_else(|| "bounded library callable recovery exhausted".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires pinned cached Python and Node images; first-party fixtures only"]
    fn live_prepared_callable_drafts() {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        let root = std::env::temp_dir().join(format!(
            "composer-draft-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        for (id, entry, body, language, image) in [
            (
                "py",
                "math.py",
                "def twice(x: int) -> int:\n    return x * 2\n",
                SourceLanguage::Python,
                "COMPOSER_PYTHON_IMAGE_ID",
            ),
            (
                "js",
                "math.js",
                "module.exports = function twice(x) { return x * 2; };\n",
                SourceLanguage::JavaScript,
                "COMPOSER_NODE_IMAGE_ID",
            ),
        ] {
            let source = root.join(format!("{id}-source"));
            fs::create_dir(&source).unwrap();
            fs::write(source.join(entry), body).unwrap();
            fs::write(source.join("LICENSE"), "Locally authored test fixture\n").unwrap();
            let graph = analyze_repository(&source).unwrap();
            let seeds = graph
                .symbols
                .iter()
                .filter(|s| s.file_path == Path::new(entry))
                .map(|s| s.id.clone())
                .collect::<Vec<_>>();
            assert!(!seeds.is_empty());
            let original = root.join(format!("{id}-original"));
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: format!("draft-{id}"),
                    description: "double integer".into(),
                    seed_symbol_ids: seeds,
                    output_dir: original.clone(),
                },
            )
            .unwrap();
            let hash = verify_capsule(&original)
                .unwrap()
                .verification
                .manifest_sha256;
            let interface=serde_json::from_value(json!({"description":"double integer","input":[{"name":"x","kind":"integer","description":"input"}],"output":[{"name":"y","kind":"integer","description":"result"}]})).unwrap();
            let mut req = CallableDraftRequest {
                capsule_root: original.clone(),
                capsule_manifest_sha256: hash.clone(),
                entrypoint: entry.into(),
                interface,
                symbol: None,
                output_root: root.join(format!("{id}-draft")),
            };
            let result = draft_prepared_callable(&req).unwrap();
            assert_eq!(result["execution_authorized"], false);
            assert_eq!(result["behavior_verified"], false);
            assert_eq!(result["parent_manifest_sha256"], hash);
            let capsule = req.output_root.join("capsule");
            let verified = verify_capsule(&capsule).unwrap();
            assert_eq!(
                result["derived_manifest_sha256"],
                verified.verification.manifest_sha256
            );
            let component = PolyglotComponent {
                capsule_root: capsule,
                language,
                entrypoint: result["generated_entrypoint"].as_str().unwrap().into(),
                runtime_image_id: std::env::var(image).unwrap(),
                contract_cases: vec![
                    PolyglotContractCase {
                        input: json!({"x":3}),
                        expected_output: json!({"y":6}),
                    },
                    PolyglotContractCase {
                        input: json!({"x":-4}),
                        expected_output: json!({"y":-8}),
                    },
                ],
            };
            composer_integration::preflight_verified_process_component(
                &component,
                &root.join(format!("{id}-verify")),
            )
            .unwrap();
            req.output_root = root.join(format!("{id}-bad"));
            req.symbol = Some("not_exported".into());
            assert!(
                draft_prepared_callable(&req)
                    .unwrap_err()
                    .contains("static inventory")
            );
            assert!(!req.output_root.exists());
            req.symbol = None;
            req.capsule_manifest_sha256 = "0".repeat(64);
            assert!(
                draft_prepared_callable(&req)
                    .unwrap_err()
                    .contains("digest mismatch")
            );
            assert!(!req.output_root.exists());
            assert_eq!(
                verify_capsule(&original)
                    .unwrap()
                    .verification
                    .manifest_sha256,
                hash
            );
            println!(
                "{id}: generated bridge 2 contracts passed; invalid callable and parent digest rejected"
            );
        }
    }
    #[test]
    #[ignore = "requires exact previously reviewed offline bundles; static only, no execution"]
    fn reviewed_scalar_capsules_reproduce_parent_and_derived_manifests() {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        use composer_repository::acquire_scoped_bundle;
        struct Select(&'static str);
        impl CompositionModel for Select {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                assert_eq!(input["input"]["candidates"].as_array().unwrap().len(), 1);
                assert_eq!(input["input"]["candidates"][0]["symbol"], self.0);
                assert!(!input.to_string().contains("expected_output"));
                Ok(json!({"candidate_id":"call-0"}).to_string())
            }
        }
        let evidence: serde_json::Value = serde_json::from_str(include_str!(
            "../../../docs/validation/identifier-utf8-dependency-and-fixture-preflight-20261209.json"
        )).unwrap();
        let root = std::env::temp_dir().join(format!(
            "composer-repro-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        for (i, env, digest, language, symbol, selected, interface, cases) in [
            (
                0,
                "COMPOSER_REVIEWED_PY_BUNDLE",
                "c62d9fb7f8e0482ffbac2ac394ad0ffa675506d356a697ee3364aeedc4baf6e3",
                SourceLanguage::Python,
                "snakecase",
                "snakecase",
                json!({"description":"Convert a camelCase identifier to snake_case","input":[{"name":"text","kind":"text","description":"identifier"}],"output":[{"name":"converted","kind":"text","description":"converted"}]}),
                vec![PolyglotContractCase {
                    input: json!({"text":"camelCase"}),
                    expected_output: json!({"converted":"camel_case"}),
                }],
            ),
            (
                1,
                "COMPOSER_REVIEWED_JS_BUNDLE",
                "23552aa771ca0f0b09fa4336a4c55ff713c0dd35d204e610878c8619c8c2d77d",
                SourceLanguage::JavaScript,
                "sizeof",
                "default",
                json!({"description":"Count UTF-8 bytes in a string","input":[{"name":"converted","kind":"text","description":"text"}],"output":[{"name":"bytes","kind":"integer","description":"byte count"}]}),
                vec![PolyglotContractCase {
                    input: json!({"converted":"camel_case"}),
                    expected_output: json!({"bytes":10}),
                }],
            ),
        ] {
            let candidate = &evidence["candidates"][i];
            let url = candidate["repository"].as_str().unwrap();
            let pin = candidate["commit"].as_str().unwrap();
            let tree = candidate["tree"].as_str().unwrap();
            let entry = Path::new(candidate["entrypoint"].as_str().unwrap());
            let bundle =
                std::path::PathBuf::from(std::env::var_os(env).expect("reviewed bundle path"));
            let interface: ReviewedProcessInterface = serde_json::from_value(interface).unwrap();
            let mut previous = None;
            for repetition in 0..2 {
                let repo = acquire_scoped_bundle(url, pin, tree, digest, &bundle).unwrap();
                assert!(!repo.inventory_truncated);
                let graph = analyze_repository(&repo.checkout_path).unwrap();
                let seed = graph
                    .symbols
                    .iter()
                    .find(|s| {
                        s.file_path == entry && s.name == symbol && s.parent_symbol_id.is_none()
                    })
                    .unwrap();
                let original = root.join(format!("parent-{i}-{repetition}"));
                let derived = root.join(format!("derived-{i}-{repetition}"));
                create_feature_capsule(
                    &graph,
                    &CapsuleOptions {
                        capability_id: format!("reviewed-scalar-{i}"),
                        description: interface.description.clone(),
                        seed_symbol_ids: vec![seed.id.clone()],
                        output_dir: original.clone(),
                    },
                )
                .unwrap();
                repo.close().unwrap();
                let parent = verify_capsule(&original).unwrap();
                assert_eq!(parent.manifest.source_commit_sha.as_deref(), Some(pin));
                assert_eq!(parent.manifest.source_tree_sha.as_deref(), Some(tree));
                assert_eq!(parent.manifest.source_repository_url.as_deref(), Some(url));
                for file in &parent.manifest.files {
                    let path = file
                        .source_path
                        .as_ref()
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    assert_eq!(
                        candidate["files_sha256"][&path].as_str(),
                        Some(file.sha256.as_str())
                    );
                }
                // With no preflight requested this is static bridge preparation only.
                // The fixed selection is a test fixture, not a live discovery result.
                let component = prepare_library_process(
                    &Select(selected),
                    LibraryProcessRequest {
                        original: &original,
                        derived: &derived,
                        entry,
                        language,
                        symbols: &[symbol.into()],
                        interface: &interface,
                        runtime_image_id: candidate["runtime_image_id"].as_str().unwrap(),
                        cases: &cases,
                        preflight_cases: None,
                    },
                )
                .unwrap();
                let verified = verify_capsule(&component.capsule_root).unwrap();
                assert!(
                    verified
                        .manifest
                        .boundary_warnings
                        .iter()
                        .any(|w| w.ends_with(&parent.verification.manifest_sha256))
                );
                let observed = (
                    fs::read(original.join("manifest.json")).unwrap(),
                    fs::read(component.capsule_root.join("manifest.json")).unwrap(),
                );
                if let Some(previous) = &previous {
                    assert_eq!(&observed, previous);
                }
                previous = Some(observed);
                println!(
                    "REPRO_STATIC component={i} repetition={repetition} parent={} derived={} files={} upstream_execution=false",
                    parent.verification.manifest_sha256,
                    verified.verification.manifest_sha256,
                    verified.verification.verified_files
                );
            }
        }
    }

    #[test]
    fn bridge_diagnostics_never_return_untrusted_payload() {
        assert_eq!(
            bridge_failure_category(
                "component exited; stderr=secret\nCOMPOSER_BRIDGE_FAILURE:call\n; docker=private"
            ),
            "call"
        );
        assert_eq!(
            bridge_failure_category(
                "component exited; stderr=COMPOSER_BRIDGE_FAILURE:token=secret; docker="
            ),
            "unknown"
        );
        assert_eq!(
            bridge_failure_category(
                "component exited; stderr=COMPOSER_BRIDGE_FAILURE:call\nCOMPOSER_BRIDGE_FAILURE:request; docker="
            ),
            "unknown"
        );
        assert_eq!(
            bridge_failure_category(
                "component exited; stderr=none; docker=COMPOSER_BRIDGE_FAILURE:call"
            ),
            "unknown"
        );
    }
    // Diagnostic uses two separately source-reviewed, blob-verified upstream
    // files prepared by tests/test_live_library_bridge.py. No package install.
    #[test]
    #[ignore = "requires reviewed pinned upstream fixture and local Docker images"]
    fn live_reviewed_library_bridge() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let root = std::path::PathBuf::from(std::env::var("COMPOSER_LIBRARY_FIXTURE").unwrap());
        let fixtures = [
            (
                SourceLanguage::Python,
                "python",
                "upstream.py",
                "greatest_common_divisor",
                vec![
                    ("a".into(), ApiScalar::Integer),
                    ("b".into(), ApiScalar::Integer),
                ],
                ("gcd".into(), ApiScalar::Integer),
                "COMPOSER_PYTHON_IMAGE_ID",
                "python3",
                vec![
                    (json!({"a":24,"b":40}), json!({"gcd":8})),
                    (json!({"a":-9,"b":6}), json!({"gcd":3})),
                    (json!({"a":17,"b":11}), json!({"gcd":1})),
                ],
                json!({"a":true,"b":3}),
            ),
            (
                SourceLanguage::JavaScript,
                "javascript",
                "index.js",
                "default",
                vec![("text".into(), ApiScalar::Text)],
                ("numeric".into(), ApiScalar::Boolean),
                "COMPOSER_NODE_IMAGE_ID",
                "node",
                vec![
                    (json!({"text":"42"}), json!({"numeric":true})),
                    (json!({"text":"not a number"}), json!({"numeric":false})),
                    (json!({"text":" "}), json!({"numeric":false})),
                ],
                json!({"text":42}),
            ),
            (
                SourceLanguage::JavaScript,
                "wordcount",
                "index.js",
                "default",
                vec![("text".into(), ApiScalar::Text)],
                ("count".into(), ApiScalar::Integer),
                "COMPOSER_WORDCOUNT_IMAGE_ID",
                "node",
                vec![
                    (json!({"text":"one two three"}), json!({"count":3})),
                    (json!({"text":"<p>hello world</p>"}), json!({"count":2})),
                    (json!({"text":""}), json!({"count":0})),
                ],
                json!({"text":42}),
            ),
        ];
        for (lang, folder, entry, symbol, fields, output, image_var, exe, cases, bad) in fixtures {
            let dir = root.join(folder);
            let wrapper = if lang == SourceLanguage::Python {
                "bridge.py"
            } else {
                "bridge.cjs"
            };
            fs::write(
                dir.join(wrapper),
                render(lang, entry, symbol, &fields, &output, None).unwrap(),
            )
            .unwrap();
            let image = std::env::var(image_var).unwrap();
            assert!(
                image.len() == 71
                    && image.starts_with("sha256:")
                    && image[7..]
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            );
            let run = |input: serde_json::Value| {
                let mut child = Command::new("docker")
                    .args([
                        "run",
                        "--rm",
                        "-i",
                        "--pull=never",
                        "--network=none",
                        "--ipc=none",
                        "--read-only",
                        "--cap-drop=ALL",
                        "--security-opt=no-new-privileges",
                        "--pids-limit=32",
                        "--memory=256m",
                        "--cpus=1",
                        "--user",
                        "65534:65534",
                        "--mount",
                        &format!("type=bind,source={},target=/input,readonly", dir.display()),
                        "--entrypoint",
                        "timeout",
                        &image,
                        "15",
                        exe,
                        &format!("/input/{wrapper}"),
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap();
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(input.to_string().as_bytes())
                    .unwrap();
                child.wait_with_output().unwrap()
            };
            for (input, expected) in cases {
                let result = run(input);
                assert!(
                    result.status.success(),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap(),
                    expected
                );
            }
            assert!(!run(bad).status.success());
            println!("{folder}: 3 independent positive cases and 1 invalid-type rejection passed");
        }
    }

    #[test]
    #[ignore = "requires immutable local Python Docker image"]
    fn live_static_class_capsule_manifest_and_adapter() {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        struct Select;
        impl CompositionModel for Select {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                assert_eq!(
                    input["input"]["candidates"][0]["symbol"],
                    "Converter.convert"
                );
                assert!(!input.to_string().contains("expected_output"));
                Ok(json!({"candidate_id":"call-0"}).to_string())
            }
        }
        let image = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let root = std::env::temp_dir().join(format!(
            "composer-class-capsule-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let source = root.join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("LICENSE"), "MIT License\n").unwrap();
        fs::write(source.join("convert.py"), "class Converter:\n    @staticmethod\n    def convert(n: int) -> str:\n        return str(n * 2)\n").unwrap();
        fs::write(source.join("setup.cfg"), "[metadata]\nname=fixture\nversion=1\n[options]\ninstall_requires=\npython_requires=>=3.8,<4\n").unwrap();
        let graph = analyze_repository(&source).unwrap();
        let seed = graph
            .symbols
            .iter()
            .find(|s| s.name == "Converter")
            .unwrap();
        let capsule = root.join("capsule");
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "static-class".into(),
                description: "Double and format".into(),
                seed_symbol_ids: vec![seed.id.clone()],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let cache = root.join("cache");
        fs::create_dir(&cache).unwrap();
        let proof = composer_integration::provision_verified_manifest(
            &capsule,
            &root.join("provision"),
            "python",
            &cache,
            &image,
        )
        .unwrap();
        assert_eq!(proof["manifest"]["path"], "setup.cfg");
        assert_eq!(proof["runtime_image_id"], image);
        assert_eq!(proof["manifest_requirements"], json!({}));
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Double and format an integer","input":[{"name":"number","kind":"integer","description":"input integer"}],
            "output":[{"name":"text","kind":"text","description":"formatted result"}]
        })).unwrap();
        let cases = vec![
            PolyglotContractCase {
                input: json!({"number":7}),
                expected_output: json!({"text":"14"}),
            },
            PolyglotContractCase {
                input: json!({"number":-3}),
                expected_output: json!({"text":"-6"}),
            },
            PolyglotContractCase {
                input: json!({"number":0}),
                expected_output: json!({"text":"0"}),
            },
        ];
        let component = prepare_library_process(
            &Select,
            LibraryProcessRequest {
                original: &capsule,
                derived: &root.join("derived"),
                entry: Path::new("convert.py"),
                language: SourceLanguage::Python,
                symbols: &["Converter.convert".into()],
                interface: &interface,
                runtime_image_id: &image,
                cases: &cases,
                preflight_cases: None,
            },
        )
        .unwrap();
        composer_integration::preflight_verified_process_component(
            &component,
            &root.join("preflight"),
        )
        .unwrap();
        let mut wrong = component.clone();
        wrong.contract_cases[0].expected_output = json!({"text":"15"});
        assert!(matches!(
            composer_integration::preflight_verified_process_component(&wrong, &root.join("wrong")),
            Err(composer_integration::PolyglotError::OutputMismatch { .. })
        ));
        fs::write(
            capsule.join("context/manifests/setup.cfg"),
            "[options]\ninstall_requires=click\n",
        )
        .unwrap();
        assert!(
            composer_integration::provision_verified_manifest(
                &capsule,
                &root.join("tampered"),
                "python",
                &cache,
                &image
            )
            .is_err()
        );
        assert!(!root.join("tampered").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires reviewed local IDNA wheelhouse and immutable Python image"]
    fn live_instance_class_dependency_capsule() {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        struct Select;
        impl CompositionModel for Select {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                assert_eq!(
                    input["input"]["candidates"][0]["symbol"],
                    "Converter.convert"
                );
                assert!(!input.to_string().contains("expected_output"));
                Ok(json!({"candidate_id":"call-0"}).to_string())
            }
        }
        let image = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let cache =
            std::path::PathBuf::from(std::env::var("COMPOSER_INSTANCE_WHEELHOUSE").unwrap());
        let root = std::env::temp_dir().join(format!(
            "composer-instance-capsule-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let source = root.join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("LICENSE"), "MIT License\n").unwrap();
        fs::write(source.join("convert.py"), "import idna\nclass Converter:\n    def __init__(self):\n        self.encoding = 'ascii'\n    def convert(self, text: str) -> str:\n        return idna.encode(text).decode(self.encoding)\n").unwrap();
        fs::write(source.join("setup.cfg"), "[metadata]\nname=fixture\nversion=1\n[options]\ninstall_requires=idna==3.20\npython_requires=>=3.8,<4\n").unwrap();
        let graph = analyze_repository(&source).unwrap();
        let seed = graph
            .symbols
            .iter()
            .find(|s| s.name == "Converter")
            .unwrap();
        let capsule = root.join("capsule");
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "instance-dependency".into(),
                description: "Encode domain".into(),
                seed_symbol_ids: vec![seed.id.clone()],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let proof = composer_integration::provision_verified_manifest(
            &capsule,
            &root.join("provision"),
            "python",
            &cache,
            &image,
        )
        .unwrap();
        assert_eq!(proof["manifest"]["path"], "setup.cfg");
        assert_eq!(proof["manifest_requirements"], json!({"idna":"==3.20"}));
        assert_eq!(proof["resolution"]["package_count"], 1);
        assert_eq!(proof["network_disabled_during_installation"], true);
        let runtime = proof["runtime_image_id"].as_str().unwrap();
        assert_ne!(runtime, image);
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({"description":"Encode domain","input":[{"name":"domain","kind":"text","description":"domain name"}],"output":[{"name":"ascii","kind":"text","description":"ASCII domain"}]})).unwrap();
        let cases = vec![
            PolyglotContractCase {
                input: json!({"domain":"b\u{00fc}cher.de"}),
                expected_output: json!({"ascii":"xn--bcher-kva.de"}),
            },
            PolyglotContractCase {
                input: json!({"domain":"example.com"}),
                expected_output: json!({"ascii":"example.com"}),
            },
            PolyglotContractCase {
                input: json!({"domain":"caf\u{00e9}.fr"}),
                expected_output: json!({"ascii":"xn--caf-dma.fr"}),
            },
        ];
        let component = prepare_library_process(
            &Select,
            LibraryProcessRequest {
                original: &capsule,
                derived: &root.join("derived"),
                entry: Path::new("convert.py"),
                language: SourceLanguage::Python,
                symbols: &["Converter.convert".into()],
                interface: &interface,
                runtime_image_id: runtime,
                cases: &cases,
                preflight_cases: None,
            },
        )
        .unwrap();
        composer_integration::preflight_verified_process_component(
            &component,
            &root.join("preflight"),
        )
        .unwrap();
        let mut wrong = component.clone();
        wrong.contract_cases[0].expected_output = json!({"ascii":"wrong.example"});
        assert!(matches!(
            composer_integration::preflight_verified_process_component(&wrong, &root.join("wrong")),
            Err(composer_integration::PolyglotError::OutputMismatch { .. })
        ));
        let empty = root.join("empty-cache");
        fs::create_dir(&empty).unwrap();
        assert!(
            composer_integration::provision_verified_manifest(
                &capsule,
                &root.join("missing"),
                "python",
                &empty,
                &image
            )
            .is_err()
        );
        println!(
            "DEPENDENCY_FIXTURE_EVIDENCE {}",
            serde_json::to_string(&proof).unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires exact reviewed source and cache, immutable local Node image, explicit owner diagnostic authorization"]
    fn live_reviewed_default_export_with_dependency() {
        reviewed_default_export_diagnostic("baseline");
    }

    #[test]
    #[ignore = "requires exact reviewed source, cache, Docker image and owner diagnostic authorization"]
    fn live_reviewed_default_export_recovers_from_wrong_selection() {
        reviewed_default_export_diagnostic("adverse");
    }

    #[test]
    #[ignore = "requires real local Ollama, exact reviewed source, cache, Docker image and owner diagnostic authorization"]
    fn live_reviewed_default_export_model_recovery() {
        reviewed_default_export_diagnostic("live");
    }

    fn reviewed_default_export_diagnostic(mode: &str) {
        use composer_intelligence::{
            CapsuleOptions, SymbolKind, analyze_repository, create_feature_capsule,
        };
        struct Select<'a>(&'a str);
        impl CompositionModel for Select<'_> {
            fn complete(&self, system: &str, input: &serde_json::Value) -> Result<String, String> {
                let choices = input["input"]["candidates"].as_array().unwrap();
                assert!(!input.to_string().contains("expected_output"));
                println!("DIAGNOSTIC_CHOICES {}", json!(choices));
                if self.0 == "live" {
                    let model = crate::HttpCompositionModel {
                        provider: crate::ModelProvider::Ollama,
                        model: "qwen2.5:3b-instruct".into(),
                    };
                    let response = model.complete(system, input)?;
                    let selected: serde_json::Value =
                        serde_json::from_str(&response).map_err(|_| "invalid model JSON")?;
                    println!("LIVE_MODEL_SELECTION {}", selected["candidate_id"]);
                    return Ok(response);
                }
                if self.0 == "adverse" {
                    let choice = ["trimEnd", "trimStart", "startIndex"]
                        .iter()
                        .find_map(|name| choices.iter().find(|c| c["symbol"] == *name))
                        .expect("at least one wrong candidate remains");
                    println!("ADVERSE_MODEL_SELECTION {}", choice["symbol"]);
                    return Ok(json!({"candidate_id":choice["candidate_id"]}).to_string());
                }
                let choice = choices
                    .iter()
                    .find(|c| c["symbol"] == "default")
                    .or_else(|| choices.iter().find(|c| c["symbol"] == "trimmest"))
                    .unwrap();
                Ok(json!({"candidate_id":choice["candidate_id"]}).to_string())
            }
        }
        let root = std::path::PathBuf::from(std::env::var("COMPOSER_TRIM_DIAGNOSTIC").unwrap());
        let image = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        let source = root.join("source");
        let graph = analyze_repository(&source).unwrap();
        let entry = Path::new("index.js");
        let syms = graph
            .symbols
            .iter()
            .filter(|s| {
                s.file_path == entry
                    && s.parent_symbol_id.is_none()
                    && s.kind == SymbolKind::Function
            })
            .collect::<Vec<_>>();
        assert!(!syms.is_empty());
        let capsule = root.join("capsule");
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "trim-diagnostic".into(),
                description: "Trim surrounding whitespace".into(),
                seed_symbol_ids: syms.iter().map(|s| s.id.clone()).collect(),
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let proof = composer_integration::provision_verified_manifest(
            &capsule,
            &root.join("provision"),
            "npm",
            &root.join("cache"),
            &image,
        )
        .unwrap();
        println!("DIAGNOSTIC_RUNTIME {}", proof["runtime_image_id"]);
        assert_eq!(
            proof["manifest_requirements"],
            json!({"is-whitespace-code-point":"1.0.1"})
        );
        let fixture: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("fixture.json")).unwrap()).unwrap();
        let interface: ReviewedProcessInterface =
            serde_json::from_value(fixture["slots"][1]["interface"].clone()).unwrap();
        let cases: Vec<PolyglotContractCase> =
            serde_json::from_value(fixture["slots"][1]["contract_cases"].clone()).unwrap();
        assert_eq!(cases.len(), 6);
        let component = prepare_library_process(
            &Select(mode),
            LibraryProcessRequest {
                original: &capsule,
                derived: &root.join("derived"),
                entry,
                language: SourceLanguage::JavaScript,
                symbols: &syms.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
                interface: &interface,
                runtime_image_id: proof["runtime_image_id"].as_str().unwrap(),
                cases: &cases,
                preflight_cases: if mode == "baseline" {
                    None
                } else {
                    Some(&cases)
                },
            },
        )
        .unwrap();
        composer_integration::preflight_verified_process_component(
            &component,
            &root.join("preflight"),
        )
        .unwrap();
        let mut wrong = component.clone();
        wrong.contract_cases[0].expected_output = json!({"trimmed":"wrong oracle"});
        assert!(matches!(
            composer_integration::preflight_verified_process_component(&wrong, &root.join("wrong")),
            Err(composer_integration::PolyglotError::OutputMismatch { .. })
        ));
        println!("TRIM_DIAGNOSTIC six positive contracts and one wrong-oracle refusal");
    }

    #[test]
    #[ignore = "requires immutable local Node Docker image"]
    fn live_nested_js_scalar_capsule() {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        struct Select;
        impl CompositionModel for Select {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                assert!(!input.to_string().contains("expected_output"));
                Ok(json!({"candidate_id":"call-0"}).to_string())
            }
        }
        let image = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        let root = std::env::temp_dir().join(format!(
            "composer-nested-js-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = root.join("source");
        fs::create_dir_all(source.join("src")).unwrap();
        fs::write(source.join("LICENSE"), "MIT License\\n").unwrap();
        fs::write(
            source.join("package.json"),
            r#"{"name":"nested-fixture","version":"1.0.0","dependencies":{}}"#,
        )
        .unwrap();
        fs::write(source.join("src/count.js"),r#"const {tokens}=require("./tokens.js"); module.exports=function count(text){return tokens(text).length;};"#).unwrap();
        fs::write(source.join("src/tokens.js"),r#"exports.tokens=function tokens(text){return text.trim().split(/\s+/).filter(Boolean);};"#).unwrap();
        let graph = analyze_repository(&source).unwrap();
        let seed = graph
            .symbols
            .iter()
            .find(|s| s.file_path == Path::new("src/count.js") && s.name == "count")
            .or_else(|| {
                graph
                    .symbols
                    .iter()
                    .find(|s| s.file_path == Path::new("src/count.js"))
            })
            .expect("analyzed nested entry");
        let capsule = root.join("capsule");
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "nested-js".into(),
                description: "Count whitespace tokens".into(),
                seed_symbol_ids: vec![seed.id.clone()],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let verified = verify_capsule(&capsule).unwrap();
        assert!(
            verified
                .manifest
                .included_source_files
                .contains(&Path::new("src/tokens.js").to_path_buf())
        );
        let interface:ReviewedProcessInterface=serde_json::from_value(json!({"description":"Count whitespace separated tokens","input":[{"name":"text","kind":"text","description":"text"}],"output":[{"name":"count","kind":"integer","description":"token count"}]})).unwrap();
        let cases = [
            ("Tea & Coffee", 3),
            ("A-B Box", 2),
            ("", 0),
            ("  a\t b\n c  ", 3),
            ("\u{00e9}  beans", 2),
            ("&", 1),
        ]
        .into_iter()
        .map(|(text, count)| PolyglotContractCase {
            input: json!({"text":text}),
            expected_output: json!({"count":count}),
        })
        .collect::<Vec<_>>();
        let cache = root.join("cache");
        fs::create_dir(&cache).unwrap();
        let proof = composer_integration::provision_verified_manifest(
            &capsule,
            &root.join("provision"),
            "npm",
            &cache,
            &image,
        )
        .unwrap();
        assert_eq!(proof["manifest_requirements"], json!({}));
        let component = prepare_library_process(
            &Select,
            LibraryProcessRequest {
                original: &capsule,
                derived: &root.join("derived"),
                entry: Path::new("src/count.js"),
                language: SourceLanguage::JavaScript,
                symbols: &["default".into()],
                interface: &interface,
                runtime_image_id: &image,
                cases: &cases,
                preflight_cases: None,
            },
        )
        .unwrap();
        composer_integration::preflight_verified_process_component(
            &component,
            &root.join("preflight"),
        )
        .unwrap();
        let mut wrong = component.clone();
        wrong.contract_cases[0].expected_output = json!({"count":2});
        assert!(matches!(
            composer_integration::preflight_verified_process_component(&wrong, &root.join("wrong")),
            Err(composer_integration::PolyglotError::OutputMismatch { .. })
        ));
        println!(
            "NESTED_JS_FIXTURE={} six actual positive contracts and one wrong-oracle refusal",
            root.display()
        );
    }

    #[test]
    #[ignore = "requires immutable local Python Docker image"]
    fn live_src_package_defaulted_callable_preserves_import_closure() {
        live_nested_package_fixture("src/", false);
    }

    #[test]
    #[ignore = "requires immutable local Python Docker image"]
    fn live_root_package_defaulted_callable_preserves_import_closure() {
        live_nested_package_fixture("", false);
    }

    #[test]
    #[ignore = "requires immutable local Python Docker image"]
    fn live_workspace_src_package_uses_manifest_root() {
        live_nested_package_fixture("modules/billing/src/", false);
    }

    #[test]
    #[ignore = "requires immutable local Python Docker image"]
    fn live_split_workspace_packages_use_multiple_manifest_roots() {
        live_nested_package_fixture("modules/billing/src/", true);
    }

    fn live_nested_package_fixture(prefix: &str, split: bool) {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        struct Select;
        impl CompositionModel for Select {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                let choices = input["input"]["candidates"].as_array().unwrap();
                assert!(!input.to_string().contains("expected_output"));
                let c = choices.iter().find(|c| c["symbol"] == "convert").unwrap();
                Ok(json!({"candidate_id":c["candidate_id"]}).to_string())
            }
        }
        let image = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let root = std::env::temp_dir().join(format!(
            "composer-src-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join(format!("source/{prefix}garden/nested"))).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let source = root.join("source");
        for (path, body) in [
            ("LICENSE", "MIT License\n"),
            (
                "pyproject.toml",
                "[project]\nname='garden-fixture'\nversion='1.0'\ndependencies=[]\n",
            ),
            (
                "src/garden/__init__.py",
                "from garden.defaults import OFFSET\n",
            ),
            ("src/garden/defaults.py", "OFFSET = 2\n"),
            ("src/garden/nested/__init__.py", ""),
            (
                "src/garden/nested/helper.py",
                "def multiply(n):\n    return n * 3\n",
            ),
            (
                "src/garden/nested/entry.py",
                "from garden import OFFSET\nfrom . import helper\ndef convert(n: int, prefix: str = 'v') -> str:\n    return prefix + str(helper.multiply(n) + OFFSET)\n",
            ),
            ("src/garden/unrelated.py", "unused = 1\n"),
        ] {
            fs::write(
                source.join(if let Some(relative) = path.strip_prefix("src/") {
                    format!("{prefix}{relative}")
                } else if path == "pyproject.toml" {
                    format!(
                        "{}pyproject.toml",
                        prefix.strip_suffix("src/").unwrap_or(prefix)
                    )
                } else {
                    path.to_owned()
                }),
                body,
            )
            .unwrap();
        }
        if split {
            fs::create_dir_all(source.join("modules/rates/rates")).unwrap();
            fs::write(
                source.join("modules/rates/pyproject.toml"),
                "[project]\nname='rates-fixture'\nversion='1.0'\ndependencies=[]\n",
            )
            .unwrap();
            fs::write(source.join("modules/rates/rates/__init__.py"), "").unwrap();
            fs::write(
                source.join("modules/rates/rates/tax.py"),
                "def adjusted(n):\n    return n * 3\n",
            )
            .unwrap();
            fs::write(
                source.join(format!("{prefix}garden/nested/helper.py")),
                "from rates.tax import adjusted\ndef multiply(n):\n    return adjusted(n)\n",
            )
            .unwrap();
        }
        let entry_path = format!("{prefix}garden/nested/entry.py");
        let entry = Path::new(&entry_path);
        let graph = analyze_repository(&source).unwrap();
        let seed = graph.symbols.iter().find(|s| s.name == "convert").unwrap();
        let capsule = root.join("capsule");
        let proof = create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "src-package".into(),
                description: "Format value".into(),
                seed_symbol_ids: vec![seed.id.clone()],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        for path in [
            "src/garden/__init__.py",
            "src/garden/defaults.py",
            "src/garden/nested/__init__.py",
            "src/garden/nested/helper.py",
        ] {
            assert!(
                proof
                    .manifest
                    .included_source_files
                    .contains(&std::path::PathBuf::from(format!("{prefix}{}", &path[4..]))),
                "missing {path}"
            );
        }
        assert!(
            !proof
                .manifest
                .included_source_files
                .contains(&std::path::PathBuf::from(format!(
                    "{prefix}garden/unrelated.py"
                )))
        );
        let interface: ReviewedProcessInterface=serde_json::from_value(json!({"description":"Format number","input":[{"name":"number","kind":"integer","description":"integer"}],"output":[{"name":"text","kind":"text","description":"result"}]})).unwrap();
        let cases = [(4, "v14"), (0, "v2"), (-3, "v-7")]
            .into_iter()
            .map(|(n, v)| PolyglotContractCase {
                input: json!({"number":n}),
                expected_output: json!({"text":v}),
            })
            .collect::<Vec<_>>();
        if split {
            assert!(
                proof
                    .manifest
                    .included_source_files
                    .contains(&std::path::PathBuf::from("modules/rates/rates/tax.py"))
            );
            let plan = python_roots(&proof.manifest, &entry_path).unwrap();
            assert_eq!(plan.roots, vec!["modules/billing/src", "modules/rates"]);
        }
        let inventory = composer_integration::inspect_unary_source(
            "Python",
            entry.to_str().unwrap(),
            &fs::read_to_string(source.join(entry)).unwrap(),
        );
        assert_eq!(
            inventory
                .iter()
                .map(|a| a.symbol.as_str())
                .collect::<Vec<_>>(),
            vec!["convert"]
        );
        let component = prepare_library_process(
            &Select,
            LibraryProcessRequest {
                original: &capsule,
                derived: &root.join("derived"),
                entry,
                language: SourceLanguage::Python,
                symbols: &["convert".into()],
                interface: &interface,
                runtime_image_id: &image,
                cases: &cases,
                preflight_cases: None,
            },
        )
        .unwrap();
        composer_integration::preflight_verified_process_component(
            &component,
            &root.join("preflight"),
        )
        .unwrap();
    }

    #[test]
    fn verified_python_roots_refuse_shadowing_and_duplicate_modules() {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        let root = std::env::temp_dir().join(format!(
            "composer-root-conflict-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = root.join("source");
        for (path, body) in [
            ("a/pyproject.toml", "[project]\nname='a'\nversion='1.0'\n"),
            ("b/pyproject.toml", "[project]\nname='b'\nversion='1.0'\n"),
            ("a/shared/__init__.py", ""),
            ("a/shared/entry.py", "def convert(n):\n    return n\n"),
            ("b/shared/helper.py", "def helper(n):\n    return n\n"),
        ] {
            let file = source.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, body).unwrap();
        }
        fs::write(source.join("LICENSE"), "MIT License").unwrap();
        let graph = analyze_repository(&source).unwrap();
        let ids = graph
            .symbols
            .iter()
            .filter(|s| matches!(s.name.as_str(), "convert" | "helper"))
            .map(|s| s.id.clone())
            .collect();
        let capsule = create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "root-conflict".into(),
                description: "test conflicting modules".into(),
                seed_symbol_ids: ids,
                output_dir: root.join("capsule"),
            },
        )
        .unwrap();
        let result = python_roots(&capsule.manifest, "a/shared/entry.py");
        assert!(
            matches!(result,Err(ref message) if message=="ambiguous Python package shadowing"),
            "{result:?}"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires pinned local Node Docker image"]
    fn live_hyphenated_source_adapter_checks_safe_integer_boundaries() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let root = std::env::temp_dir().join(format!(
            "composer-hyphenated-js-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _scratch = Scratch(root.clone());
        let entry = "src/math/number-check/isEvenNumber.js";
        let source = root.join(entry);
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            source,
            "export default function isEvenNumber(n){return n % 2 === 0;}",
        )
        .unwrap();
        let wrapper = render(
            SourceLanguage::JavaScript,
            entry,
            "default",
            &[("value".into(), ApiScalar::Integer)],
            &("even".into(), ApiScalar::Boolean),
            None,
        )
        .unwrap();
        fs::write(root.join("bridge.cjs"), wrapper).unwrap();
        let image = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        assert!(
            image.len() == 71
                && image.starts_with("sha256:")
                && image[7..]
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        let inspect = Command::new("docker")
            .args(["image", "inspect", "--format", "{{.Id}}", &image])
            .output()
            .unwrap();
        assert!(inspect.status.success());
        assert_eq!(String::from_utf8(inspect.stdout).unwrap().trim(), image);
        let run = |input: serde_json::Value| {
            let mut child = Command::new("docker")
                .args([
                    "run",
                    "--rm",
                    "-i",
                    "--pull=never",
                    "--network=none",
                    "--ipc=none",
                    "--read-only",
                    "--cap-drop=ALL",
                    "--security-opt=no-new-privileges",
                    "--pids-limit=32",
                    "--memory=256m",
                    "--cpus=1",
                    "--user",
                    "65534:65534",
                    "--mount",
                    &format!("type=bind,source={},target=/input,readonly", root.display()),
                    "--entrypoint",
                    "timeout",
                    &image,
                    "15",
                    "node",
                    "/input/bridge.cjs",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.to_string().as_bytes())
                .unwrap();
            child.wait_with_output().unwrap()
        };
        for (n, expected) in [
            (0_i64, true),
            (3, false),
            (4294967297, false),
            (4294967298, true),
            (9007199254740991, false),
        ] {
            let result = run(json!({"value":n}));
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap(),
                json!({"even":expected})
            );
        }
        assert!(!run(json!({"value":9007199254740992_i64})).status.success());
        assert!(!run(json!({"value":"2"})).status.success());
        println!("5 independent safe-integer cases and 2 invalid-input rejections passed");
    }

    #[test]
    fn adapter_rejects_injection_and_uses_typed_scalar_guards() {
        let fields = vec![("text".into(), ApiScalar::Text)];
        let output = ("length".into(), ApiScalar::Integer);
        for (lang, entry) in [
            (SourceLanguage::Python, "main.py"),
            (SourceLanguage::JavaScript, "index.js"),
            (
                SourceLanguage::JavaScript,
                "src/math/number-check/isEvenNumber.js",
            ),
        ] {
            assert!(
                render(lang, entry, "length", &fields, &output, None)
                    .unwrap()
                    .contains("wrong result type")
            );
            assert!(render(lang, "../evil.py", "length", &fields, &output, None).is_err());
            assert!(render(lang, entry, "x;evil", &fields, &output, None).is_err());
        }
    }
}

#[cfg(test)]
mod list_projection_tests {
    fn list_length_projection_allowed(interface: &ReviewedProcessInterface) -> bool {
        reviewed_list_projection(interface) == Some(ListProjection::Length)
    }
    fn render_list_length(
        entry: &str,
        symbol: &str,
        fields: &[(String, ApiScalar)],
        output: &(String, ApiScalar),
    ) -> Result<String, String> {
        render_list_projection(entry, symbol, fields, output, ListProjection::Length)
    }
    use super::*;
    #[test]
    fn projection_candidate_requires_count_contract_and_exact_scalar_interface() {
        let mut interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Count Unicode grapheme clusters",
            "input":[{"name":"text","kind":"text","description":"input"}],
            "output":[{"name":"count","kind":"integer","description":"result"}]
        }))
        .unwrap();
        assert!(list_length_projection_allowed(&interface));
        interface.description = "Convert text into a numeric identifier".into();
        assert!(!list_length_projection_allowed(&interface));
        interface.description = "Count items".into();
        interface.output[0].kind = ApiScalar::Text;
        assert!(!list_length_projection_allowed(&interface));
    }

    #[test]
    fn nonempty_requires_explicit_existence_operation_and_boolean_output() {
        let mut interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Check whether any matches exist",
            "input":[{"name":"text","kind":"text","description":"input"}],
            "output":[{"name":"found","kind":"boolean","description":"result"}]
        }))
        .unwrap();
        assert_eq!(
            reviewed_list_projection(&interface),
            Some(ListProjection::Nonempty)
        );
        for purpose in [
            "Check whether all matches exist",
            "Check whether no matches exist",
            "Check whether any match is invalid",
            "Check whether any matches do not exist",
            "Count matches",
            "Validate text",
        ] {
            interface.description = purpose.into();
            assert_eq!(reviewed_list_projection(&interface), None);
        }
        interface.description = "Determine whether any matches exist".into();
        interface.output[0].kind = ApiScalar::Integer;
        assert_eq!(reviewed_list_projection(&interface), None);
    }

    #[test]
    fn projected_bridge_is_bounded_and_direct_bridge_unchanged() {
        let fields = vec![("text".into(), ApiScalar::Text)];
        let output = ("count".into(), ApiScalar::Integer);
        let direct = render(
            SourceLanguage::JavaScript,
            "index.js",
            "default",
            &fields,
            &output,
            None,
        )
        .unwrap();
        let projected = render_list_length("index.js", "default", &fields, &output).unwrap();
        assert!(!direct.contains("wrong collection shape"));
        assert!(projected.contains("collection.length>4096"));
        assert!(projected.contains("getOwnPropertyDescriptor"));
        assert!(projected.contains("wrong result type"));
        assert!(
            render_list_length(
                "index.js",
                "default",
                &fields,
                &("count".into(), ApiScalar::Boolean)
            )
            .is_err()
        );
    }

    #[test]
    #[ignore = "requires pinned cached Node Docker image; first-party fixture only"]
    fn live_owned_projection_selection_and_preflight() {
        owned_projection_selection_and_preflight(ListProjection::Length);
    }

    #[test]
    #[ignore = "requires pinned cached Node Docker image; first-party fixture only"]
    fn live_owned_nonempty_selection_and_preflight() {
        owned_projection_selection_and_preflight(ListProjection::Nonempty);
    }

    fn owned_projection_selection_and_preflight(operation: ListProjection) {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        struct Select(ListProjection);
        impl CompositionModel for Select {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                assert!(!input.to_string().contains("expected_output"));
                let choices = input["input"]["candidates"].as_array().unwrap();
                let projected = choices
                    .iter()
                    .find(|c| c["output_projection"]["operation"] == self.0.name())
                    .expect("missing typed projection candidate");
                assert_eq!(projected["symbol"], "default");
                assert_eq!(projected["output_projection"]["max_items"], 4096);
                assert!(
                    choices
                        .iter()
                        .any(|c| c["symbol"] == "default" && c.get("output_projection").is_none())
                );
                Ok(json!({"candidate_id":projected["candidate_id"]}).to_string())
            }
        }
        let image = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        let root = std::env::temp_dir().join(format!(
            "composer-owned-projection-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let source = root.join("source");
        fs::create_dir(&source).unwrap();
        fs::write(
            source.join("index.js"),
            r#"module.exports = function split(text) {
            const items = [];
            if(text !== "") for(const item of text.split("|")) items.push(item);
            return items;
        };"#,
        )
        .unwrap();
        fs::write(
            source.join("LICENSE"),
            "Locally authored fixture; no external source.
",
        )
        .unwrap();
        let analysis = analyze_repository(&source).unwrap();
        let seeds = analysis
            .symbols
            .iter()
            .filter(|s| s.file_path == Path::new("index.js"))
            .map(|s| s.id.clone())
            .collect::<Vec<_>>();
        assert!(!seeds.is_empty());
        let capsule = root.join("capsule");
        create_feature_capsule(
            &analysis,
            &CapsuleOptions {
                capability_id: "owned-projection".into(),
                description: "owned delimiter fixture".into(),
                seed_symbol_ids: seeds,
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let before = verify_capsule(&capsule)
            .unwrap()
            .verification
            .manifest_sha256;
        let interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":match operation { ListProjection::Length => "Count pipe separated items in text", ListProjection::Nonempty => "Check whether any pipe separated items exist in text" },
            "input":[{"name":"text","kind":"text","description":"input"}],
            "output":[{"name":"count","kind":kind(operation.scalar()),"description":"result"}]
        }))
        .unwrap();
        let cases = vec![
            PolyglotContractCase {
                input: json!({"text":""}),
                expected_output: json!({"count":match operation { ListProjection::Length => json!(0), ListProjection::Nonempty => json!(false) }}),
            },
            PolyglotContractCase {
                input: json!({"text":"a"}),
                expected_output: json!({"count":match operation { ListProjection::Length => json!(1), ListProjection::Nonempty => json!(true) }}),
            },
            PolyglotContractCase {
                input: json!({"text":"a|b|c"}),
                expected_output: json!({"count":match operation { ListProjection::Length => json!(3), ListProjection::Nonempty => json!(true) }}),
            },
        ];
        let derived = root.join("derived");
        let component = prepare_library_process(
            &Select(operation),
            LibraryProcessRequest {
                original: &capsule,
                derived: &derived,
                entry: Path::new("index.js"),
                language: SourceLanguage::JavaScript,
                symbols: &["default".into()],
                interface: &interface,
                runtime_image_id: &image,
                cases: &cases,
                preflight_cases: Some(&cases),
            },
        )
        .unwrap();
        let bridge = fs::read_to_string(
            component
                .capsule_root
                .join("source/composer_library_process.cjs"),
        )
        .unwrap();
        assert!(bridge.contains("wrong collection shape"));
        assert_eq!(
            before,
            verify_capsule(&capsule)
                .unwrap()
                .verification
                .manifest_sha256
        );
        verify_capsule(&component.capsule_root).unwrap();
        let mut wrong = component.clone();
        wrong.contract_cases[0].expected_output = json!({"count":match operation { ListProjection::Length => json!(7), ListProjection::Nonempty => json!(true) }});
        assert!(matches!(
            composer_integration::preflight_verified_process_component(
                &wrong,
                &root.join("negative")
            ),
            Err(composer_integration::PolyglotError::OutputMismatch { .. })
        ));
        println!(
            "OWNED_PROJECTION_SELECTION_PASS: 3 Docker preflight cases; wrong independent oracle rejected; parent unchanged"
        );
    }
    #[test]
    #[ignore = "requires local Node; only first-party generated fixtures"]
    fn live_owned_list_length_bridge() {
        owned_list_bridge(ListProjection::Length);
    }

    #[test]
    #[ignore = "requires local Node; only first-party generated fixtures"]
    fn live_owned_list_nonempty_bridge() {
        owned_list_bridge(ListProjection::Nonempty);
    }

    fn owned_list_bridge(operation: ListProjection) {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let root = std::env::temp_dir().join(format!(
            "composer-list-projection-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("index.js"),r#"module.exports = function split(s) {
            if(s==="wrong") return "abc";
            if(s==="mixed") return ["a",1];
            if(s==="sparse") return new Array(2);
            if(s==="getter") return Object.defineProperty(["a"],"0",{get(){throw Error("getter invoked")}});
            if(s==="large") return Array(4097).fill("");
            if(s==="payload") return ["x".repeat(1048576)];
            if(s==="surrogate") return ["\uD800"];
            return s==="" ? [] : s.split("|");
        };"#).unwrap();
        let fields = vec![("text".into(), ApiScalar::Text)];
        let output = ("count".into(), operation.scalar());
        fs::write(
            root.join("bridge.cjs"),
            render_list_projection("index.js", "default", &fields, &output, operation).unwrap(),
        )
        .unwrap();
        let run = |value: &str| {
            let mut child = Command::new("node")
                .arg(root.join("bridge.cjs"))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(json!({"text":value}).to_string().as_bytes())
                .unwrap();
            child.wait_with_output().unwrap()
        };
        for (input, count) in [
            ("", 0),
            ("a", 1),
            ("e\u{301}|\u{1f469}\u{200d}\u{1f4bb}", 2),
            ("a|b|c", 3),
        ] {
            let result = run(input);
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap(),
                json!({"count":match operation {ListProjection::Length => json!(count), ListProjection::Nonempty => json!(count > 0)}})
            );
        }
        for input in [
            "wrong",
            "mixed",
            "sparse",
            "getter",
            "large",
            "payload",
            "surrogate",
        ] {
            let result = run(input);
            assert!(!result.status.success(), "{input}");
            assert!(result.stdout.is_empty());
        }
        println!("4 independent count cases and 7 invalid collection cases passed");
    }
}

#[cfg(test)]
mod python_list_projection_tests {
    use super::*;
    #[test]
    fn python_projection_uses_separate_evidence_and_exact_interface() {
        let mut interface: ReviewedProcessInterface = serde_json::from_value(json!({
            "description":"Count tokens in text",
            "input":[{"name":"text","kind":"text","description":"input"}],
            "output":[{"name":"count","kind":"integer","description":"result"}]
        }))
        .unwrap();
        let source = "def tokens(s: str) -> list[str]:\n return s.split()\ndef scalar(s: str) -> str:\n return s\n";
        assert_eq!(
            python_projection_symbols(&interface, "tool.py", source),
            BTreeSet::from(["tokens".into()])
        );
        interface.description = "Convert text into identifier".into();
        assert!(python_projection_symbols(&interface, "tool.py", source).is_empty());
    }

    #[test]
    fn python_renderer_preserves_package_plan_and_rejects_class_projection() {
        let fields = vec![("text".into(), ApiScalar::Text)];
        let output = ("count".into(), ApiScalar::Integer);
        let plan = PythonRoots {
            roots: vec!["src".into()],
            module: "pkg.tool".into(),
            direct: false,
        };
        let code = render_python_list_projection(
            "src/pkg/tool.py",
            "tokens",
            &fields,
            &output,
            ListProjection::Length,
            Some(&plan),
        )
        .unwrap();
        assert!(code.contains("unexpected module origin"));
        assert!(code.contains("type(collection) is not list"));
        assert!(code.contains("len(collection)>4096"));
        assert!(code.contains("errors=\"strict\""));
        assert!(
            render_python_list_projection(
                "tool.py",
                "C.tokens",
                &fields,
                &output,
                ListProjection::Length,
                None
            )
            .is_err()
        );
    }

    #[test]
    #[ignore = "requires local Python; first-party fixture only"]
    fn live_owned_python_list_bridge() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let root = std::env::temp_dir().join(format!(
            "composer-py-list-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(
            root.join("tool.py"),
            r#"class Fancy(list): pass
def tokens(s: str) -> list[str]:
    if s=="wrong": return "abc"
    if s=="mixed": return ["a",1]
    if s=="tuple": return ("a",)
    if s=="subclass": return Fancy(["a"])
    if s=="large": return [""]*4097
    if s=="payload": return ["x"*1048576]
    if s=="surrogate": return ["\ud800"]
    return s.split("|") if s else []
"#,
        )
        .unwrap();
        for operation in [ListProjection::Length, ListProjection::Nonempty] {
            let fields = vec![("text".into(), ApiScalar::Text)];
            let output = ("count".into(), operation.scalar());
            let bridge = root.join(format!("{}.py", operation.name()));
            fs::write(
                &bridge,
                render_python_list_projection(
                    "tool.py", "tokens", &fields, &output, operation, None,
                )
                .unwrap(),
            )
            .unwrap();
            let run = |value: &str| {
                let mut child = Command::new("python")
                    .arg(&bridge)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap();
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(json!({"text":value}).to_string().as_bytes())
                    .unwrap();
                child.wait_with_output().unwrap()
            };
            for (input, count) in [
                ("", 0),
                ("a", 1),
                ("e\u{301}|\u{1f469}\u{200d}\u{1f4bb}", 2),
                ("a|b|c", 3),
            ] {
                let result = run(input);
                assert!(
                    result.status.success(),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap(),
                    json!({"count":match operation {ListProjection::Length => json!(count),ListProjection::Nonempty=>json!(count>0)}})
                );
            }
            for input in [
                "wrong",
                "mixed",
                "tuple",
                "subclass",
                "large",
                "payload",
                "surrogate",
            ] {
                let result = run(input);
                assert!(!result.status.success(), "{input}");
                assert!(result.stdout.is_empty());
            }
        }
        println!(
            "PYTHON_PROJECTION_RUNTIME_PASS: 8 valid cases, 14 malformed collection rejections"
        );
    }

    #[test]
    #[ignore = "requires pinned cached Python Docker image; first-party fixture only"]
    fn live_owned_python_projection_selection_and_preflight() {
        use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
        struct Select(ListProjection);
        impl CompositionModel for Select {
            fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
                assert!(!input.to_string().contains("expected_output"));
                let choices = input["input"]["candidates"].as_array().unwrap();
                let projected = choices
                    .iter()
                    .find(|c| c["output_projection"]["operation"] == self.0.name())
                    .expect("missing projected candidate");
                assert_eq!(projected["symbol"], "tokens");
                assert!(
                    choices
                        .iter()
                        .any(|c| c["symbol"] == "tokens" && c.get("output_projection").is_none())
                );
                Ok(json!({"candidate_id":projected["candidate_id"]}).to_string())
            }
        }
        let image = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let root = std::env::temp_dir().join(format!(
            "composer-owned-py-projection-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let source = root.join("source");
        fs::create_dir(&source).unwrap();
        fs::write(
            source.join("tool.py"),
            "def tokens(s: str) -> list[str]:\n    return s.split()\n",
        )
        .unwrap();
        fs::write(
            source.join("LICENSE"),
            "Locally authored fixture; no external source.\n",
        )
        .unwrap();
        let analysis = analyze_repository(&source).unwrap();
        let seed = analysis
            .symbols
            .iter()
            .find(|s| s.name == "tokens")
            .unwrap();
        let capsule = root.join("capsule");
        create_feature_capsule(
            &analysis,
            &CapsuleOptions {
                capability_id: "owned-py-list".into(),
                description: "owned whitespace fixture".into(),
                seed_symbol_ids: vec![seed.id.clone()],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let before = verify_capsule(&capsule)
            .unwrap()
            .verification
            .manifest_sha256;
        for operation in [ListProjection::Length, ListProjection::Nonempty] {
            let interface: ReviewedProcessInterface=serde_json::from_value(json!({
                "description":match operation { ListProjection::Length=>"Count whitespace separated tokens",ListProjection::Nonempty=>"Check whether any tokens exist in text"},
                "input":[{"name":"text","kind":"text","description":"input"}],
                "output":[{"name":"count","kind":kind(operation.scalar()),"description":"result"}]
            })).unwrap();
            let cases=[("",0),("a",1),("a b c",3)].into_iter().map(|(input,count)|PolyglotContractCase{
                input:json!({"text":input}),expected_output:json!({"count":match operation {ListProjection::Length=>json!(count),ListProjection::Nonempty=>json!(count>0)}})
            }).collect::<Vec<_>>();
            let derived = root.join(operation.name());
            let component = prepare_library_process(
                &Select(operation),
                LibraryProcessRequest {
                    original: &capsule,
                    derived: &derived,
                    entry: Path::new("tool.py"),
                    language: SourceLanguage::Python,
                    symbols: &["tokens".into()],
                    interface: &interface,
                    runtime_image_id: &image,
                    cases: &cases,
                    preflight_cases: Some(&cases),
                },
            )
            .unwrap();
            let code = fs::read_to_string(
                component
                    .capsule_root
                    .join("source/composer_library_process.py"),
            )
            .unwrap();
            assert!(code.contains("wrong collection shape"));
            verify_capsule(&component.capsule_root).unwrap();
            let mut wrong = component.clone();
            wrong.contract_cases[0].expected_output = json!({"count":match operation {ListProjection::Length=>json!(7),ListProjection::Nonempty=>json!(true)}});
            assert!(matches!(
                composer_integration::preflight_verified_process_component(
                    &wrong,
                    &root.join(format!("negative-{}", operation.name()))
                ),
                Err(composer_integration::PolyglotError::OutputMismatch { .. })
            ));
            assert_eq!(
                before,
                verify_capsule(&capsule)
                    .unwrap()
                    .verification
                    .manifest_sha256
            );
        }
        println!(
            "PYTHON_PROJECTION_PREFLIGHT_PASS: 6 Docker positive cases, 2 wrong oracles rejected, parent unchanged"
        );
    }
}
