//! Verified record-by-record Rust-to-Python application composition.
//! Model sees schemas, never record values or independent expected results.
use crate::{CompositionModel, DescribedField, UnifiedBuild, UnifiedStage};
use composer_core::ArchitecturePlan;
use composer_integration::{ApiScalar, JsonAdapterField, compile_json_adapter};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn digest(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn kind(v: &Value) -> Result<ApiScalar, String> {
    if v.as_i64()
        .is_some_and(|n| (-9007199254740991..=9007199254740991).contains(&n))
    {
        Ok(ApiScalar::Integer)
    } else if v.is_boolean() {
        Ok(ApiScalar::Boolean)
    } else if v.is_string() {
        Ok(ApiScalar::Text)
    } else {
        Err("unsupported record scalar".into())
    }
}
fn schema(rows: &[Value]) -> Result<Vec<DescribedField>, String> {
    if !(1..=8).contains(&rows.len()) {
        return Err("invalid record batch size".into());
    }
    let first = rows[0].as_object().ok_or("invalid record")?;
    if !(1..=32).contains(&first.len()) {
        return Err("invalid record field count".into());
    }
    let fields = first
        .iter()
        .map(|(name, v)| {
            Ok(DescribedField {
                name: name.clone(),
                kind: kind(v)?,
                description: name.replace('_', " "),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    for row in rows {
        let obj = row.as_object().ok_or("invalid record")?;
        if obj.len() != fields.len() {
            return Err("record schema drift".into());
        }
        for f in &fields {
            if std::mem::discriminant(&kind(obj.get(&f.name).ok_or("missing record field")?)?)
                != std::mem::discriminant(&f.kind)
            {
                return Err("record scalar type drift".into());
            }
        }
    }
    Ok(fields)
}
fn python(script: &Path, args: &[&Path], input: &Value) -> Result<Value, String> {
    let bytes = serde_json::to_vec(input).map_err(|e| e.to_string())?;
    if bytes.len() > 1024 * 1024 {
        return Err("record integration input exceeds bound".into());
    }
    let mut child = Command::new("python")
        .args(["-I", "-B"])
        .arg(script)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Err(e) = child
        .stdin
        .take()
        .ok_or("missing Python stdin")?
        .write_all(&bytes)
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.to_string());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() || out.stdout.len() > 1024 * 1024 {
        return Err("record integration runtime rejected".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}
fn map_records(
    rows: &[Value],
    mapping: &[JsonAdapterField],
    adapter: &Path,
) -> Result<Vec<Value>, String> {
    schema(rows)?;
    rows.iter()
        .map(|row| {
            let mut expected = serde_json::Map::new();
            let mut input = serde_json::Map::new();
            for f in mapping {
                let v = row.get(&f.source).ok_or("missing source field")?;
                input.insert(f.source.clone(), v.clone());
                expected.insert(f.target.clone(), v.clone());
            }
            let actual = python(adapter, &[], &Value::Object(input))?;
            if actual != Value::Object(expected) {
                return Err("adapter differs from independent typed projection".into());
            }
            Ok(actual)
        })
        .collect()
}
fn flow_contract(oracle: &Value, path: &str, requests: &[Value]) -> Result<Value, String> {
    let obj = oracle
        .as_object()
        .filter(|o| o.len() == 3)
        .ok_or("invalid record flow oracle")?;
    let cases = obj
        .get("cases")
        .and_then(Value::as_array)
        .ok_or("missing flow cases")?;
    if cases.len() != requests.len() || requests.is_empty() {
        return Err("one independent case per upstream record required".into());
    }
    let mut actual = oracle.clone();
    for (i, (c, request)) in cases.iter().zip(requests).enumerate() {
        if c.as_object().is_none_or(|o| o.len() != 4)
            || c["path"] != path
            || c["status"] != 200
            || c["request"] != *request
            || !c["response"].is_object()
        {
            return Err("independent record-to-operation contract mismatch".into());
        }
        actual["cases"][i]["request"] = request.clone();
    }
    if !obj.get("restart_cases").is_some_and(Value::is_array)
        || !obj.get("expected_state").is_some_and(Value::is_object)
    {
        return Err("missing restart or state oracle".into());
    }
    Ok(actual)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    candidate_id: Option<String>,
}

pub(crate) fn verify_record_pipeline(
    provider: &dyn CompositionModel,
    requirement: &str,
    root: &Path,
    plan: &ArchitecturePlan,
    stages: &[UnifiedStage],
    proofs: &BTreeMap<String, Value>,
    oracle: &Value,
) -> Result<Value, String> {
    let (source, target) = record_edge(plan, stages)?;
    let transport = &proofs
        .get(&source.subsystem)
        .ok_or("missing upstream proof")?["transport"];
    if transport["independent_records_verified"] != true {
        return Err("upstream records not independently verified".into());
    }
    let bridge = root
        .join(&source.subsystem)
        .join("reviewed-rust/src/main.rs");
    let bridge_hash = digest(&fs::read(&bridge).map_err(|e| e.to_string())?);
    if transport["transport_sha256"] != bridge_hash {
        return Err("upstream transport changed".into());
    }
    let rows = transport["observed_records"]
        .as_array()
        .ok_or("missing upstream records")?;
    let fields = schema(rows)?;
    let dir = root.join(&target.subsystem).join("scalar-application");
    let scalar = proofs
        .get(&target.subsystem)
        .ok_or("missing scalar proof")?;
    let check = || -> Result<(), String> {
        let hashes = scalar["source_sha256"]
            .as_object()
            .ok_or("missing verified scalar hashes")?;
        if !hashes.contains_key("server.py") || !hashes.contains_key("openapi.json") {
            return Err("missing verified scalar source".into());
        }
        for (name, h) in hashes {
            if !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                || name == "."
                || name == ".."
            {
                return Err("invalid verified filename".into());
            }
            let p = dir.join(name);
            let m = fs::symlink_metadata(&p).map_err(|e| e.to_string())?;
            if !m.is_file()
                || m.file_type().is_symlink()
                || m.len() > 4 * 1024 * 1024
                || *h != digest(&fs::read(p).map_err(|e| e.to_string())?)
            {
                return Err("verified scalar source changed".into());
            }
        }
        Ok(())
    };
    check()?;
    let routes = crate::http_pipeline::routes(&dir)?
        .into_iter()
        .filter(|r| {
            r.request.len() == fields.len()
                && [ApiScalar::Integer, ApiScalar::Boolean, ApiScalar::Text]
                    .iter()
                    .all(|k| {
                        let count = |fs: &[DescribedField]| {
                            fs.iter()
                                .filter(|f| {
                                    std::mem::discriminant(&f.kind) == std::mem::discriminant(k)
                                })
                                .count()
                        };
                        count(&fields) == count(&r.request)
                    })
        })
        .collect::<Vec<_>>();
    if routes.is_empty() {
        return Err("no operation consuming all upstream fields".into());
    }
    provider.construction_scope("record-route");
    let candidates = routes
        .iter()
        .enumerate()
        .map(|(i, r)| json!({"candidate_id":format!("route-{i}"),"route":r}))
        .collect::<Vec<_>>();
    let choice=crate::assisted::retry_json::<Choice,_>(provider,crate::http_pipeline::SELECT_ROUTE,
        json!({"requirement":requirement,"subsystem":target.subsystem,"purpose":"Process each upstream record","previous_response":fields,"candidates":candidates}),
        |c|match c.candidate_id{None=>Ok(None),Some(id)=>routes.iter().enumerate().find(|(i,_)|id==format!("route-{i}")).map(|(i,_)|Some(i)).ok_or("invalid route candidate".into())})?
        .ok_or("model declined record route")?;
    let route = &routes[choice];
    provider.construction_scope("record-mapping");
    let mapping = crate::infer_semantic_projection(provider, &fields, &route.request)?;
    let adapter = root.join("record-adapter.py");
    let code = compile_json_adapter(&mapping.fields)?;
    fs::write(&adapter, &code).map_err(|e| e.to_string())?;
    let requests = map_records(rows, &mapping.fields, &adapter)?;
    let actual = flow_contract(oracle, &route.path, &requests)?;
    let verifier = root.join("record-verifier.py");
    fs::write(&verifier, include_str!("verify_fullstack.py")).map_err(|e| e.to_string())?;
    let runtime = python(&verifier, &[&dir], &actual)?;
    if runtime["all_operations_exercised"] != true
        || runtime["database_verified"] != true
        || runtime["restart_verified"] != true
    {
        return Err("incomplete independent record flow runtime evidence".into());
    }
    check()?;
    if digest(&fs::read(&adapter).map_err(|e| e.to_string())?) != digest(code.as_bytes())
        || digest(&fs::read(&bridge).map_err(|e| e.to_string())?) != bridge_hash
    {
        return Err("record boundary source changed".into());
    }
    let manifest = json!({"source":source.subsystem,"target":target.subsystem,"route":route,"mapping":mapping.fields,
        "adapter_sha256":digest(code.as_bytes()),"transport_sha256":bridge_hash,
        "verifier_sha256":digest(include_str!("verify_fullstack.py").as_bytes())});
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    fs::write(root.join("record-pipeline.json"), &bytes).map_err(|e| e.to_string())?;
    Ok(
        json!({"independent_record_flow_verified":true,"records":rows.len(),"runtime":runtime,
        "manifest_sha256":digest(&bytes),"oracle_sha256":digest(&serde_json::to_vec(oracle).map_err(|e|e.to_string())?),
        "manifest":manifest,"scope":"reviewed Rust batch to generated persistent scalar service; one operation per record"}),
    )
}
pub(crate) fn record_edge<'a>(
    plan: &ArchitecturePlan,
    stages: &'a [UnifiedStage],
) -> Result<(&'a UnifiedStage, &'a UnifiedStage), String> {
    if stages.len() != 2 {
        return Err("record pipeline requires exactly two inferred stages".into());
    }
    let source = stages
        .iter()
        .find(|s| matches!(&s.build, UnifiedBuild::ReviewedUpstream { .. }))
        .ok_or("reviewed upstream stage required")?;
    let target=stages.iter().find(|s|matches!(&s.build,UnifiedBuild::Scalar{upstream_inputs,..} if upstream_inputs.is_empty())).ok_or("scalar stage without static handoffs required")?;
    let node = plan
        .subsystems
        .iter()
        .find(|n| n.id == target.subsystem)
        .ok_or("missing scalar subsystem")?;
    if !node.depends_on.contains(&source.subsystem) {
        return Err("record edge missing from inferred architecture".into());
    }
    Ok((source, target))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn record_schema_rejects_drift_and_unsafe_integer() {
        assert!(schema(&[json!({"x":1}), json!({"x":2})]).is_ok());
        assert!(schema(&[json!({"x":1}), json!({"x":true})]).is_err());
        assert!(schema(&[json!({"x":1}), json!({"y":2})]).is_err());
        assert!(schema(&[json!({"x":9007199254740992_i64})]).is_err());
    }
    #[test]
    fn oracle_cannot_substitute_record_values_or_routes() {
        let requests = vec![json!({"amount":7}), json!({"amount":4})];
        let oracle = json!({"cases":[{"path":"/api/add","status":200,"request":{"amount":7},"response":{"result":7}},
            {"path":"/api/add","status":200,"request":{"amount":4},"response":{"result":11}}],
            "restart_cases":[],"expected_state":{"total":11}});
        assert!(flow_contract(&oracle, "/api/add", &requests).is_ok());
        assert!(flow_contract(&oracle, "/api/other", &requests).is_err());
        assert!(
            flow_contract(
                &oracle,
                "/api/add",
                &[json!({"amount":8}), requests[1].clone()]
            )
            .is_err()
        );
        assert!(flow_contract(&oracle, "/api/add", &requests[..1]).is_err());
    }
    #[test]
    fn real_generated_adapter_process() {
        let path =
            std::env::temp_dir().join(format!("composer-record-adapter-{}.py", std::process::id()));
        let fields = vec![JsonAdapterField {
            source: "score".into(),
            target: "amount".into(),
            kind: ApiScalar::Integer,
        }];
        fs::write(&path, compile_json_adapter(&fields).unwrap()).unwrap();
        let result = map_records(&[json!({"score":7}), json!({"score":4})], &fields, &path);
        let _ = fs::remove_file(path);
        assert_eq!(
            result.unwrap(),
            vec![json!({"amount":7}), json!({"amount":4})]
        );
    }
}
