//! Static extraction of the persistent checkpoint backend from the same pinned
//! upstream repository. This test does not authorize or execute upstream code.
use composer_intelligence::{
    CapsuleOptions, analyze_repository, create_feature_capsule, recommend_feature_seeds,
};
use std::{path::PathBuf, process::Command};

#[test]
#[ignore = "requires the pinned LangGraph checkout and new output path"]
fn extract_sqlite_checkpoint_backend() {
    let root = PathBuf::from(std::env::var_os("COMPOSER_LANGGRAPH_SOURCE").unwrap());
    let output = PathBuf::from(std::env::var_os("COMPOSER_LANGGRAPH_SQLITE_CAPSULE").unwrap());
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
    let description = "SQLite persistent checkpoint saver that stores and retrieves workflow checkpoints in a SQLite database, resumes durable state and pending writes. Exclude UI, CLI, cloud hosting and examples.";
    let hits = recommend_feature_seeds(&graph, "sqlite-checkpoint-saver", description, 12);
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
            capability_id: "sqlite-checkpoint-saver".to_owned(),
            description: description.to_owned(),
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
    for name in [
        "libs/checkpoint-sqlite/langgraph/checkpoint/sqlite/__init__.py",
        "libs/checkpoint-sqlite/langgraph/checkpoint/sqlite/_delta.py",
        "libs/checkpoint-sqlite/langgraph/checkpoint/sqlite/utils.py",
    ] {
        assert!(
            paths.iter().any(|p| p == name),
            "missing SQLite implementation: {name}"
        );
    }
    assert!(
        paths
            .iter()
            .all(|p| !p.contains("/tests/") && !p.contains("/bench/") && !p.contains("/examples/"))
    );
    println!(
        "SQLITE_CAPSULE_SOURCE_FILES={} UNRESOLVED={} UNFOLLOWED={}",
        paths.len(),
        capsule.manifest.external_or_unresolved_imports.len(),
        capsule.manifest.unfollowed_symbol_references.len()
    );
}
