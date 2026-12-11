//! Native reviewed upstream construction. Model proposals cannot set execution
//! paths, archive pins, independent contract tests, or expected outputs.
use crate::{CompositionModel, InferredBatchSlot, compose_inferred_batch};
use composer_integration::ContractBatchOptions;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedConstruction {
    pub requirement: String,
    pub contracts: BTreeMap<String, PathBuf>,
    pub target: PathBuf,
    pub inventory: PathBuf,
    pub registry_cache: PathBuf,
    pub license_reviewed: bool,
    pub package: String,
    pub outputs: Value,
    pub rust_image: String,
    #[serde(default)]
    pub replacement_attempts: usize,
}
pub(crate) fn stage_reviewed_construction(
    model: &dyn CompositionModel,
    request: &ReviewedConstruction,
    acceptance: &Value,
    stage: &Path,
) -> Result<Value, String> {
    if !request.license_reviewed || !(2..=5).contains(&request.contracts.len()) {
        return Err("reviewed inventory and complete independent contracts required".into());
    }
    if request.replacement_attempts > 3 {
        return Err("replacement budget must be 0-3".into());
    }
    let original = bounded_file(&request.inventory, 512 * 1024)?;
    let inventory: Value = serde_json::from_slice(&original).map_err(|e| e.to_string())?;
    let mut active = inventory.clone();
    let contracts = contract_snapshot(request)?;
    let (draft, slots) = crate::interface_batch::reviewed_interface_slots(
        model,
        &request.requirement,
        &request.contracts,
    )?;
    let mut history = Vec::new();
    let mut excluded = Vec::new();
    for attempt in 0..=request.replacement_attempts {
        if bounded_file(&request.inventory, 512 * 1024)? != original
            || contract_snapshot(request)? != contracts
        {
            return Err("reviewed inputs changed during replacement".into());
        }
        let work = stage.join(format!("upstream-attempt-{attempt}"));
        fs::create_dir(&work).map_err(|e| e.to_string())?;
        let inv = work.join("inventory.json");
        fs::write(
            &inv,
            serde_json::to_vec(&active).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let output = work.join("reviewed-rust");
        let options = ContractBatchOptions {
            target: request.target.clone(),
            output: output.clone(),
            inventory: inv.clone(),
            registry_cache: request.registry_cache.clone(),
            license_reviewed: true,
            plan: PathBuf::new(),
            excluded_owners: vec![],
            target_member: None,
            git_cache: None,
            semantic_model: None,
            semantic_reranker: None,
            semantic_source_context: false,
            reviewed_stage_candidates: Default::default(),
        };
        // New discovery each attempt, same inferred interfaces and independent
        // contract bytes. The model never sees exclusions or oracle values.
        let composition = compose_inferred_batch(model, &slots, &options)?;
        let proof: Value = serde_json::from_slice(&bounded_file(
            &output.join("composer-contract-batch-evidence.json"),
            16 * 1024 * 1024,
        )?)
        .map_err(|e| e.to_string())?;
        if proof["completed"] != true || proof["integrations_verified"] != json!(slots.len()) {
            return Err("incomplete reviewed batch".into());
        }
        if contract_snapshot(request)? != contracts
            || output_snapshot(&output, &request.contracts)? != contracts
            || bounded_file(&request.inventory, 512 * 1024)? != original
        {
            return Err("reviewed inputs changed during replacement".into());
        }
        match verify_transport(request, acceptance, &output, &inv)? {
            Some(runtime) => {
                if contract_snapshot(request)? != contracts
                    || output_snapshot(&output, &request.contracts)? != contracts
                    || bounded_file(&request.inventory, 512 * 1024)? != original
                {
                    return Err("reviewed inputs changed during transport verification".into());
                }
                fs::rename(&output, stage.join("reviewed-rust")).map_err(|e| e.to_string())?;
                fs::remove_dir_all(&work).map_err(|e| e.to_string())?;
                return Ok(
                    json!({"component_assembly":{"interface_draft":draft,"composition":composition,
                    "scope":"independent reviewed contracts; stateless scalar Rust components"},
                    "transport":runtime,"source_replacement":{"attempts":attempt+1,"history":history,
                    "excluded_sources":excluded,"original_inventory_sha256":format!("{:x}",Sha256::digest(&original)),
                    "all_contracts_reverified":true},
                    "scope":"reviewed Rust component library and generated typed transport; no downstream application integration"}),
                );
            }
            None => {
                if attempt == request.replacement_attempts {
                    return Err(
                        "independent Rust runtime records differ; replacement budget exhausted"
                            .into(),
                    );
                }
                // Exclude an exact previously verified source only when a
                // different reviewed source has the same concrete signature.
                let (next, removed) =
                    replacement_inventory(&active, &proof, &slots, &inv, &request.registry_cache)?
                        .ok_or("no eligible reviewed replacement after transport mismatch")?;
                excluded.push(removed.clone());
                history.push(
                    json!({"attempt":attempt+1,"failure_class":"independent_transport_mismatch",
                    "excluded_source":removed,"all_components_rebuilt":true}),
                );
                active = next;
                fs::remove_dir_all(&work).map_err(|e| e.to_string())?;
            }
        }
    }
    unreachable!()
}

fn bounded_file(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.is_file() || m.file_type().is_symlink() || m.len() > max {
        return Err("invalid bounded reviewed file".into());
    }
    let b = fs::read(path).map_err(|e| e.to_string())?;
    if b.len() as u64 > max {
        return Err("reviewed file exceeds bound".into());
    }
    Ok(b)
}
fn output_snapshot(
    root: &Path,
    contracts: &BTreeMap<String, PathBuf>,
) -> Result<BTreeMap<String, String>, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    contracts
        .iter()
        .map(|(alias, rel)| {
            if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
                return Err("invalid contract path".into());
            }
            let path = root.join(rel);
            if !path
                .canonicalize()
                .map_err(|e| e.to_string())?
                .starts_with(&root)
            {
                return Err("contract escapes target".into());
            }
            let bytes = bounded_file(&path, 1024 * 1024)?;
            Ok((alias.clone(), format!("{:x}", Sha256::digest(bytes))))
        })
        .collect()
}
fn contract_snapshot(request: &ReviewedConstruction) -> Result<BTreeMap<String, String>, String> {
    output_snapshot(&request.target, &request.contracts)
}
fn exact_source(source: &Value, verified: &Value) -> bool {
    source["package"] == verified["package"]
        && source["version_requirement"] == verified["pinned_version"]
        && source["public_symbol"] == verified["public_symbol"]
        && source["upstream_repository"] == verified["upstream_repository_claimed"]
        && source["upstream_commit"] == verified["upstream_commit_claimed"]
}
fn without_source(active: &Value, verified: &Value) -> Result<Option<(Value, Value)>, String> {
    let mut next = active.clone();
    let sources = next["approved_sources"]
        .as_array_mut()
        .ok_or("invalid reviewed inventory")?;
    let Some(i) = sources.iter().position(|s| exact_source(s, verified)) else {
        return Err("verified source absent from reviewed inventory".into());
    };
    if sources.len() < 2 {
        return Ok(None);
    }
    let removed = sources.remove(i);
    Ok(Some((next, removed)))
}
fn replacement_inventory(
    active: &Value,
    proof: &Value,
    slots: &[InferredBatchSlot],
    inv: &Path,
    cache: &Path,
) -> Result<Option<(Value, Value)>, String> {
    choose_replacement(active, proof, slots, |next, slot| {
        fs::write(inv, serde_json::to_vec(next).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        composer_integration::reviewed_scalar_discovery_hints(
            inv,
            cache,
            &slot.target_signature,
            &[],
        )
        .map_err(|e| e.to_string())
    })
}

fn choose_replacement(
    active: &Value,
    proof: &Value,
    slots: &[InferredBatchSlot],
    mut hints: impl FnMut(&Value, &InferredBatchSlot) -> Result<Vec<(String, String)>, String>,
) -> Result<Option<(Value, Value)>, String> {
    let steps = proof["steps"]
        .as_array()
        .ok_or("missing verified batch steps")?;
    // Deterministic bounded search; no attribution of blame from a combined
    // oracle mismatch. Prefer a different package over a sibling API.
    for different_package in [true, false] {
        for step in steps.iter().rev() {
            let verified = &step["verification"];
            if verified["offline_tests_passed"] != true
                || verified["reviewed_archive_verified"] != true
            {
                return Err("unverified source replacement evidence".into());
            }
            let slot = slots
                .iter()
                .find(|s| Some(s.target_alias.as_str()) == step["alias"].as_str())
                .ok_or("unknown verified alias")?;
            let Some((next, removed)) = without_source(active, verified)? else {
                continue;
            };
            let alternatives = hints(&next, slot)?;
            if alternatives.iter().any(|(pkg, _)| {
                !different_package || Some(pkg.as_str()) != removed["package"].as_str()
            }) {
                return Ok(Some((next, removed)));
            }
        }
    }
    Ok(None)
}

fn verify_transport(
    request: &ReviewedConstruction,
    acceptance: &Value,
    output: &Path,
    inventory: &Path,
) -> Result<Option<Value>, String> {
    // Use the existing compiler and checksum-pinned offline runner, embedded
    // at compile time. Only fixed verifier code executes outside Docker.
    let script = [
        include_str!("../../../scripts/compile_reviewed_transport.py"),
        include_str!("../../../scripts/run_reviewed_rust_batch.py"),
        include_str!("verify_reviewed_construction.py"),
    ]
    .iter()
    .map(|s| s.trim_start_matches('\u{feff}'))
    .collect::<Vec<_>>()
    .join("\n");
    let payload=serde_json::to_vec(&json!({"package":request.package,"outputs":request.outputs,
        "cache":request.registry_cache,"inventory":inventory,"image":request.rust_image,"acceptance":acceptance})).map_err(|e|e.to_string())?;
    if payload.len() > 1024 * 1024 {
        return Err("reviewed acceptance exceeds bound".into());
    }
    let mut child = Command::new("python")
        .args(["-I", "-B", "-c", &script])
        .arg(output)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Err(e) = child
        .stdin
        .take()
        .ok_or("missing verifier stdin")?
        .write_all(&payload)
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.to_string());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.code() == Some(42) {
        return Ok(None);
    }
    if !out.status.success() {
        return Err(format!(
            "reviewed transport acceptance failed: {}",
            String::from_utf8_lossy(&out.stderr)
                .chars()
                .take(2000)
                .collect::<String>()
        ));
    }
    if out.stdout.len() > 65536 {
        return Err("transport proof exceeds bound".into());
    }
    let runtime: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    if runtime["independent_records_verified"] != true {
        return Err("missing transport evidence".into());
    }
    Ok(Some(runtime))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(pkg: &str, symbol: &str) -> Value {
        json!({"package":pkg,"version_requirement":"1.2.3","public_symbol":symbol,
            "upstream_repository":format!("https://github.com/example/{pkg}"),"upstream_commit":"a".repeat(40)})
    }
    fn verified(s: &Value) -> Value {
        json!({"package":s["package"],"pinned_version":s["version_requirement"],"public_symbol":s["public_symbol"],
            "upstream_repository_claimed":s["upstream_repository"],"upstream_commit_claimed":s["upstream_commit"],
            "offline_tests_passed":true,"reviewed_archive_verified":true})
    }
    fn slot(alias: &str) -> InferredBatchSlot {
        InferredBatchSlot {
            requirement: "Compute reviewed function".into(),
            target_alias: alias.into(),
            target_signature: format!("{alias}(&str)->u32"),
            contract_test: PathBuf::from("tests/check.rs"),
            api_kind: "scalar".into(),
            disable_default_features: false,
        }
    }
    #[test]
    fn excludes_exact_verified_api_and_preserves_all_review_pins() {
        let bad = source("old", "compute");
        let sibling = source("old", "alternate");
        let alternative = source("new", "compute");
        let active = json!({"schema_version":2,"approved_sources":[bad,sibling,alternative],
            "archive_sha256":{"old@1.2.3":"b".repeat(64),"new@1.2.3":"c".repeat(64)},
            "git_tree_pins":{"reviewed":"d".repeat(40)}});
        let proof = json!({"steps":[{"alias":"calculate","verification":verified(&bad)}]});
        let (next, removed) =
            choose_replacement(&active, &proof, &[slot("calculate")], |inventory, slot| {
                assert_eq!(slot.target_signature, "calculate(&str)->u32");
                assert_eq!(inventory["archive_sha256"], active["archive_sha256"]);
                assert_eq!(inventory["git_tree_pins"], active["git_tree_pins"]);
                assert_eq!(inventory["approved_sources"], json!([sibling, alternative]));
                Ok(vec![("new".into(), "compute".into())])
            })
            .unwrap()
            .unwrap();
        assert_eq!(removed, bad);
        assert_eq!(active["approved_sources"].as_array().unwrap().len(), 3);
        assert_eq!(next["approved_sources"].as_array().unwrap().len(), 2);
        assert!(
            choose_replacement(&active, &proof, &[slot("calculate")], |_, _| Ok(vec![]))
                .unwrap()
                .is_none()
        );
        let mut untrusted = proof.clone();
        untrusted["steps"][0]["verification"]["reviewed_archive_verified"] = json!(false);
        assert!(
            choose_replacement(&active, &untrusted, &[slot("calculate")], |_, _| panic!(
                "unverified evidence reached discovery"
            ))
            .is_err()
        );
        untrusted = proof.clone();
        untrusted["steps"][0]["verification"]["upstream_commit_claimed"] = json!("e".repeat(40));
        assert!(
            choose_replacement(&active, &untrusted, &[slot("calculate")], |_, _| panic!(
                "unknown source reached discovery"
            ))
            .is_err()
        );
    }
    #[test]
    fn contract_snapshot_detects_changes_and_refuses_path_escape() {
        let root = std::env::temp_dir().join(format!(
            "composer-source-repair-contract-{}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("check.rs"), "original contract").unwrap();
        let map = BTreeMap::from([("check".into(), PathBuf::from("check.rs"))]);
        let original = output_snapshot(&root, &map).unwrap();
        fs::write(root.join("check.rs"), "changed contract").unwrap();
        assert_ne!(output_snapshot(&root, &map).unwrap(), original);
        assert!(
            output_snapshot(
                &root,
                &BTreeMap::from([("check".into(), PathBuf::from("../check.rs"))])
            )
            .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }
}
