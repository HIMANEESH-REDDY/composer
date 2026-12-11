//! Diagnostic for selecting a complete runtime from one free-text requirement.
//! Source is supplied by the operator; this is not repository discovery.
use composer_intelligence::{
    CapsuleOptions, analyze_repository, create_feature_capsule, recommend_feature_seeds,
};
use std::{path::PathBuf, process::Command};

#[test]
#[ignore = "requires the pinned upstream checkout and a fresh output directory"]
fn single_requirement_runtime_boundary() {
    let root = PathBuf::from(std::env::var_os("COMPOSER_LANGGRAPH_SOURCE").unwrap());
    let output = PathBuf::from(std::env::var_os("COMPOSER_REQUIREMENT_CAPSULE").unwrap());
    let requirement = std::env::var("COMPOSER_RUNTIME_REQUIREMENT").unwrap();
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
    let hits = recommend_feature_seeds(&graph, "runtime-capability", &requirement, 12);
    for hit in &hits {
        println!(
            "SEED {} {} {}",
            hit.score,
            hit.name,
            hit.file_path.display()
        );
    }
    let capsule = create_feature_capsule(
        &graph,
        &CapsuleOptions {
            capability_id: "runtime-capability".to_owned(),
            description: requirement,
            seed_symbol_ids: hits.iter().map(|h| h.symbol_id.clone()).collect(),
            output_dir: output,
        },
    )
    .unwrap();
    let paths: Vec<String> = capsule
        .manifest
        .included_source_files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    let required = [
        "libs/langgraph/langgraph/graph/state.py",
        "libs/langgraph/langgraph/pregel/_loop.py",
        "libs/langgraph/langgraph/pregel/_runner.py",
        "libs/checkpoint/langgraph/checkpoint/base/__init__.py",
        "libs/checkpoint-sqlite/langgraph/checkpoint/sqlite/__init__.py",
    ];
    let missing: Vec<_> = required
        .iter()
        .filter(|p| !paths.iter().any(|v| v == **p))
        .collect();
    println!(
        "SOURCE_FILES={} REQUIRED_PRESENT={} REQUIRED_MISSING={missing:?}",
        paths.len(),
        required.len() - missing.len()
    );
    assert!(missing.is_empty(), "incomplete runtime capability boundary");
}
