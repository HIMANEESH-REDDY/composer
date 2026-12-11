#![cfg(windows)]

use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

#[test]
#[ignore = "requires local exact pinned word-count checkout at native construction-depth path; static only"]
fn pinned_wordcount_capsule_matches_git_objects() {
    let repo = PathBuf::from(std::env::var_os("COMPOSER_PINNED_WORDCOUNT_CHECKOUT").unwrap());
    let pin = "8aaf74859a8d7546c12d6d3ede226781d17ac195";
    let tree = "f5ce7d2eabb55e2da9182e910f511e16a2ca64a4";
    let url = "https://github.com/tenheadedlion/eleventy-plugin-wordcount-extended.git";
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "core.longpaths=true", "-c", "core.hooksPath=NUL"])
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    assert_eq!(
        String::from_utf8(git(&["rev-parse", "--verify", "HEAD^{commit}"]))
            .unwrap()
            .trim(),
        pin
    );
    assert_eq!(
        String::from_utf8(git(&["rev-parse", "--verify", "HEAD^{tree}"]))
            .unwrap()
            .trim(),
        tree
    );
    assert_eq!(
        String::from_utf8(git(&["remote", "get-url", "origin"]))
            .unwrap()
            .trim(),
        url
    );
    assert!(git(&["status", "--porcelain"]).is_empty());
    let graph = analyze_repository(&repo).unwrap();
    let entry = Path::new("src/wordcount.js");
    let seeds = graph
        .symbols
        .iter()
        .filter(|s| {
            s.file_path == entry
                && s.parent_symbol_id.is_none()
                && s.kind == composer_intelligence::SymbolKind::Function
        })
        .map(|s| s.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(seeds.len(), 2);
    let output = repo
        .parent()
        .unwrap()
        .join(format!("probe-{}", Uuid::new_v4()));
    let result = create_feature_capsule(
        &graph,
        &CapsuleOptions {
            capability_id: "word-count".into(),
            description: "Count whitespace-separated words".into(),
            seed_symbol_ids: seeds,
            output_dir: output.clone(),
        },
    )
    .unwrap();
    let m = &result.manifest;
    println!(
        "CAPSULE={} commit={:?} tree={:?} files={}",
        output.display(),
        m.source_commit_sha,
        m.source_tree_sha,
        m.files.len()
    );
    assert_eq!(m.source_commit_sha.as_deref(), Some(pin));
    assert_eq!(m.source_tree_sha.as_deref(), Some(tree));
    assert_eq!(m.source_repository_url.as_deref(), Some(url));
    assert_eq!(m.included_source_files, vec![entry.to_path_buf()]);
    assert_eq!(m.license_evidence_files, vec![PathBuf::from("LICENSE")]);
    assert!(m.external_or_unresolved_imports.is_empty());
    assert_eq!(m.files.len(), 3);
    for file in &m.files {
        let rel = file
            .source_path
            .as_ref()
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = fs::read(output.join(&file.capsule_path)).unwrap();
        assert_eq!(
            bytes,
            git(&["cat-file", "blob", &format!("{pin}:{rel}")]),
            "exact Git object {rel}"
        );
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), file.sha256);
        assert_eq!(bytes.len() as u64, file.size_bytes);
        println!("EXACT_GIT_BLOB {rel} bytes={}", bytes.len());
    }
}
