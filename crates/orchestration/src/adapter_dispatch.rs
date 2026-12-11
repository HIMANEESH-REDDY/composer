//! Explicitly reviewed, bounded adapter dispatch. No discovery/model authority.
use crate::{NativeAbiStage, compose_native_abi_polyglot};
use composer_integration::{
    AdapterKind, AdapterLanguage, AdapterPolicy, FfiAdapterReview, PolyglotComponent,
    PolyglotContractCase, PolyglotOptions, ProcessAdapterReview, compose_verified_polyglot,
    observe_ffi_adapter, observe_process_adapter, select_adapter, verify_capsule,
};
use composer_intelligence::SourceLanguage;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_PACKET: usize = 1024 * 1024;
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    options: PolyglotOptions,
    base_manifest_sha256: Vec<String>,
    after_component: usize,
    contracts: Vec<PolyglotContractCase>,
    routes: Vec<Route>,
    #[serde(default)]
    discovery_binding: Option<DiscoveryBinding>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscoveryBinding {
    report_sha256: String,
    slot: usize,
    #[serde(default)]
    derived: Option<DerivedBinding>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DerivedBinding {
    parent_capsule: PathBuf,
    parent_manifest_sha256: String,
    source_entrypoint: PathBuf,
    interface: crate::ReviewedProcessInterface,
    symbol: String,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Route {
    ProcessBridge {
        capsule: PathBuf,
        review: ProcessAdapterReview,
    },
    Ffi {
        capsule: PathBuf,
        review: FfiAdapterReview,
    },
}
impl Route {
    fn source_review(&self) -> &ProcessAdapterReview {
        match self {
            Self::ProcessBridge { review, .. } => review,
            Self::Ffi { review, .. } => &review.source_review,
        }
    }
    fn capsule(&self) -> &Path {
        match self {
            Self::ProcessBridge { capsule, .. } | Self::Ffi { capsule, .. } => capsule,
        }
    }
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn snapshot(source: &Path, dest: &Path, expected: &str, output: &Path) -> Result<(), String> {
    let verified = verify_capsule(source).map_err(|e| e.to_string())?;
    if verified.verification.manifest_sha256 != expected {
        return Err("reviewed capsule manifest changed".into());
    }
    if output.starts_with(&verified.root) || verified.root.starts_with(output) {
        return Err("output overlaps reviewed input".into());
    }
    fs::create_dir(dest).map_err(|e| e.to_string())?;
    for f in &verified.manifest.files {
        let path = dest.join(&f.capsule_path);
        fs::create_dir_all(path.parent().ok_or("missing artifact parent")?)
            .map_err(|e| e.to_string())?;
        fs::copy(verified.root.join(&f.capsule_path), path).map_err(|e| e.to_string())?;
    }
    fs::copy(
        verified.root.join("manifest.json"),
        dest.join("manifest.json"),
    )
    .map_err(|e| e.to_string())?;
    let frozen = verify_capsule(dest).map_err(|e| e.to_string())?;
    if frozen.verification.manifest_sha256 != expected {
        return Err("snapshot differs from reviewed capsule".into());
    }
    Ok(())
}
fn parse(packet: &[u8], approved_sha256: &str) -> Result<Request, String> {
    if packet.len() > MAX_PACKET || digest(packet) != approved_sha256 {
        return Err("exact separately reviewed dispatch packet digest required".into());
    }
    let req: Request = serde_json::from_slice(packet).map_err(|e| e.to_string())?;
    if !req.options.license_reviewed
        || !(2..=4).contains(&req.options.components.len())
        || req.base_manifest_sha256.len() != req.options.components.len()
        || req.after_component >= req.options.components.len() - 1
        || req.options.pipeline_cases.is_empty()
        || !(1..=32).contains(&req.contracts.len())
        || !(1..=2).contains(&req.routes.len())
    {
        return Err("invalid reviewed dispatch request".into());
    }
    let first = req.routes[0].source_review();
    for route in &req.routes {
        let r = route.source_review();
        if r.repository_url != first.repository_url
            || r.commit_sha != first.commit_sha
            || r.source != first.source
            || r.target != first.target
            || r.target != AdapterLanguage::Python
        {
            return Err(
                "routes must describe the same pinned source and Python JSON boundary".into(),
            );
        }
    }
    Ok(req)
}
fn process_language(l: AdapterLanguage) -> Result<SourceLanguage, String> {
    match l {
        AdapterLanguage::Python => Ok(SourceLanguage::Python),
        AdapterLanguage::JavaScript => Ok(SourceLanguage::JavaScript),
        AdapterLanguage::Cpp => Ok(SourceLanguage::Cpp),
        _ => Err("dispatch process language not qualified".into()),
    }
}
/// The digest is a caller-supplied approval binding, not authentication or a
/// signature. It must be supplied by the existing independent review process.
/// No fallback after execution failure; the shared verifier owns publication.
pub fn dispatch_reviewed_adapter(packet: &[u8], approved_sha256: &str) -> Result<Value, String> {
    let req = parse(packet, approved_sha256)?;
    if req.discovery_binding.is_some() {
        return Err("discovery-bound packet requires its exact discovery report".into());
    }
    execute_reviewed(req, approved_sha256)
}

/// The report is an untrusted discovery artifact, never review authority.
/// The separately approved packet binds its exact bytes and slot. The
/// existing public discovery path currently emits Python/JavaScript only.
pub fn dispatch_discovered_adapter(
    packet: &[u8],
    approved_sha256: &str,
    report: &[u8],
) -> Result<Value, String> {
    let req = parse(packet, approved_sha256)?;
    validate_discovery_binding(&req, report)?;
    let report_sha256 = digest(report);
    let slot = req
        .discovery_binding
        .as_ref()
        .ok_or("missing discovery binding")?
        .slot;
    let derived = req
        .discovery_binding
        .as_ref()
        .and_then(|b| b.derived.as_ref())
        .is_some();
    let mut result = execute_reviewed(req, approved_sha256)?;
    result["discovery_binding"] = json!({"report_sha256": report_sha256, "slot": slot,
        "candidate_identity_matched":true,"discovery_granted_authority":false,"derived_bridge_reproduced":derived});
    Ok(result)
}
fn validate_discovery_binding(req: &Request, report: &[u8]) -> Result<(), String> {
    let binding = req
        .discovery_binding
        .as_ref()
        .ok_or("missing discovery binding")?;
    if report.len() > 2 * MAX_PACKET || digest(report) != binding.report_sha256 {
        return Err("discovery report digest mismatch or size exceeded".into());
    }
    let v: Value = serde_json::from_slice(report).map_err(|e| e.to_string())?;
    if v.get("partial").is_some_and(|p| p != false) {
        return Err("partial discovery report requires completed discovery".into());
    }
    if v["discovery_only"] != true
        || v["execution_authorized"] != false
        || v["behavior_verified"] != false
    {
        return Err("expected unprivileged discovery-only report".into());
    }
    let slots = v["slots"].as_array().ok_or("missing discovery slots")?;
    let mut matched = slots
        .iter()
        .filter(|s| s["slot"].as_u64() == Some(binding.slot as u64));
    let slot = matched.next().ok_or("discovery slot missing")?;
    if matched.next().is_some() {
        return Err("duplicate discovery slot".into());
    }
    let candidates = slot["candidates"]
        .as_array()
        .ok_or("missing discovered candidates")?;
    if candidates.is_empty() || candidates.len() > 128 {
        return Err("invalid discovered candidate count".into());
    }
    if req.routes.len() != 1 {
        return Err("public discovery handoff currently requires one process route".into());
    }
    let Route::ProcessBridge { review, .. } = &req.routes[0] else {
        return Err("public discovery has no native ABI candidate inventory".into());
    };
    let language = match review.source {
        AdapterLanguage::Python => "Python",
        AdapterLanguage::JavaScript => "JavaScript",
        _ => return Err("public discovery handoff supports Python and JavaScript".into()),
    };
    let entry = binding
        .derived
        .as_ref()
        .map(|d| d.source_entrypoint.as_path())
        .unwrap_or(review.entrypoint.as_path())
        .to_str()
        .ok_or("invalid reviewed entrypoint")?;
    if let Some(d) = &binding.derived
        && slot["description"].as_str() != Some(d.interface.description.as_str())
    {
        return Err("derived interface does not match discovered slot".into());
    }
    let count = candidates
        .iter()
        .filter(|c| {
            c["repository"].as_str() == Some(review.repository_url.as_str())
                && c["commit"].as_str() == Some(review.commit_sha.as_str())
                && c["language"].as_str() == Some(language)
                && c["entrypoint"]
                    .as_str()
                    .is_some_and(|p| Path::new(p) == Path::new(entry))
        })
        .count();
    if count != 1 {
        return Err("reviewed route must match exactly one discovered source identity".into());
    }
    Ok(())
}

fn execute_reviewed(req: Request, approved_sha256: &str) -> Result<Value, String> {
    let output = req
        .options
        .output_root
        .parent()
        .ok_or("missing output parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join(
            req.options
                .output_root
                .file_name()
                .ok_or("missing output name")?,
        );
    let target = req
        .options
        .target_root
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if output.exists() || output.starts_with(&target) || target.starts_with(&output) {
        return Err("invalid output destination".into());
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "composer-adapter-dispatch-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&path).map_err(|e| e.to_string())?;
    let scratch = Scratch(path);
    // Reproduce the exact generated capsule from a frozen reviewed parent
    // before any Docker execution. The caller's derived manifest hash is
    // already bound by the approved packet; do not trust a draft receipt.
    if let Some(d) = req
        .discovery_binding
        .as_ref()
        .and_then(|b| b.derived.as_ref())
    {
        let Route::ProcessBridge { review, .. } = &req.routes[0] else {
            return Err("derived binding requires a process route".into());
        };
        let parent = scratch.0.join("derived-parent");
        snapshot(
            &d.parent_capsule,
            &parent,
            &d.parent_manifest_sha256,
            &output,
        )?;
        let rebuilt = crate::draft_prepared_callable(&crate::CallableDraftRequest {
            capsule_root: parent,
            capsule_manifest_sha256: d.parent_manifest_sha256.clone(),
            entrypoint: d.source_entrypoint.clone(),
            interface: d.interface.clone(),
            symbol: Some(d.symbol.clone()),
            output_root: scratch.0.join("reproduced-draft"),
        })?;
        if rebuilt["derived_manifest_sha256"].as_str() != Some(review.manifest_sha256.as_str())
            || rebuilt["generated_entrypoint"].as_str() != review.entrypoint.to_str()
            || rebuilt["source_repository_url"].as_str() != Some(review.repository_url.as_str())
            || rebuilt["source_commit_sha"].as_str() != Some(review.commit_sha.as_str())
        {
            return Err("derived bridge reproduction differs from reviewed route".into());
        }
    }
    let mut options = req.options.clone();
    for (i, (component, hash)) in options
        .components
        .iter_mut()
        .zip(&req.base_manifest_sha256)
        .enumerate()
    {
        let dest = scratch.0.join(format!("base-{i}"));
        snapshot(&component.capsule_root, &dest, hash, &output)?;
        component.capsule_root = dest;
    }
    let contracts_path = scratch.0.join("contracts.json");
    let contract_bytes = serde_json::to_vec(&req.contracts).map_err(|e| e.to_string())?;
    fs::write(&contracts_path, &contract_bytes).map_err(|e| e.to_string())?;
    let mut candidates = Vec::new();
    let mut observations = Vec::new();
    let mut roots = Vec::new();
    for (i, route) in req.routes.iter().enumerate() {
        let r = route.source_review();
        let dest = scratch.0.join(format!("route-{i}"));
        snapshot(route.capsule(), &dest, &r.manifest_sha256, &output)?;
        let (candidate, observation) = match route {
            Route::ProcessBridge { review, .. } => {
                process_language(review.source)?;
                observe_process_adapter(&dest, &contracts_path, review)?
            }
            Route::Ffi { review, .. } => observe_ffi_adapter(&dest, &contracts_path, review)?,
        };
        // Invalid artifact correspondence is not a reason to attempt an
        // alternate route. A genuinely missing review or image can block
        // one route while the other independently meets every gate.
        if !observation.review_matches_artifacts {
            return Err("route review does not match frozen artifacts".into());
        }
        candidates.push(candidate);
        observations.push(observation);
        roots.push(dest);
    }
    let plan = select_adapter(
        &candidates,
        AdapterPolicy {
            offline_only: true,
            allow_in_process: false,
        },
    )?;
    let selected = plan
        .selected
        .ok_or("no fully reviewed supported adapter route")?;
    let index = candidates
        .iter()
        .position(|c| c.kind == selected)
        .ok_or("missing selected route")?;
    let verification = match &req.routes[index] {
        Route::ProcessBridge { review, .. } if selected == AdapterKind::ProcessBridge => {
            options.components.insert(
                req.after_component + 1,
                PolyglotComponent {
                    capsule_root: roots[index].clone(),
                    language: process_language(review.source)?,
                    entrypoint: review.entrypoint.clone(),
                    runtime_image_id: review.runtime_image_id.clone(),
                    contract_cases: req.contracts.clone(),
                },
            );
            serde_json::to_value(compose_verified_polyglot(&options).map_err(|e| e.to_string())?)
        }
        Route::Ffi { review, .. } if selected == AdapterKind::Ffi => {
            serde_json::to_value(compose_native_abi_polyglot(
                &options,
                &NativeAbiStage {
                    after_component: req.after_component,
                    capsule_root: roots[index].clone(),
                    signature: review.signature.clone(),
                    translation_units: review.translation_units.clone(),
                    runtime_image_id: review.source_review.runtime_image_id.clone(),
                    contract_cases: req.contracts.clone(),
                },
            )?)
        }
        _ => return Err("selected adapter does not have an executable backend".into()),
    }
    .map_err(|e| e.to_string())?;
    Ok(
        json!({"approved_packet_sha256":approved_sha256,"plan":plan,"observations":observations,
        "executed_route":selected,"integration_verified":true,"new_execution_authority_granted":false,
        "verification":verification}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_discovery_report_cannot_enter_dispatch() {
        for partial in [json!(true), json!("true"), Value::Null] {
            let report = serde_json::to_vec(&json!({
                "discovery_only":true,"partial":partial,"execution_authorized":false,
                "behavior_verified":false,"slots":[]
            }))
            .unwrap();
            let request = Request {
                options: PolyglotOptions {
                    components: vec![],
                    pipeline_cases: vec![],
                    target_root: "unused".into(),
                    output_root: "unused".into(),
                    license_reviewed: true,
                },
                base_manifest_sha256: vec![],
                after_component: 0,
                contracts: vec![],
                routes: vec![],
                discovery_binding: Some(DiscoveryBinding {
                    report_sha256: digest(&report),
                    slot: 0,
                    derived: None,
                }),
            };
            assert!(
                validate_discovery_binding(&request, &report)
                    .unwrap_err()
                    .contains("partial")
            );
        }
    }

    #[test]
    fn dispatch_rejects_wrong_digest_before_parsing() {
        let bytes = b"not a packet";
        assert!(
            parse(bytes, &"0".repeat(64))
                .err()
                .unwrap()
                .contains("digest")
        );
        assert!(parse(bytes, &digest(bytes)).is_err());
    }

    #[test]
    #[ignore = "requires exact cached native, Python and Node Docker images; local fixtures only"]
    fn live_dispatch_process_and_ffi() {
        use composer_integration::{
            NativeValue, OwnedNativeAbiSpec, PolyglotPipelineCase, ffi_adapter_fingerprint,
        };
        use composer_intelligence::{
            CapsuleManifest, CapsuleOptions, analyze_repository, create_feature_capsule,
        };
        let path = std::env::temp_dir().join(format!(
            "composer-dispatch-fixture-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        let scratch = Scratch(path);
        let root = &scratch.0;
        let capsule = |id: &str, files: &[(&str, &str)], seed: &str| {
            let src = root.join(format!("{id}-src"));
            fs::create_dir(&src).unwrap();
            fs::write(src.join("LICENSE"), "MIT test fixture\n").unwrap();
            for (n, b) in files {
                fs::write(src.join(n), b).unwrap();
            }
            let graph = analyze_repository(&src).unwrap();
            let seeds = graph
                .symbols
                .iter()
                .filter(|s| {
                    if seed.is_empty() {
                        files.len() == 1 && s.file_path == Path::new(files[0].0)
                    } else {
                        s.name == seed
                    }
                })
                .map(|s| s.id.clone())
                .collect::<Vec<_>>();
            assert!(!seeds.is_empty());
            let dest = root.join(id);
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: id.into(),
                    description: id.into(),
                    seed_symbol_ids: seeds,
                    output_dir: dest.clone(),
                },
            )
            .unwrap();
            let file = dest.join("manifest.json");
            let mut manifest: CapsuleManifest =
                serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            // Synthetic identity for first-party fixtures; no upstream authenticity.
            manifest.source_repository_url = Some("https://github.com/example/fixture.git".into());
            manifest.source_commit_sha = Some("a".repeat(40));
            fs::write(file, serde_json::to_vec(&manifest).unwrap()).unwrap();
            dest
        };
        let before = capsule(
            "prepare",
            &[(
                "main.py",
                "import sys,json\ndef prepare(x): return {'args':[x,5]}\nif __name__=='__main__': print(json.dumps(prepare(json.load(sys.stdin)['x'])))\n",
            )],
            "prepare",
        );
        let after = capsule(
            "finish",
            &[(
                "main.js",
                "const fs=require('fs'); function finish(v){return {total:v+1};} const x=JSON.parse(fs.readFileSync(0,'utf8')); console.log(JSON.stringify(finish(x.result)));\n",
            )],
            "finish",
        );
        let cpp = capsule(
            "native-ffi",
            &[
                (
                    "math.hpp",
                    "#include <stdint.h>\nint64_t combine(int64_t a,int64_t b);\n",
                ),
                (
                    "math.cpp",
                    "#include \"math.hpp\"\nint64_t combine(int64_t a,int64_t b){return a*2+b;}\n",
                ),
            ],
            "combine",
        );
        let direct = capsule(
            "native-process",
            &[(
                "main.cpp",
                r#"#include <iostream>
#include <string>
int main(){std::string s;std::getline(std::cin,s);auto p=s.find('[');auto q=s.find(',',p);int a=std::stoi(s.substr(p+1,q-p-1));int b=std::stoi(s.substr(q+1));std::cout<<"{\"result\":"<<2*a+b<<"}\n";}
"#,
            )],
            "main",
        );
        let hash = |p: &Path| verify_capsule(p).unwrap().verification.manifest_sha256;
        let case = |input, expected_output| PolyglotContractCase {
            input,
            expected_output,
        };
        let native = std::env::var("COMPOSER_GCC_IMAGE_ID").unwrap();
        let contracts = vec![
            case(json!({"args":[4,5]}), json!({"result":13})),
            case(json!({"args":[-4,5]}), json!({"result":-3})),
        ];
        let review = |p: &Path, entry: &str| {
            json!({"manifest_sha256":hash(p),"repository_url":"https://github.com/example/fixture.git","commit_sha":"a".repeat(40),"entrypoint":entry,
            "contracts_sha256":digest(&serde_json::to_vec(&contracts).unwrap()),"runtime_image_id":native,"source":"cpp","target":"python",
            "license_reviewed":true,"dependency_closure_reviewed":true,"interface_reviewed":true,"independent_contract_reviewed":true})
        };
        let signature = OwnedNativeAbiSpec {
            header: "math.hpp".into(),
            function: "combine".into(),
            parameters: vec![NativeValue::I64, NativeValue::I64],
            result: NativeValue::I64,
        };
        let units = vec!["math.cpp".into()];
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("README.md"), "original\n").unwrap();
        let options = PolyglotOptions {
            components: vec![
                PolyglotComponent {
                    capsule_root: before.clone(),
                    language: SourceLanguage::Python,
                    entrypoint: "main.py".into(),
                    runtime_image_id: std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap(),
                    contract_cases: vec![
                        case(json!({"x":4}), json!({"args":[4,5]})),
                        case(json!({"x":-4}), json!({"args":[-4,5]})),
                    ],
                },
                PolyglotComponent {
                    capsule_root: after.clone(),
                    language: SourceLanguage::JavaScript,
                    entrypoint: "main.js".into(),
                    runtime_image_id: std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap(),
                    contract_cases: vec![
                        case(json!({"result":13}), json!({"total":14})),
                        case(json!({"result":-3}), json!({"total":-2})),
                    ],
                },
            ],
            pipeline_cases: vec![
                PolyglotPipelineCase {
                    input: json!({"x":4}),
                    expected_output: json!({"total":14}),
                },
                PolyglotPipelineCase {
                    input: json!({"x":-4}),
                    expected_output: json!({"total":-2}),
                },
            ],
            target_root: target.clone(),
            output_root: root.join("process-output"),
            license_reviewed: true,
        };
        let mut packet = json!({"options":options,"base_manifest_sha256":[hash(&before),hash(&after)],"after_component":0,"contracts":contracts,"routes":[
            {"kind":"ffi","capsule":cpp,"review":{"source_review":review(&cpp,"math.hpp"),"signature":signature,"translation_units":units,"abi_sha256":ffi_adapter_fingerprint(&signature,&units).unwrap()}},
            {"kind":"process_bridge","capsule":direct,"review":review(&direct,"main.cpp")}
        ]});
        let run = |p: &Value| {
            let bytes = serde_json::to_vec(p).unwrap();
            dispatch_reviewed_adapter(&bytes, &digest(&bytes))
        };
        let result = run(&packet).unwrap();
        assert_eq!(result["executed_route"], "process_bridge");
        assert!(root.join("process-output").is_dir());
        packet["options"]["output_root"] = json!(root.join("ffi-output"));
        packet["routes"][1]["review"]["interface_reviewed"] = json!(false);
        let result = run(&packet).unwrap();
        assert_eq!(result["executed_route"], "ffi");
        assert!(root.join("ffi-output").is_dir());
        packet["options"]["output_root"] = json!(root.join("blocked-output"));
        packet["routes"][0]["review"]["source_review"]["interface_reviewed"] = json!(false);
        assert!(run(&packet).unwrap_err().contains("no fully reviewed"));
        assert!(!root.join("blocked-output").exists());
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "original\n"
        );
        println!("process and FFI dispatched; missing review blocked without publication");

        let python = capsule(
            "discovered-python",
            &[(
                "main.py",
                "import sys,json\ndef combine(args): return {'result':2*args[0]+args[1]}\nif __name__=='__main__': print(json.dumps(combine(json.load(sys.stdin)['args'])))\n",
            )],
            "combine",
        );
        let mut reviewed = review(&python, "main.py");
        reviewed["source"] = json!("python");
        reviewed["runtime_image_id"] = json!(std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap());
        packet["routes"] = json!([{"kind":"process_bridge","capsule":python,"review":reviewed}]);
        packet["options"]["output_root"] = json!(root.join("discovered-output"));
        let report = json!({"discovery_only":true,"execution_authorized":false,"behavior_verified":false,
            "slots":[{"slot":1,"candidates":[{"repository":"https://github.com/example/fixture.git","commit":"a".repeat(40),
                "language":"Python","entrypoint":"main.py","description":"fixture","declared_license":"MIT"}]}]});
        let report_bytes = serde_json::to_vec(&report).unwrap();
        packet["discovery_binding"] = json!({"slot":1,"report_sha256":digest(&report_bytes)});
        let bytes = serde_json::to_vec(&packet).unwrap();
        let approved = digest(&bytes);
        assert!(
            dispatch_reviewed_adapter(&bytes, &approved)
                .unwrap_err()
                .contains("exact discovery report")
        );
        assert!(
            dispatch_discovered_adapter(&bytes, &approved, b"{}")
                .unwrap_err()
                .contains("digest mismatch")
        );
        assert!(
            dispatch_discovered_adapter(&bytes, &"0".repeat(64), &report_bytes)
                .unwrap_err()
                .contains("packet digest")
        );
        let mut wrong = report.clone();
        wrong["slots"][0]["candidates"][0]["commit"] = json!("b".repeat(40));
        let wrong_bytes = serde_json::to_vec(&wrong).unwrap();
        let mut wrong_packet = packet.clone();
        wrong_packet["discovery_binding"]["report_sha256"] = json!(digest(&wrong_bytes));
        let wrong_packet_bytes = serde_json::to_vec(&wrong_packet).unwrap();
        assert!(
            dispatch_discovered_adapter(
                &wrong_packet_bytes,
                &digest(&wrong_packet_bytes),
                &wrong_bytes
            )
            .unwrap_err()
            .contains("exactly one discovered")
        );
        let mut duplicate = report.clone();
        duplicate["slots"][0]["candidates"]
            .as_array_mut()
            .unwrap()
            .push(report["slots"][0]["candidates"][0].clone());
        let duplicate_bytes = serde_json::to_vec(&duplicate).unwrap();
        wrong_packet["discovery_binding"]["report_sha256"] = json!(digest(&duplicate_bytes));
        let wrong_packet_bytes = serde_json::to_vec(&wrong_packet).unwrap();
        assert!(
            dispatch_discovered_adapter(
                &wrong_packet_bytes,
                &digest(&wrong_packet_bytes),
                &duplicate_bytes
            )
            .unwrap_err()
            .contains("exactly one discovered")
        );
        assert!(!root.join("discovered-output").exists());
        let result = dispatch_discovered_adapter(&bytes, &approved, &report_bytes).unwrap();
        assert_eq!(result["executed_route"], "process_bridge");
        assert_eq!(
            result["discovery_binding"]["candidate_identity_matched"],
            true
        );
        assert_eq!(
            result["discovery_binding"]["discovery_granted_authority"],
            false
        );
        assert!(root.join("discovered-output").is_dir());
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "original\n"
        );
        println!(
            "discovery-bound process dispatched; wrong report, source, digest, duplicate and bypass rejected"
        );
        let unary_before = capsule(
            "unary-before",
            &[(
                "main.py",
                "import sys,json\ndef prepare(x): return {'value':x}\nif __name__=='__main__': print(json.dumps(prepare(json.load(sys.stdin)['x'])))\n",
            )],
            "prepare",
        );
        packet["options"]["components"][0]["capsule_root"] = json!(unary_before);
        packet["options"]["components"][0]["contract_cases"] = json!([
            case(json!({"x":4}), json!({"value":4})),
            case(json!({"x":-4}), json!({"value":-4}))
        ]);
        packet["base_manifest_sha256"][0] = json!(hash(&unary_before));
        packet["contracts"] = json!([
            case(json!({"value":4}), json!({"result":13})),
            case(json!({"value":-4}), json!({"result":-3}))
        ]);
        let interface: crate::ReviewedProcessInterface =
            serde_json::from_value(json!({"description":"fixture unary",
            "input":[{"name":"value","kind":"integer","description":"input"}],
            "output":[{"name":"result","kind":"integer","description":"output"}]}))
            .unwrap();
        for (label, lang, entry, body, symbol, image) in [
            (
                "py",
                "Python",
                "math.py",
                "def combine(x: int) -> int:\n    return 2*x+5\n",
                "combine",
                "COMPOSER_PYTHON_IMAGE_ID",
            ),
            (
                "js",
                "JavaScript",
                "math.js",
                "module.exports = function combine(x) { return 2*x+5; };\n",
                "default",
                "COMPOSER_NODE_IMAGE_ID",
            ),
        ] {
            let original = capsule(&format!("{label}-parent"), &[(entry, body)], "");
            let parent_hash = hash(&original);
            let draft_root = root.join(format!("{label}-draft"));
            let drafted = crate::draft_prepared_callable(&crate::CallableDraftRequest {
                capsule_root: original.clone(),
                capsule_manifest_sha256: parent_hash.clone(),
                entrypoint: entry.into(),
                interface: interface.clone(),
                symbol: Some(symbol.into()),
                output_root: draft_root.clone(),
            })
            .unwrap();
            let derived = draft_root.join("capsule");
            let mut r = review(&derived, drafted["generated_entrypoint"].as_str().unwrap());
            r["source"] = json!(lang.to_lowercase());
            r["runtime_image_id"] = json!(std::env::var(image).unwrap());
            r["contracts_sha256"] = json!(digest(
                &serde_json::to_vec(
                    &serde_json::from_value::<Vec<PolyglotContractCase>>(
                        packet["contracts"].clone()
                    )
                    .unwrap()
                )
                .unwrap()
            ));
            packet["routes"] = json!([{"kind":"process_bridge","capsule":derived,"review":r}]);
            let report = json!({"discovery_only":true,"execution_authorized":false,"behavior_verified":false,
                "slots":[{"slot":1,"description":"fixture unary","candidates":[{"repository":"https://github.com/example/fixture.git","commit":"a".repeat(40),
                    "language":lang,"entrypoint":entry,"description":"fixture unary","declared_license":"MIT"}]}]});
            let report_bytes = serde_json::to_vec(&report).unwrap();
            packet["discovery_binding"] = json!({"slot":1,"report_sha256":digest(&report_bytes),
                "derived":{"parent_capsule":original,"parent_manifest_sha256":parent_hash,"source_entrypoint":entry,"interface":interface,"symbol":symbol}});
            packet["options"]["output_root"] = json!(root.join(format!("{label}-derived-output")));
            let run = |p: &Value| {
                let bytes = serde_json::to_vec(p).unwrap();
                dispatch_discovered_adapter(&bytes, &digest(&bytes), &report_bytes)
            };
            let mut bad = packet.clone();
            bad["discovery_binding"]["derived"]["parent_manifest_sha256"] = json!("0".repeat(64));
            assert!(run(&bad).unwrap_err().contains("manifest changed"));
            bad = packet.clone();
            bad["routes"][0]["review"]["manifest_sha256"] = json!("0".repeat(64));
            assert!(run(&bad).unwrap_err().contains("reproduction differs"));
            bad = packet.clone();
            bad["discovery_binding"]["derived"]["symbol"] = json!("not_callable");
            assert!(run(&bad).unwrap_err().contains("static inventory"));
            bad = packet.clone();
            bad["discovery_binding"]
                .as_object_mut()
                .unwrap()
                .remove("derived");
            assert!(run(&bad).unwrap_err().contains("exactly one discovered"));
            assert!(!root.join(format!("{label}-derived-output")).exists());
            let result = run(&packet).unwrap();
            assert_eq!(
                result["discovery_binding"]["derived_bridge_reproduced"],
                true
            );
            assert_eq!(result["executed_route"], "process_bridge");
            assert!(root.join(format!("{label}-derived-output")).is_dir());
            assert_eq!(hash(&original), parent_hash);
            println!("{label}: derived discovery dispatch passed; four invalid bindings rejected");
        }
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "original\n"
        );
    }
}
