//! Independent runtime gate for the existing scalar-state fullstack compiler.
use crate::FullstackDraft;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
pub(crate) fn stage_verified_fullstack(
    root: &Path,
    draft: &FullstackDraft,
    acceptance: &Value,
) -> Result<Value, String> {
    if draft.execution_authorized || draft.independently_verified {
        return Err("expected unverified compiler draft".into());
    }
    let stage = root.join("scalar-application");
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let mut hashes = BTreeMap::new();
    for (name, source) in &draft.files {
        if !matches!(
            name.as_str(),
            "server.py" | "client.mts" | "schema.sql" | "schema.json" | "openapi.json"
        ) && !(0..8).any(|i| name == &format!("component_{i}.py"))
        {
            return Err("unexpected generated filename".into());
        }
        fs::write(stage.join(name), source).map_err(|e| e.to_string())?;
        hashes.insert(name.clone(), hash(source.as_bytes()));
    }
    let payload = serde_json::to_vec(acceptance).map_err(|e| e.to_string())?;
    if payload.len() > 1024 * 1024 {
        return Err("acceptance exceeds bound".into());
    }
    let mut child = Command::new("python")
        .args(["-I", "-B", "-c", include_str!("verify_fullstack.py")])
        .arg(&stage)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = child
        .stdin
        .take()
        .ok_or("missing verifier stdin")?
        .write_all(&payload);
    if let Err(e) = result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.to_string());
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "independent scalar application acceptance failed: {}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(1000)
                .collect::<String>()
        ));
    }
    if output.stdout.len() > 65536 {
        return Err("evidence exceeds bound".into());
    }
    let proof: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    if proof["all_operations_exercised"] != true
        || proof["database_verified"] != true
        || proof["restart_verified"] != true
    {
        return Err("incomplete runtime evidence".into());
    }
    let mut actual = BTreeMap::new();
    for item in fs::read_dir(&stage).map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        let meta = fs::symlink_metadata(item.path()).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err("unexpected reparse point".into());
            }
        }
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 4 * 1024 * 1024 {
            return Err("unexpected generated artifact".into());
        }
        actual.insert(
            item.file_name()
                .into_string()
                .map_err(|_| "invalid filename")?,
            hash(&fs::read(item.path()).map_err(|e| e.to_string())?),
        );
    }
    if actual != hashes {
        return Err("generated source changed during verification".into());
    }
    let evidence =
        json!({"runtime":proof,"source_sha256":hashes,"acceptance_sha256":hash(&payload)});
    fs::write(
        stage.join("composer-scalar-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(evidence)
}
