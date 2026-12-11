//! Explicit private PostgreSQL pool; never provisions or modifies infrastructure.
use crate::{RelationalModel, draft_postgres_relational_application};
use std::{
    fs,
    process::{Command, Stdio},
};
pub fn run_postgres_pool(
    model: &RelationalModel,
    replicas: usize,
    port: u16,
) -> Result<(), String> {
    run_postgres_pool_bounded(model, replicas, port, replicas)
}
pub fn run_postgres_pool_bounded(
    model: &RelationalModel,
    replicas: usize,
    port: u16,
    maximum: usize,
) -> Result<(), String> {
    if !(1..=4).contains(&replicas) || maximum < replicas || maximum > 4 {
        return Err("replica budget must be 1-4".into());
    }
    let draft = draft_postgres_relational_application(model)?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("composer-pg-pool-{}-{nonce}", std::process::id()));
    fs::create_dir(&root).map_err(|e| e.to_string())?;
    let result = (|| {
        for (name, data) in draft.files {
            fs::write(root.join(name), data).map_err(|e| e.to_string())?;
        }
        let runner = root.join("pool.py");
        fs::write(&runner, include_str!("pg_replica_pool.py")).map_err(|e| e.to_string())?;
        let status = Command::new("python")
            .args(["-I", "-B"])
            .arg(runner)
            .arg(&root)
            .args([
                "--replicas",
                &replicas.to_string(),
                "--port",
                &port.to_string(),
                "--max-replicas",
                &maximum.to_string(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("private PostgreSQL pool failed: {status}"));
        }
        Ok(())
    })();
    fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    result
}
