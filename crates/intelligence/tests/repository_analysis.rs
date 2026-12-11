use std::{fs, path::PathBuf};

use composer_intelligence::{
    CapsuleOptions, ImportResolution, SourceLanguage, analyze_repository, create_feature_capsule,
};
use uuid::Uuid;

fn temporary_workspace() -> PathBuf {
    std::env::temp_dir().join(format!("composer-analysis-{}", Uuid::new_v4()))
}

#[test]
fn analyzes_multilanguage_repository_and_builds_transitive_capsule() {
    let workspace = temporary_workspace();
    let repository = workspace.join("source");
    fs::create_dir_all(repository.join("src")).unwrap();
    fs::create_dir_all(repository.join("web")).unwrap();
    fs::create_dir_all(repository.join("python")).unwrap();
    fs::create_dir_all(repository.join("go")).unwrap();

    fs::write(
        repository.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(repository.join("LICENSE"), "MIT License\n").unwrap();

    fs::write(
        repository.join("src/lib.rs"),
        "mod auth;\npub fn authenticate_user() { auth::verify_token(); }\n",
    )
    .unwrap();
    fs::write(repository.join("src/auth.rs"), "pub fn verify_token() {}\n").unwrap();

    fs::write(
        repository.join("web/app.ts"),
        "import { signIn } from './auth';\nexport function loginUser() { signIn(); }\n",
    )
    .unwrap();
    fs::write(
        repository.join("web/auth.ts"),
        "export function signIn() {}\n",
    )
    .unwrap();

    fs::write(
        repository.join("python/auth.py"),
        "from tokens import verify_python_token\ndef authenticate_python_user():\n    verify_python_token()\n",
    )
    .unwrap();
    fs::write(
        repository.join("python/tokens.py"),
        "def verify_python_token():\n    return True\n",
    )
    .unwrap();

    fs::write(
        repository.join("go/auth.go"),
        "package auth\nimport \"context\"\nfunc AuthenticateGoUser(ctx context.Context) error { return nil }\n",
    )
    .unwrap();

    let graph = analyze_repository(&repository).unwrap();

    assert!(graph.summary.languages.contains(&SourceLanguage::Rust));
    assert!(
        graph
            .summary
            .languages
            .contains(&SourceLanguage::TypeScript)
    );
    assert!(graph.summary.languages.contains(&SourceLanguage::Python));
    assert!(graph.summary.languages.contains(&SourceLanguage::Go));
    assert!(graph.summary.symbols_found >= 7);
    assert!(
        graph.summary.local_imports_resolved >= 3,
        "expected local imports to resolve; import graph: {:#?}",
        graph.imports
    );

    let rust_seed = graph
        .symbols
        .iter()
        .find(|symbol| symbol.name == "authenticate_user")
        .expect("Rust seed symbol should be indexed");

    let capsule = create_feature_capsule(
        &graph,
        &CapsuleOptions {
            capability_id: "authentication".to_owned(),
            description: "Authenticate users and verify tokens".to_owned(),
            seed_symbol_ids: vec![rust_seed.id.clone()],
            output_dir: workspace.join("capsule"),
        },
    )
    .unwrap();

    assert!(
        capsule
            .manifest
            .included_source_files
            .contains(&PathBuf::from("src/lib.rs"))
    );
    assert!(
        capsule
            .manifest
            .included_source_files
            .contains(&PathBuf::from("src/auth.rs"))
    );
    assert!(
        capsule
            .manifest
            .license_evidence_files
            .contains(&PathBuf::from("LICENSE"))
    );
    assert!(capsule.manifest.license_review_required);
    assert!(capsule.output_dir.join("source/src/auth.rs").is_file());
    assert!(capsule.output_dir.join("manifest.json").is_file());

    let go_context = graph
        .imports
        .iter()
        .find(|item| item.target == "context")
        .expect("Go import should be extracted");
    assert_eq!(
        go_context.resolution,
        ImportResolution::UnresolvedOrExternal
    );

    let _ = fs::remove_dir_all(workspace);
}

#[test]
fn python_capsule_retains_relative_sibling_imports_and_initializers() {
    let workspace = temporary_workspace();
    let repository = workspace.join("source");
    fs::create_dir_all(repository.join("pkg")).unwrap();
    for (path, source) in [
        ("pkg/__init__.py", "from . import defaults\n"),
        (
            "pkg/entry.py",
            "from . import helper as h, other\ndef convert(value):\n    return h.clean(value) + other.suffix\n",
        ),
        (
            "pkg/helper.py",
            "def clean(value):\n    return value.strip()\n",
        ),
        ("pkg/other.py", "suffix = '!'\n"),
        ("pkg/defaults.py", "DEFAULT = 'x'\n"),
        ("pkg/unrelated.py", "unused = 1\n"),
    ] {
        fs::write(repository.join(path), source).unwrap();
    }
    let graph = analyze_repository(&repository).unwrap();
    let seed = graph.symbols.iter().find(|s| s.name == "convert").unwrap();
    let capsule = create_feature_capsule(
        &graph,
        &CapsuleOptions {
            capability_id: "relative-import".into(),
            description: "Convert a value".into(),
            seed_symbol_ids: vec![seed.id.clone()],
            output_dir: workspace.join("capsule"),
        },
    )
    .unwrap();
    let files = &capsule.manifest.included_source_files;
    for path in [
        "pkg/entry.py",
        "pkg/__init__.py",
        "pkg/helper.py",
        "pkg/other.py",
        "pkg/defaults.py",
    ] {
        assert!(
            files.contains(&PathBuf::from(path)),
            "missing {path}: {files:?}"
        );
    }
    assert!(!files.contains(&PathBuf::from("pkg/unrelated.py")));
    let _ = fs::remove_dir_all(workspace);
}

#[test]
fn python_capsule_follows_members_of_named_packages() {
    let workspace = temporary_workspace();
    let repository = workspace.join("source");
    fs::create_dir_all(repository.join("pkg/tools/nested")).unwrap();
    for (path, source) in [
        ("pkg/__init__.py", "from .main import run\n"),
        (
            "pkg/main.py",
            "from .tools import helper as h, nested, LABEL\nfrom pkg.tools import other\ndef run():\n    return h.clean(other.value)\n",
        ),
        ("pkg/tools/__init__.py", "LABEL = 'x'\n"),
        (
            "pkg/tools/helper.py",
            "from .nested import leaf\ndef clean(value):\n    return leaf.clean(value)\n",
        ),
        ("pkg/tools/other.py", "value = ' x '\n"),
        ("pkg/tools/nested/__init__.py", ""),
        (
            "pkg/tools/nested/leaf.py",
            "def clean(value):\n    return value.strip()\n",
        ),
        ("pkg/tools/unrelated.py", "unused = 1\n"),
        (
            "pkg/tools/entry.py",
            "def convert(value):\n    return value.strip()\n",
        ),
    ] {
        fs::write(repository.join(path), source).unwrap();
    }
    let graph = analyze_repository(&repository).unwrap();
    let seed = graph.symbols.iter().find(|s| s.name == "convert").unwrap();
    let capsule = create_feature_capsule(
        &graph,
        &CapsuleOptions {
            capability_id: "named-package-members".into(),
            description: "Convert a value".into(),
            seed_symbol_ids: vec![seed.id.clone()],
            output_dir: workspace.join("capsule"),
        },
    )
    .unwrap();
    for path in [
        "pkg/main.py",
        "pkg/tools/helper.py",
        "pkg/tools/other.py",
        "pkg/tools/nested/__init__.py",
        "pkg/tools/nested/leaf.py",
    ] {
        assert!(
            capsule
                .manifest
                .included_source_files
                .contains(&PathBuf::from(path)),
            "missing {path}"
        );
    }
    assert!(
        !capsule
            .manifest
            .included_source_files
            .contains(&PathBuf::from("pkg/tools/unrelated.py"))
    );
    assert!(!graph.imports.iter().any(|i| i.target.ends_with(".LABEL")));
    fs::remove_dir_all(workspace).unwrap();
}

#[test]
fn resolves_rust_modules_using_nested_cargo_package_roots() {
    let workspace = temporary_workspace();
    let package = workspace.join("serde_core");
    fs::create_dir_all(package.join("src/ser")).unwrap();
    fs::write(
        package.join("Cargo.toml"),
        "[package]\nname = \"serde_core\"\n",
    )
    .unwrap();
    fs::write(package.join("src/lib.rs"), "pub mod ser;\n").unwrap();
    fs::write(
        package.join("src/ser/mod.rs"),
        "pub use self::impossible::Impossible;\nuse crate::lib::*;\n",
    )
    .unwrap();
    fs::write(
        package.join("src/ser/impossible.rs"),
        "pub struct Impossible;\n",
    )
    .unwrap();
    fs::write(
        package.join("src/ser/impls.rs"),
        "use super::SerializeStruct;\npub fn build() {}\n",
    )
    .unwrap();

    let graph = analyze_repository(&workspace).unwrap();
    let sibling_import = graph
        .imports
        .iter()
        .find(|dependency| dependency.target == "self::impossible::Impossible")
        .expect("self module import should be parsed");
    assert_eq!(sibling_import.resolution, ImportResolution::Local);
    assert_eq!(
        sibling_import.resolved_file,
        Some(PathBuf::from("serde_core/src/ser/impossible.rs"))
    );

    let crate_import = graph
        .imports
        .iter()
        .find(|dependency| dependency.target == "crate::lib::*")
        .expect("crate-root import should be parsed");
    assert_eq!(crate_import.resolution, ImportResolution::Local);
    assert_eq!(
        crate_import.resolved_file,
        Some(PathBuf::from("serde_core/src/lib.rs"))
    );

    let super_import = graph
        .imports
        .iter()
        .find(|dependency| dependency.target == "super::SerializeStruct")
        .expect("super item import should be parsed");
    assert_eq!(super_import.resolution, ImportResolution::Local);
    assert_eq!(
        super_import.resolved_file,
        Some(PathBuf::from("serde_core/src/ser/mod.rs"))
    );

    let _ = fs::remove_dir_all(workspace);
}

#[test]
fn resolves_nested_rust_imports_from_logical_module_directories() {
    let workspace = temporary_workspace();
    let src = workspace.join("src");
    fs::create_dir_all(src.join("outer")).unwrap();
    fs::create_dir_all(src.join("directory")).unwrap();
    fs::write(workspace.join("Cargo.toml"), "[package]\nname='nested'\n").unwrap();
    fs::write(
        src.join("lib.rs"),
        "pub mod outer; pub mod directory; pub fn root_fn() {}\n",
    )
    .unwrap();
    fs::write(
        src.join("outer.rs"),
        "pub mod child; use self::child::leaf; use crate::outer::child::leaf; use crate::outer::Child; mod tests { use super::child::leaf; use super::*; }\n",
    )
    .unwrap();
    fs::write(
        src.join("outer/child.rs"),
        "pub fn leaf() {} use super::super::root_fn;\n",
    )
    .unwrap();
    fs::write(src.join("directory/mod.rs"), "use super::root_fn;\n").unwrap();
    let graph = analyze_repository(&workspace).unwrap();
    for (source, target, expected) in [
        ("src/outer.rs", "crate::outer::Child", "src/outer.rs"),
        ("src/outer.rs", "super::child::leaf", "src/outer/child.rs"),
        ("src/outer.rs", "super::*", "src/outer.rs"),
        ("src/outer.rs", "self::child::leaf", "src/outer/child.rs"),
        (
            "src/outer.rs",
            "crate::outer::child::leaf",
            "src/outer/child.rs",
        ),
        ("src/outer/child.rs", "super::super::root_fn", "src/lib.rs"),
        ("src/directory/mod.rs", "super::root_fn", "src/lib.rs"),
    ] {
        let edge = graph
            .imports
            .iter()
            .find(|i| i.source_file == std::path::Path::new(source) && i.target == target)
            .unwrap();
        assert_eq!(edge.resolution, ImportResolution::Local, "{target}");
        assert_eq!(
            edge.resolved_file,
            Some(PathBuf::from(expected)),
            "{target}"
        );
    }
    // Actual same-module filesystem ambiguity still fails closed.
    fs::create_dir_all(src.join("outer/child")).unwrap();
    fs::write(src.join("outer/child/mod.rs"), "pub fn leaf() {}").unwrap();
    let graph = analyze_repository(&workspace).unwrap();
    let edge = graph
        .imports
        .iter()
        .find(|i| i.target == "crate::outer::child::leaf")
        .unwrap();
    assert_eq!(edge.resolution, ImportResolution::Ambiguous);
    assert!(edge.resolved_file.is_none());
    fs::remove_dir_all(workspace).unwrap();
}

#[test]
fn resolves_go_module_imports_to_all_files_in_a_local_package() {
    let workspace = temporary_workspace();
    let repository = workspace.join("go-project");
    fs::create_dir_all(repository.join("cmd")).unwrap();
    fs::create_dir_all(repository.join("internal/auth")).unwrap();

    fs::write(
        repository.join("go.mod"),
        "module example.com/composer\ngo 1.22\n",
    )
    .unwrap();
    fs::write(
        repository.join("cmd/main.go"),
        "package main\nimport \"example.com/composer/internal/auth\"\nfunc main() { auth.Start() }\n",
    )
    .unwrap();
    fs::write(
        repository.join("internal/auth/auth.go"),
        "package auth\nfunc Start() {}\n",
    )
    .unwrap();
    fs::write(
        repository.join("internal/auth/token.go"),
        "package auth\nfunc Verify() bool { return true }\n",
    )
    .unwrap();

    let graph = analyze_repository(&repository).unwrap();
    let dependency = graph
        .imports
        .iter()
        .find(|item| item.target == "example.com/composer/internal/auth")
        .expect("local Go module import should be present");

    assert_eq!(dependency.resolution, ImportResolution::Local);
    assert_eq!(
        dependency.resolved_files,
        vec![
            PathBuf::from("internal/auth/auth.go"),
            PathBuf::from("internal/auth/token.go")
        ]
    );

    let _ = fs::remove_dir_all(workspace);
}

#[cfg(windows)]
#[test]
fn windows_long_checkout_keeps_pinned_git_provenance() {
    use std::process::Command;

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let workspace = temporary_workspace();
    fs::create_dir_all(&workspace).unwrap();
    let _cleanup = Cleanup(workspace.clone());
    let short = workspace.join("short");
    fs::create_dir(&short).unwrap();
    let git = |root: &std::path::Path, args: &[&str]| {
        let result = Command::new("git")
            .args(["-c", "core.longpaths=true", "-c", "core.hooksPath=NUL"])
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    git(&short, &["init", "-q", "--object-format=sha1"]);
    git(&short, &["config", "--local", "core.longpaths", "false"]);
    git(&short, &["config", "--local", "core.autocrlf", "false"]);
    git(
        &short,
        &["config", "--local", "user.name", "Composer fixture"],
    );
    git(
        &short,
        &["config", "--local", "user.email", "fixture@example.invalid"],
    );
    git(&short, &["config", "--local", "commit.gpgsign", "false"]);
    git(
        &short,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/fixture.git",
        ],
    );
    fs::write(
        short.join("fixture.py"),
        "def count_words(text):\n    return len(text.split())\n",
    )
    .unwrap();
    fs::write(short.join("LICENSE"), "MIT License\n").unwrap();
    git(&short, &["add", "--", "fixture.py", "LICENSE"]);
    git(&short, &["commit", "-q", "-m", "fixture"]);
    let commit = git(&short, &["rev-parse", "--verify", "HEAD^{commit}"]);
    let tree = git(&short, &["rev-parse", "--verify", "HEAD^{tree}"]);
    // Leave the checkout path below MAX_PATH but make the loose object path
    // exceed it, matching the native construction layout.
    let parent = workspace.join("discovery-work");
    fs::create_dir(&parent).unwrap();
    let parent_length = parent.to_string_lossy().encode_utf16().count();
    let repository = parent.join("r".repeat(220usize.saturating_sub(parent_length + 1).max(1)));
    fs::rename(&short, &repository).unwrap();
    let graph = analyze_repository(&repository).unwrap();
    let seed = graph
        .symbols
        .iter()
        .find(|s| s.name == "count_words")
        .unwrap();
    let result = create_feature_capsule(
        &graph,
        &CapsuleOptions {
            capability_id: "word-count".into(),
            description: "Count words".into(),
            seed_symbol_ids: vec![seed.id.clone()],
            output_dir: workspace.join("capsule"),
        },
    )
    .unwrap();
    assert_eq!(
        result.manifest.source_commit_sha.as_deref(),
        Some(commit.as_str())
    );
    assert_eq!(
        result.manifest.source_tree_sha.as_deref(),
        Some(tree.as_str())
    );
    assert_eq!(
        result.manifest.source_repository_url.as_deref(),
        Some("https://github.com/example/fixture.git")
    );
    assert_eq!(
        result.manifest.license_evidence_files,
        vec![PathBuf::from("LICENSE")]
    );
    assert!(
        result
            .manifest
            .included_source_files
            .contains(&PathBuf::from("fixture.py"))
    );
}
