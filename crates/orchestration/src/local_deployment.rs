//! Run the fixed local deployment supervisor; no model-generated commands.
use serde_json::Value;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

pub(crate) fn deployment_script() -> Result<String, String> {
    let library = include_str!("http_pipeline_runtime.py")
        .split_once("\nif __name__==\"__main__\":")
        .ok_or("missing HTTP library boundary")?
        .0;
    Ok(format!(
        "{library}\n{}",
        include_str!("local_deployment.py")
    ))
}
/// Deploy the just-published bundle using its original independent oracle.
pub fn deploy_verified_bundle(bundle: &Path, root: &Path, oracle: &Value) -> Result<Value, String> {
    let payload = serde_json::to_vec(oracle).map_err(|e| e.to_string())?;
    if payload.len() > 1024 * 1024 {
        return Err("deployment oracle exceeds bound".into());
    }
    let mut child = Command::new("python")
        .args(["-I", "-B", "-c", &deployment_script()?, "install"])
        .arg(root)
        .arg("--bundle")
        .arg(bundle)
        .arg("--oracle-stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Err(e) = child
        .stdin
        .take()
        .ok_or("missing deployment stdin")?
        .write_all(&payload)
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.to_string());
    }
    let result = child.wait_with_output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(format!(
            "deployment verification failed: {}",
            String::from_utf8_lossy(&result.stderr)
                .chars()
                .take(1000)
                .collect::<String>()
        ));
    }
    if result.stdout.len() > 65536 {
        return Err("deployment evidence exceeds bound".into());
    }
    let proof: Value = serde_json::from_slice(&result.stdout).map_err(|e| e.to_string())?;
    if proof["deployment_verified"] != true {
        return Err("missing deployment verification".into());
    }
    Ok(proof)
}

pub fn run_local_deployment(args: &[String]) -> Result<(), String> {
    let status = Command::new("python")
        .args(["-I", "-B", "-c", &deployment_script()?])
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("local deployment failed: {status}"));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::{fs, io::Write, path::Path};
    pub(crate) fn exercise_release_store(root: &Path, first: &Path, second: &Path, oracle: &Value) {
        let store = root.join("deployment");
        let oracle_path = root.join("deploy-oracle.json");
        fs::write(&oracle_path, serde_json::to_vec(oracle).unwrap()).unwrap();
        let script = deployment_script().unwrap();
        let command = |action: &str, bundle: Option<&Path>, input: Option<&str>| {
            let mut cmd = Command::new("python");
            cmd.args(["-I", "-B", "-c", &script, action]).arg(&store);
            if let Some(bundle) = bundle {
                cmd.arg("--bundle")
                    .arg(bundle)
                    .arg("--oracle")
                    .arg(&oracle_path);
            }
            let mut child = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            if let Some(input) = input {
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(input.as_bytes())
                    .unwrap();
            }
            child.wait_with_output().unwrap()
        };
        let parse = |out: std::process::Output| -> Vec<Value> {
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout)
                .unwrap()
                .lines()
                .map(|s| serde_json::from_str(s).unwrap())
                .collect()
        };
        let a = parse(command("install", Some(first), None));
        let id = a[0]["active"].as_str().unwrap();
        assert_eq!(a[0]["health"]["http_calls"], 4);
        assert_eq!(a[0]["health"]["healthy_services"], 2);
        let before = fs::read(store.join("active.json")).unwrap();
        // Source integrity failure preserves the active release.
        let file = second.join("inferred-producer/scalar-application/server.py");
        let original = fs::read(&file).unwrap();
        fs::write(&file, b"tampered").unwrap();
        assert!(!command("install", Some(second), None).status.success());
        assert_eq!(fs::read(store.join("active.json")).unwrap(), before);
        fs::write(&file, original).unwrap();
        let mut wrong = oracle.clone();
        wrong["cases"][0]["response"]["result"] = json!(999);
        fs::write(&oracle_path, serde_json::to_vec(&wrong).unwrap()).unwrap();
        assert!(!command("install", Some(second), None).status.success());
        assert_eq!(fs::read(store.join("active.json")).unwrap(), before);
        fs::write(&oracle_path, serde_json::to_vec(oracle).unwrap()).unwrap();
        let session = parse(command(
            "serve",
            None,
            Some("{\"health\":true}\n{\"requests\":[{\"amount\":3}]}\n"),
        ));
        assert_eq!(session[0]["active"], id);
        assert_eq!(session[1]["healthy_services"], 2);
        assert_eq!(session[2]["responses"], json!([{"units":15,"result":15}]));
        // Persistent release data survived stopping and restarting.
        let again = parse(command(
            "serve",
            None,
            Some("{\"requests\":[{\"amount\":2}]}\n"),
        ));
        assert_eq!(again[1]["responses"], json!([{"units":22,"result":22}]));
        let b = deploy_verified_bundle(second, &store, oracle).unwrap();
        let id2 = b["active"].as_str().unwrap();
        assert_ne!(id, id2);
        assert_eq!(b["previous"], id);
        let back = parse(command("rollback", None, None));
        assert_eq!(back[0]["active"], id);
        assert_eq!(back[0]["rollback_verified"], true);
        let forward = parse(command("rollback", None, None));
        assert_eq!(forward[0]["active"], id2);
        // Corrupt only the new release's disposable test database: startup
        // must roll back before any request reaches it.
        fs::write(
            store
                .join("releases")
                .join(id2)
                .join("data/service-0.sqlite"),
            b"not a database",
        )
        .unwrap();
        let recovered = parse(command(
            "serve",
            None,
            Some("{\"requests\":[{\"amount\":1}]}\n"),
        ));
        assert_eq!(recovered[0]["startup_rollback"]["active"], id);
        assert_eq!(recovered[1]["active"], id);
        assert_eq!(recovered[2]["responses"], json!([{"units":30,"result":30}]));
        assert_eq!(parse(command("status", None, None))[0]["active"], id);
        assert!(!store.join(".deployment-lock").exists());
    }
}
