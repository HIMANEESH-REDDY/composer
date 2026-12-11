//! Relational bundle verification for the existing atomic scheduler.
use crate::{RelationalModel, draft_relational_application};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelationalBuildContract {
    pub model: RelationalModel,
    pub acceptance: Value,
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(crate) fn stage_verified_relational(
    root: &Path,
    contract: &RelationalBuildContract,
) -> Result<Value, String> {
    stage_relational(root, contract, None)
}

pub(crate) fn stage_relational(
    root: &Path,
    contract: &RelationalBuildContract,
    pairs: Option<usize>,
) -> Result<Value, String> {
    let draft = draft_relational_application(&contract.model)?;
    let payload = serde_json::to_vec(contract).map_err(|e| e.to_string())?;
    if payload.len() > 1024 * 1024 {
        return Err("relational contract exceeds 1 MiB".into());
    }
    let stage = root.join("relational-application");
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let mut hashes = BTreeMap::new();
    for (name, source) in &draft.files {
        fs::write(stage.join(name), source).map_err(|e| e.to_string())?;
        hashes.insert(name.clone(), hash(source.as_bytes()));
    }
    // Fixed verifier is embedded at compile time. No model-supplied Python,
    // executable paths or acceptance code; independent expectations use stdin.
    let source = include_str!("../../../scripts/publish_relational.py");
    let (library, _) = source
        .split_once("\nif __name__==\"__main__\":")
        .ok_or("missing verifier boundary")?;
    let mut tuning_report = None;
    if let Some(pairs) = pairs {
        if !(3..=7).contains(&pairs) {
            return Err("pairs must be 3-7".into());
        }
        let script = format!(
            "{library}\n{}\ncontract=json.load(sys.stdin)\nprint(json.dumps(tune(Path(sys.argv[1]),contract,int(sys.argv[2]))))\n",
            include_str!("relational_tuning.py")
        );
        let report = run_verifier(&script, &stage, &payload, Some(pairs))?;
        let source = fs::read(stage.join("server.py")).map_err(|e| e.to_string())?;
        if hash(&source) != hashes["server.py"] {
            return Err("source changed during tuning".into());
        }
        if report["gate"]["admitted"] == true {
            let indexes = report["indexes"].as_array().ok_or("invalid index plan")?;
            if indexes.len() > 16 {
                return Err("index budget exceeded".into());
            }
            // Only literals built from compiler identifiers are allowed.
            for item in indexes {
                let row = item
                    .as_array()
                    .filter(|v| v.len() == 2)
                    .ok_or("invalid index pair")?;
                let table = row[0].as_str().ok_or("invalid table")?;
                let col = row[1].as_str().ok_or("invalid column")?;
                if col == "id"
                    || !contract
                        .model
                        .schema
                        .tables
                        .get(table)
                        .is_some_and(|t| t.columns.contains_key(col))
                {
                    return Err("unknown index column".into());
                }
            }
            let source = String::from_utf8(source).map_err(|e| e.to_string())?;
            let tuned = source
                .replace(
                    "TUNING_DEFAULT=\"baseline\"",
                    "TUNING_DEFAULT=\"indexed_cache\"",
                )
                .replace(
                    "TUNING_INDEXES=None",
                    &format!(
                        "TUNING_INDEXES={}",
                        serde_json::to_string(indexes).map_err(|e| e.to_string())?
                    ),
                );
            fs::write(stage.join("server.py"), &tuned).map_err(|e| e.to_string())?;
            hashes.insert("server.py".into(), hash(tuned.as_bytes()));
        }
        tuning_report = Some(report);
    }
    let script = format!(
        "{library}\ncontract=json.load(sys.stdin)\nprint(json.dumps(verify(Path(sys.argv[1]),contract['model'],contract['acceptance'])))\n"
    );
    let proof = run_verifier(&script, &stage, &payload, None)?;
    if proof["all_crud_routes_exercised"] != true
        || proof["independent_database_rows_checked"] != true
    {
        return Err("incomplete relational evidence".into());
    }
    let mut observed = BTreeMap::new();
    for entry in fs::read_dir(&stage).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err("unexpected reparse point".into());
            }
        }
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 4 * 1024 * 1024 {
            return Err("unexpected staged file".into());
        }
        observed.insert(
            entry
                .file_name()
                .into_string()
                .map_err(|_| "invalid staged filename")?,
            hash(&fs::read(entry.path()).map_err(|e| e.to_string())?),
        );
    }
    if observed != hashes {
        return Err("relational source changed during verification".into());
    }
    let mut evidence = json!({"scope":"independently verified loopback relational bundle; not cross-component integration","runtime":proof,"source_sha256":hashes,"contract_sha256":hash(&payload)});
    if let Some(report) = tuning_report {
        evidence["performance"] = report;
    }
    fs::write(
        stage.join("composer-relational-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(evidence)
}
fn run_verifier(
    script: &str,
    stage: &Path,
    payload: &[u8],
    pairs: Option<usize>,
) -> Result<Value, String> {
    let mut cmd = Command::new("python");
    cmd.args(["-I", "-B", "-c", script]).arg(stage);
    if let Some(pairs) = pairs {
        cmd.arg(pairs.to_string());
    }
    let mut proc = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("relational verifier launch failed: {e}"))?;
    let write = proc
        .stdin
        .take()
        .ok_or("missing verifier stdin")?
        .write_all(payload);
    if let Err(e) = write {
        let _ = proc.kill();
        let _ = proc.wait();
        return Err(e.to_string());
    }
    let out = proc.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("independent relational runtime acceptance failed".into());
    }
    if out.stdout.len() > 65536 {
        return Err("relational evidence exceeds limit".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}
/// Publish a new independently verified tuned bundle, never edit a live DB.
pub fn tune_verified_relational(
    contract: &RelationalBuildContract,
    destination: &Path,
    pairs: usize,
) -> Result<Value, String> {
    if !cfg!(windows) || !destination.is_absolute() || destination.exists() {
        return Err("fresh absolute Windows destination required".into());
    }
    let parent = destination
        .parent()
        .ok_or("missing parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let dest = parent.join(destination.file_name().ok_or("missing destination name")?);
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let stage = parent.join(format!(".composer-tune-{}-{nonce}", std::process::id()));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = (|| {
        let proof = stage_relational(&stage, contract, Some(pairs))?;
        if fs::symlink_metadata(&dest).is_ok() {
            return Err("destination exists".into());
        }
        fs::rename(stage.join("relational-application"), &dest).map_err(|e| e.to_string())?;
        Ok(proof)
    })();
    fs::remove_dir_all(&stage).map_err(|e| e.to_string())?;
    result
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) fn fixture() -> RelationalBuildContract {
        serde_json::from_value(json!({"model":{"schema":{"tables":{"notes":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}}},
        "acceptance":{"cases":[
            {"path":"/api/notes/create","request":{"id":1,"label":"first"},"status":200,"response":{"id":1,"label":"first"}},
            {"path":"/api/notes/read","request":{"id":1},"status":200,"response":{"id":1,"label":"first"}},
            {"path":"/api/notes/update","request":{"id":1,"label":"next"},"status":200,"response":{"id":1,"label":"next"}},
            {"path":"/api/notes/remove","request":{"id":1},"status":200,"response":{"id":1,"deleted":true}}],"expected_rows":{"notes":[]}}})).unwrap()
    }
    #[test]
    #[ignore = "requires local Python runtime"]
    fn live_relational_tuning_preserves_reads_writes_and_independent_rows() {
        let root =
            std::env::temp_dir().join(format!("composer-relational-tuning-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let result = std::panic::catch_unwind(|| {
            let mut c = fixture();
            let cases = c.acceptance["cases"].as_array_mut().unwrap();
            // Repeat filtered reads before and after an update; exact expected
            // results are authored independently from both strategies.
            let mut workload = vec![cases[0].clone(), cases[1].clone()];
            for _ in 0..30 {
                workload.push(json!({"path":"/api/notes/by_label","request":{"limit":10,"offset":0,"match_value":"first"},"status":200,"response":[{"id":1,"label":"first"}]}));
            }
            workload.push(cases[2].clone());
            for _ in 0..30 {
                workload.push(json!({"path":"/api/notes/by_label","request":{"limit":10,"offset":0,"match_value":"first"},"status":200,"response":[]}));
            }
            workload.push(cases[3].clone());
            c.acceptance["cases"] = json!(workload);
            let destination = root.join("result");
            let result = tune_verified_relational(&c, &destination, 3).unwrap();
            assert_eq!(result["runtime"]["http_cases_passed"], 64);
            assert_eq!(result["runtime"]["independent_database_rows_checked"], true);
            assert_eq!(
                result["performance"]["candidate_indexes"],
                json!([["notes", "label"]])
            );
            assert_eq!(result["performance"]["gate"]["pairs"], 3);
            println!("RELATIONAL_GATE {}", result["performance"]["gate"]);
            println!("RELATIONAL_SELECTED {}", result["performance"]["selected"]);
            let test = root.join("test.py");
            fs::write(
                &test,
                include_str!("../../../tests/test_relational_tuning.py"),
            )
            .unwrap();
            let output = Command::new("python")
                .args(["-I", "-B"])
                .arg(&test)
                .arg(destination.join("server.py"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            println!(
                "DATABASE_PROFILE {}",
                String::from_utf8_lossy(&output.stdout)
            );
            let profile: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(profile["cache_invalidations"], 3);
            assert_eq!(profile["independent_expected_rows"], true);
            assert!(tune_verified_relational(&c, &destination, 3).is_err());
            c.acceptance["expected_rows"]["notes"] = json!([{"id":999,"label":"wrong"}]);
            assert!(tune_verified_relational(&c, &root.join("rejected"), 3).is_err());
            assert!(!root.join("rejected").exists());
        });
        fs::remove_dir_all(root).unwrap();
        if let Err(e) = result {
            std::panic::resume_unwind(e);
        }
    }
    #[test]
    #[ignore = "requires local Python runtime"]
    fn live_relational_scheduler_gate() {
        let root =
            std::env::temp_dir().join(format!("composer-relational-gate-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        {
            let mut c = fixture();
            c.acceptance["cases"][1]["response"]["label"] = json!("wrong");
            assert!(stage_verified_relational(&root, &c).is_err());
            fs::remove_dir_all(root.join("relational-application")).unwrap();
            let proof = stage_verified_relational(&root, &fixture()).unwrap();
            assert_eq!(proof["runtime"]["http_cases_passed"], 4);
            assert!(
                root.join("relational-application/composer-relational-evidence.json")
                    .is_file()
            );
        };
        fs::remove_dir_all(root).unwrap();
    }
}
