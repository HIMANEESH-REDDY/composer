use composer_intelligence::{analyze_repository, recommend_feature_seeds};
use std::{fs, path::PathBuf};

const REQUIREMENT: &str = "Extract the actual graph execution runtime: compile directed state graphs, schedule independent tasks, propagate state, route conditional edges, checkpoint progress and resume after interruption. Exclude UI, CLI, cloud hosting and examples.";

#[test]
fn explicit_exclusion_does_not_promote_examples() {
    let root = std::env::temp_dir().join(format!("composer-ranking-{}", uuid::Uuid::new_v4()));
    for (file, content) in [
        (
            "libs/cli/examples/graph.py",
            "def workflow_state_graph(): pass\n",
        ),
        ("libs/runtime/graph/state.py", "class StateGraph: pass\n"),
        (
            "libs/runtime/graph/executor.py",
            "def execute_graph(): pass\n",
        ),
    ] {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let graph = analyze_repository(&root).unwrap();
    let hits = recommend_feature_seeds(&graph, "durable-workflow-core", REQUIREMENT, 12);
    fs::remove_dir_all(root).unwrap();
    assert!(!hits.is_empty());
    assert!(
        hits.iter().all(|h| h.file_path.starts_with("libs/runtime")),
        "excluded candidates: {hits:?}"
    );
}

#[test]
#[ignore = "requires the pinned upstream checkout in COMPOSER_LANGGRAPH_SOURCE"]
fn pinned_langgraph_runtime_selection() {
    let root = PathBuf::from(std::env::var_os("COMPOSER_LANGGRAPH_SOURCE").unwrap());
    let graph = analyze_repository(&root).unwrap();
    let hits = recommend_feature_seeds(&graph, "durable-workflow-core", REQUIREMENT, 12);
    for hit in &hits {
        println!("{} {} {}", hit.score, hit.name, hit.file_path.display());
    }
    assert_eq!(hits.len(), 12);
    assert!(
        hits.iter()
            .all(|h| !h.file_path.starts_with("libs/cli/examples")),
        "CLI example ranked despite exclusion"
    );
    assert!(
        hits.iter().any(
            |h| h.file_path.starts_with("libs/langgraph/langgraph/pregel")
                || h.file_path == std::path::Path::new("libs/langgraph/langgraph/graph/state.py")
        ),
        "no core graph execution source in recommendations"
    );
}

// Diagnostic artifact only. No upstream code is executed or approved.
#[test]
#[ignore = "requires pinned upstream source and an unused COMPOSER_LANGGRAPH_CAPSULE path"]
fn pinned_langgraph_capsule_diagnostic() {
    use composer_intelligence::{CapsuleOptions, create_feature_capsule};
    use std::process::Command;
    let root = PathBuf::from(std::env::var_os("COMPOSER_LANGGRAPH_SOURCE").unwrap());
    let destination = PathBuf::from(std::env::var_os("COMPOSER_LANGGRAPH_CAPSULE").unwrap());
    let revision = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(revision.status.success());
    assert_eq!(
        String::from_utf8(revision.stdout).unwrap().trim(),
        "1947e3b58703d9a1f62db6a29af3376c44ad0c25"
    );
    let graph = analyze_repository(&root).unwrap();
    let hits = recommend_feature_seeds(&graph, "durable-workflow-core", REQUIREMENT, 12);
    let capsule = create_feature_capsule(
        &graph,
        &CapsuleOptions {
            capability_id: "durable-workflow-core".to_owned(),
            description: REQUIREMENT.to_owned(),
            seed_symbol_ids: hits.iter().map(|hit| hit.symbol_id.clone()).collect(),
            output_dir: destination.clone(),
        },
    )
    .unwrap();
    let manifest = capsule.manifest;
    assert_eq!(
        manifest.source_commit_sha.as_deref(),
        Some("1947e3b58703d9a1f62db6a29af3376c44ad0c25")
    );
    println!(
        "DIAGNOSTIC_SOURCE_FILES={} UNRESOLVED_IMPORTS={} UNFOLLOWED_REFERENCES={}",
        manifest.included_source_files.len(),
        manifest.external_or_unresolved_imports.len(),
        manifest.unfollowed_symbol_references.len()
    );
    for path in &manifest.included_source_files {
        println!("SOURCE {}", path.display());
    }
    println!("CAPSULE {}", destination.display());
    // The diagnostic deliberately keeps the partial capsule for independent
    // inspection; this is not a runnable application or dependency closure pass.
}

#[test]
fn implementation_seeds_do_not_include_test_code_by_default() {
    let root = std::env::temp_dir().join(format!(
        "composer-production-ranking-{}",
        uuid::Uuid::new_v4()
    ));
    for (file, content) in [
        ("src/worker.py", "def execute_workflow(): pass\n"),
        (
            "tests/test_workflow.py",
            "def test_execute_workflow(): pass\n",
        ),
        ("src/test_worker.py", "def test_execute_workflow(): pass\n"),
        (
            "libs/engine-conformance/check.py",
            "def execute_workflow(): pass\n",
        ),
        ("bench/run.py", "def execute_workflow(): pass\n"),
    ] {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let graph = analyze_repository(&root).unwrap();
    let hits = recommend_feature_seeds(&graph, "workflow", "execute workflow runtime", 12);
    let explicit = recommend_feature_seeds(&graph, "workflow", "workflow tests", 12);
    fs::remove_dir_all(root).unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].file_path, PathBuf::from("src/worker.py"));
    assert!(explicit.iter().any(|h| h.file_path.starts_with("tests")));
}

#[test]
fn python_workspace_namespace_imports_follow_declared_package_roots() {
    use composer_intelligence::{ImportResolution, analyze_feature_boundary};
    let root =
        std::env::temp_dir().join(format!("composer-package-roots-{}", uuid::Uuid::new_v4()));
    for (file, content) in [
        ("libs/engine/pyproject.toml", "[project]\nname='engine'\n"),
        ("libs/store/pyproject.toml", "[project]\nname='store'\n"),
        (
            "libs/engine/space/graph/state.py",
            "from space.runtime import run\nfrom space.store.base import Checkpoint\ndef compile(): return run()\n",
        ),
        (
            "libs/engine/space/runtime/__init__.py",
            "from space.runtime.worker import run\n",
        ),
        (
            "libs/engine/space/runtime/worker.py",
            "def run(): return 1\n",
        ),
        ("libs/store/space/store/base.py", "class Checkpoint: pass\n"),
        ("examples/space/runtime.py", "def run(): return 0\n"),
    ] {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let graph = analyze_repository(&root).unwrap();
    let seed = graph
        .symbols
        .iter()
        .find(|s| s.name == "compile")
        .unwrap()
        .id
        .clone();
    let boundary =
        analyze_feature_boundary(&graph, "workflow", "execute workflow", &[seed]).unwrap();
    assert!(
        graph
            .imports
            .iter()
            .any(|i| i.target == "space.store.base" && i.resolution == ImportResolution::Local)
    );
    for path in [
        "libs/engine/space/runtime/__init__.py",
        "libs/engine/space/runtime/worker.py",
        "libs/store/space/store/base.py",
    ] {
        assert!(
            boundary.included_files.contains(&PathBuf::from(path)),
            "missing {path}: {:?}",
            boundary.included_files
        );
    }
    assert!(
        !boundary
            .included_files
            .iter()
            .any(|p| p.starts_with("examples"))
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "requires pinned upstream source and an unused COMPOSER_LANGGRAPH_CAPSULE path"]
fn pinned_langgraph_core_boundary_acceptance() {
    use composer_intelligence::{CapsuleOptions, create_feature_capsule};
    use std::process::Command;
    let root = PathBuf::from(std::env::var_os("COMPOSER_LANGGRAPH_SOURCE").unwrap());
    let dest = PathBuf::from(std::env::var_os("COMPOSER_LANGGRAPH_CAPSULE").unwrap());
    let rev = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(rev.status.success());
    assert_eq!(
        String::from_utf8(rev.stdout).unwrap().trim(),
        "1947e3b58703d9a1f62db6a29af3376c44ad0c25"
    );
    let graph = analyze_repository(&root).unwrap();
    let hits = recommend_feature_seeds(&graph, "durable-workflow-core", REQUIREMENT, 12);
    let capsule = create_feature_capsule(
        &graph,
        &CapsuleOptions {
            capability_id: "durable-workflow-core".to_owned(),
            description: REQUIREMENT.to_owned(),
            seed_symbol_ids: hits.iter().map(|h| h.symbol_id.clone()).collect(),
            output_dir: dest,
        },
    )
    .unwrap();
    let paths: Vec<String> = capsule
        .manifest
        .included_source_files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    for path in [
        "libs/langgraph/langgraph/graph/state.py",
        "libs/langgraph/langgraph/pregel/_loop.py",
        "libs/langgraph/langgraph/pregel/_runner.py",
        "libs/checkpoint/langgraph/checkpoint/base/__init__.py",
    ] {
        assert!(
            paths.iter().any(|p| p == path),
            "missing runtime source {path}"
        );
    }
    let unrelated: Vec<_> = paths
        .iter()
        .filter(|p| {
            p.contains("/tests/")
                || p.contains("/bench/")
                || p.contains("/examples/")
                || p.starts_with("libs/checkpoint-conformance/")
        })
        .collect();
    println!(
        "CORE_FILES={} UNRELATED_FILES={} UNRESOLVED={} UNFOLLOWED={}",
        paths.len(),
        unrelated.len(),
        capsule.manifest.external_or_unresolved_imports.len(),
        capsule.manifest.unfollowed_symbol_references.len()
    );
    assert!(unrelated.is_empty(), "nonproduction sources: {unrelated:?}");
}
