//! Distributed acceptance of actual generated PostgreSQL HTTP bundles.
use crate::{RelationalModel, draft_postgres_relational_application};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DistributedRelationalParticipant {
    pub service: String,
    pub model: RelationalModel,
    pub batch: Value,
    pub expected_rows: BTreeMap<String, Vec<Value>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DistributedRelationalBuild {
    pub image_id: String,
    pub participants: Vec<DistributedRelationalParticipant>,
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn snapshot(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err("reparse point in generated output".into());
                }
            }
            if meta.file_type().is_symlink() {
                return Err("symlink in generated output".into());
            }
            if meta.is_dir() {
                dirs.push(entry.path());
                continue;
            }
            if !meta.is_file() || meta.len() > 4 * 1024 * 1024 || out.len() > 100 {
                return Err("unexpected generated output".into());
            }
            let path = entry.path();
            let name = path
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_str()
                .ok_or("invalid generated filename")?
                .replace('\\', "/");
            out.insert(name, hash(&fs::read(path).map_err(|e| e.to_string())?));
        }
    }
    Ok(out)
}
pub(crate) fn stage_distributed_relational(
    root: &Path,
    contract: &DistributedRelationalBuild,
) -> Result<Value, String> {
    // Keep acceptance resources bounded independently of the coordinator limit.
    if !(2..=4).contains(&contract.participants.len()) {
        return Err("distributed acceptance supports 2-4 participants".into());
    }
    let payload = serde_json::to_vec(contract).map_err(|e| e.to_string())?;
    if payload.len() > 1024 * 1024 {
        return Err("distributed acceptance contract exceeds 1 MiB".into());
    }
    let mut names = BTreeSet::new();
    for p in &contract.participants {
        if p.service.len() > 48
            || !p
                .service
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_lowercase)
            || !p
                .service
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || !names.insert(&p.service)
        {
            return Err("invalid or duplicate participant name".into());
        }
        if p.expected_rows.keys().ne(p.model.schema.tables.keys())
            || !p.expected_rows.values().any(|v| !v.is_empty())
            || p.expected_rows.values().any(|v| v.len() > 256)
        {
            return Err("independent expected rows required".into());
        }
        if !p
            .batch
            .as_array()
            .is_some_and(|v| (1..=16).contains(&v.len()))
        {
            return Err("invalid batch length".into());
        }
    }
    let stage = root.join("distributed-relational");
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    for p in &contract.participants {
        let dir = stage.join(&p.service);
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let draft = draft_postgres_relational_application(&p.model)?;
        for (name, source) in draft.files {
            fs::write(dir.join(name), source).map_err(|e| e.to_string())?;
        }
    }
    fs::write(
        stage.join("coordinate_postgres_http.py"),
        include_str!("../../../scripts/coordinate_postgres_http.py"),
    )
    .map_err(|e| e.to_string())?;
    let hashes = snapshot(&stage)?;
    let mut process = Command::new("python")
        .args([
            "-I",
            "-B",
            "-c",
            include_str!("../../../scripts/verify_distributed_relational.py"),
        ])
        .arg(&stage)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Err(e) = process
        .stdin
        .take()
        .ok_or("missing verifier stdin")?
        .write_all(&payload)
    {
        let _ = process.kill();
        let _ = process.wait();
        return Err(e.to_string());
    }
    let output = process.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("distributed relational independent acceptance failed".into());
    }
    if output.stdout.len() > 65536 {
        return Err("distributed evidence exceeds bound".into());
    }
    let proof: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    if proof["participants"] != contract.participants.len()
        || [
            "independent_rows_verified",
            "undecided_abort_verified",
            "commit_crash_recovery_verified",
            "idempotent_replay_verified",
        ]
        .iter()
        .any(|k| proof[*k] != true)
    {
        return Err("incomplete distributed acceptance evidence".into());
    }
    if snapshot(&stage)? != hashes {
        return Err("distributed generated sources changed during verification".into());
    }
    let evidence = json!({"runtime":proof,"source_sha256":hashes,"contract_sha256":hash(&payload)});
    fs::write(
        stage.join("composer-distributed-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(evidence)
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) fn fixture(image: &str) -> DistributedRelationalBuild {
        let participants=(0..3).map(|i|json!({"service":format!("service_{i}"),"model":{"schema":{"tables":{"records":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}}},
          "batch":[{"path":"/api/records/create","request":{"id":i+1,"label":format!("record {i}")}}],
          "expected_rows":{"records":[{"id":i+1,"label":format!("record {i}")}]}})).collect::<Vec<_>>();
        serde_json::from_value(json!({"image_id":image,"participants":participants})).unwrap()
    }
    #[test]
    #[ignore = "requires local PostgreSQL Docker and psycopg"]
    fn live_distributed_publication_gate() {
        let image = std::env::var("COMPOSER_POSTGRES_IMAGE_ID").unwrap();
        let root =
            std::env::temp_dir().join(format!("composer-distributed-gate-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        {
            let mut bad = fixture(&image);
            bad.participants[0]
                .expected_rows
                .get_mut("records")
                .unwrap()[0]["label"] = json!("wrong");
            assert!(stage_distributed_relational(&root, &bad).is_err());
            assert!(
                !root
                    .join("distributed-relational/composer-distributed-evidence.json")
                    .exists()
            );
            fs::remove_dir_all(root.join("distributed-relational")).unwrap();
            let proof = stage_distributed_relational(&root, &fixture(&image)).unwrap();
            assert_eq!(proof["runtime"]["participants"], 3);
            assert!(
                root.join("distributed-relational/composer-distributed-evidence.json")
                    .is_file()
            );
        };
        fs::remove_dir_all(root).unwrap();
    }
}
