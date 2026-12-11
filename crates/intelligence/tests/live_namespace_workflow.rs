//! Live application test of the package-aware capsule boundary.
//! First-party fixture, not upstream LangGraph behavioral acceptance.
use composer_intelligence::{
    CapsuleOptions, analyze_repository, create_feature_capsule, recommend_feature_seeds,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};

const IMAGE: &str = "sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7";

#[test]
#[ignore = "requires the pinned local Python Docker image"]
fn extracted_namespace_workflow_survives_process_interruption() {
    let root = std::env::temp_dir().join(format!("composer-workflow-app-{}", uuid::Uuid::new_v4()));
    let source = root.join("upstream");
    let capsule = root.join("capsule");
    let state = root.join("state");
    fs::create_dir_all(&state).unwrap();
    for (file, content) in [
        (
            "libs/engine/pyproject.toml",
            "[project]\nname='fixture-engine'\n",
        ),
        (
            "libs/rules/pyproject.toml",
            "[project]\nname='fixture-rules'\n",
        ),
        (
            "libs/storage/pyproject.toml",
            "[project]\nname='fixture-storage'\n",
        ),
        (
            "libs/engine/flow/engine.py",
            r#"import json, os, sys
from flow.rules import route
from flow.storage import checkpoint, complete

def checkout_workflow(mode, key, amount):
    if mode == "stage":
        checkpoint(key, amount)
        os._exit(73)
    if mode == "resume":
        return complete(key, route)
    checkpoint(key, amount)
    return complete(key, route)

if __name__ == "__main__":
    print(json.dumps(checkout_workflow(sys.argv[1], sys.argv[2], int(sys.argv[3]))))
"#,
        ),
        (
            "libs/rules/src/flow/rules.py",
            r#"def route(amount):
    if amount >= 100:
        return ("discount", amount - amount // 10)
    return ("standard", amount)
"#,
        ),
        (
            "libs/storage/flow/storage.py",
            r#"import sqlite3

def db():
    c = sqlite3.connect("/state/checkpoint.sqlite")
    c.execute("CREATE TABLE IF NOT EXISTS checkpoint (id TEXT PRIMARY KEY, amount INTEGER NOT NULL, branch TEXT, total INTEGER)")
    return c

def checkpoint(key, amount):
    with db() as c:
        c.execute("INSERT OR IGNORE INTO checkpoint(id,amount) VALUES (?,?)", (key,amount))

def complete(key, route):
    with db() as c:
        amount, branch, total = c.execute("SELECT amount,branch,total FROM checkpoint WHERE id=?", (key,)).fetchone()
        if branch is None:
            branch, total = route(amount)
            c.execute("UPDATE checkpoint SET branch=?, total=? WHERE id=?", (branch,total,key))
        return {"id":key, "amount":amount, "branch":branch, "total":total}
"#,
        ),
        (
            "libs/engine/tests/test_checkout.py",
            "def test_checkout_workflow(): pass\n",
        ),
    ] {
        let path = source.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let graph = analyze_repository(&source).unwrap();
    let hits = recommend_feature_seeds(&graph, "checkout-workflow", "checkout workflow", 1);
    assert_eq!(
        hits[0].file_path,
        PathBuf::from("libs/engine/flow/engine.py")
    );
    let result = create_feature_capsule(
        &graph,
        &CapsuleOptions {
            capability_id: "checkout-workflow".to_owned(),
            description: "checkout workflow".to_owned(),
            seed_symbol_ids: vec![hits[0].symbol_id.clone()],
            output_dir: capsule.clone(),
        },
    )
    .unwrap();
    assert_eq!(result.manifest.included_source_files.len(), 3);
    let source_mount = format!(
        "type=bind,source={},target=/capsule,readonly",
        capsule.join("source").display()
    );
    let state_mount = format!("type=bind,source={},target=/state", state.display());
    let run = |mode: &str, key: &str, amount: &str| {
        Command::new("docker")
            .args([
                "run",
                "--rm",
                "--network",
                "none",
                "--read-only",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--memory",
                "128m",
                "--cpus",
                "1",
                "--pids-limit",
                "64",
                "--mount",
                &source_mount,
                "--mount",
                &state_mount,
                "-e",
                "PYTHONDONTWRITEBYTECODE=1",
                "-e",
                "PYTHONPATH=/capsule/libs/engine:/capsule/libs/rules/src:/capsule/libs/storage",
                "--entrypoint",
                "python",
                IMAGE,
                "-m",
                "flow.engine",
                mode,
                key,
                amount,
            ])
            .output()
            .unwrap()
    };
    let verify = |out: std::process::Output, expected: Value| {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let actual: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(actual, expected);
        println!("ACTUAL {actual}");
    };
    verify(
        run("run", "normal", "75"),
        json!({"id":"normal","amount":75,"branch":"standard","total":75}),
    );
    let stopped = run("stage", "interrupted", "120");
    assert_eq!(stopped.status.code(), Some(73));
    assert!(state.join("checkpoint.sqlite").is_file());
    println!("PROCESS_INTERRUPTED exit=73; SQLite checkpoint retained");
    let expected = json!({"id":"interrupted","amount":120,"branch":"discount","total":108});
    verify(run("resume", "interrupted", "0"), expected.clone());
    verify(run("resume", "interrupted", "0"), expected);
    verify(
        run("run", "boundary", "100"),
        json!({"id":"boundary","amount":100,"branch":"discount","total":90}),
    );
    println!(
        "EXTRACTED_APPLICATION={} SOURCE_FILES=3 LIVE_CASES=4",
        capsule.display()
    );
    // Keep the first-party artifact and database for inspection.
}
