//! Bounded, advisory Python source-tree path selection.
pub(crate) fn python_module_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn valid_python_entry(entry: &str) -> bool {
    let parts = entry.split('/').collect::<Vec<_>>();
    (1..=8).contains(&parts.len())
        && parts
            .last()
            .and_then(|p| p.strip_suffix(".py"))
            .is_some_and(python_module_name)
        && parts[..parts.len() - 1]
            .iter()
            .all(|p| python_module_name(p))
}

pub(crate) type TreeEntry = (String, String, String, u64);

// Advisory root-file evidence may be obtained from the same complete,
// bounded pinned inventory used to select Python paths. This is not a
// source-license review or authorization.
pub(crate) fn tree_root_license_present(truncated: bool, entries: &[TreeEntry]) -> bool {
    !truncated
        && entries.len() <= 256
        && entries.iter().any(|(path, kind, mode, size)| {
            kind == "blob"
                && matches!(mode.as_str(), "100644" | "100755")
                && (1..=131072).contains(size)
                && matches!(
                    path.to_ascii_lowercase().as_str(),
                    "license" | "license.md" | "license.txt" | "license-mit" | "copying"
                )
        })
}

pub(crate) fn candidate_paths_with_rejections(
    truncated: bool,
    entries: &[TreeEntry],
    query: &str,
    module: Option<&str>,
) -> (Vec<String>, std::collections::BTreeMap<&'static str, usize>) {
    let mut counts = std::collections::BTreeMap::new();
    let mut reject = |reason: &'static str| *counts.entry(reason).or_insert(0) += 1;
    if truncated {
        reject("tree_truncated");
        return (vec![], counts);
    }
    if entries.len() > 256 {
        reject("tree_entry_limit");
        return (vec![], counts);
    }
    let terms = query
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| s.len() >= 3)
        .map(str::to_ascii_lowercase)
        .collect::<std::collections::BTreeSet<_>>();
    let module = module.map(str::to_ascii_lowercase);
    let excluded = |s: &str| {
        matches!(
            s,
            "test"
                | "tests"
                | "testing"
                | "example"
                | "examples"
                | "demo"
                | "demos"
                | "docs"
                | "benchmarks"
                | "scripts"
                | "setup"
                | "conftest"
        ) || s.starts_with("test_")
            || s.ends_with("_test")
    };
    let regular_initializers = entries
        .iter()
        .filter(|(path, kind, mode, size)| {
            path.ends_with("/__init__.py") && kind == "blob" && mode == "100644" && *size <= 131072
        })
        .map(|(path, _, _, _)| path.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut found = entries
        .iter()
        .filter_map(|(path, kind, mode, size)| {
            if kind != "blob" || mode != "100644" {
                reject("nonregular_blob");
                return None;
            }
            if *size == 0 || *size > 131072 {
                reject("source_size");
                return None;
            }
            if !path.ends_with(".py") {
                reject("non_python_path");
                return None;
            }
            if !valid_python_entry(path) {
                reject("unsafe_entry_path");
                return None;
            }
            let parts = path.split('/').collect::<Vec<_>>();
            let first_package = if parts.len() >= 3 && parts[0] == "src" {
                2
            } else {
                1
            };
            if parts.len() >= 3
                && (first_package..parts.len()).any(|i| {
                    !regular_initializers
                        .contains(format!("{}/__init__.py", parts[..i].join("/")).as_str())
                })
            {
                reject("missing_package_initializer");
                return None;
            }
            let stem = path.strip_suffix(".py")?.to_ascii_lowercase();
            let stem = stem.strip_prefix("src/").unwrap_or(&stem);
            if stem.split('/').any(excluded) {
                reject("nonruntime_path");
                return None;
            }
            let tokens = stem
                .split(|c: char| !c.is_ascii_alphanumeric())
                .collect::<std::collections::BTreeSet<_>>();
            let relevance = terms.iter().filter(|t| tokens.contains(t.as_str())).count();
            let module_match = module
                .as_ref()
                .is_some_and(|m| stem == m.as_str() || stem.starts_with(&format!("{m}/")));
            let basename = stem.rsplit('/').next().unwrap_or(stem);
            let base_tokens = basename
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| !t.is_empty())
                .collect::<std::collections::BTreeSet<_>>();
            let basename_hits = terms
                .iter()
                .filter(|t| base_tokens.contains(t.as_str()))
                .count();
            let extra = base_tokens.iter().filter(|t| !terms.contains(**t)).count();
            let conventional = matches!(path.as_str(), "main.py" | "cli.py" | "app.py");
            Some((
                std::cmp::Reverse(relevance),
                std::cmp::Reverse(module_match),
                conventional,
                std::cmp::Reverse(basename_hits),
                extra,
                path.clone(),
            ))
        })
        .collect::<Vec<_>>();
    found.sort();
    found.dedup_by(|a, b| a.5 == b.5);
    if found.len() > 8 {
        counts.insert("probe_budget", found.len() - 8);
    }
    (
        found
            .into_iter()
            .take(8)
            .map(|(_, _, _, _, _, path)| path)
            .collect(),
        counts,
    )
}

#[cfg(test)]
fn candidate_paths(
    truncated: bool,
    entries: &[TreeEntry],
    query: &str,
    module: Option<&str>,
) -> Vec<String> {
    candidate_paths_with_rejections(truncated, entries, query, module).0
}
#[cfg(test)]
mod tests {
    use super::*;
    fn file(path: &str) -> TreeEntry {
        (path.into(), "blob".into(), "100644".into(), 24)
    }
    #[test]
    fn finds_named_library_instead_of_only_conventional_root_scripts() {
        let entries = vec![
            file("main.py"),
            file("garden/pruning.py"),
            file("garden/soil.py"),
            file("setup.py"),
        ];
        let found = candidate_paths(false, &entries, "pruning", Some("garden"));
        assert_eq!(found.first().map(String::as_str), Some("garden/pruning.py"));
        assert!(!found.iter().any(|p| p == "setup.py"));
    }
    #[test]
    fn refuses_unsafe_nonruntime_and_unbounded_tree_entries() {
        let entries = vec![
            file("../escape.py"),
            file("a/b/c.py"),
            file("tests/test_plant.py"),
            ("garden/link.py".into(), "blob".into(), "120000".into(), 12),
            (
                "garden/big.py".into(),
                "blob".into(),
                "100644".into(),
                131073,
            ),
            file("garden/pruning.py"),
        ];
        assert_eq!(
            candidate_paths(false, &entries, "pruning", None),
            vec!["garden/pruning.py"]
        );
        assert!(candidate_paths(true, &entries, "pruning", None).is_empty());
        assert!(
            candidate_paths(
                false,
                &vec![file("garden/pruning.py"); 257],
                "pruning",
                None
            )
            .is_empty()
        );
    }
    #[test]
    fn conventional_src_packages_require_regular_initializers_and_rank_by_module() {
        let entries = vec![
            file("src/garden/__init__.py"),
            file("src/garden/pruning.py"),
            file("src/other/pruning.py"),
            file("src/garden/nested/__init__.py"),
            file("src/garden/nested/pruning.py"),
            file("tests/pruning.py"),
        ];
        let found = candidate_paths(false, &entries, "pruning", Some("garden"));
        assert!(found.contains(&"src/garden/pruning.py".to_owned()));
        assert!(found.contains(&"src/garden/nested/pruning.py".to_owned()));
        assert!(!found.contains(&"src/other/pruning.py".to_owned()));
        assert!(!valid_python_entry("src/../pruning.py"));
        assert!(!valid_python_entry("src/garden/a.py/other.py"));
    }

    #[test]
    fn nested_root_packages_require_every_regular_initializer() {
        let entries = vec![
            file("garden/__init__.py"),
            file("garden/tools/__init__.py"),
            file("garden/tools/pruning.py"),
            file("garden/missing/pruning.py"),
            (
                "garden/link/__init__.py".into(),
                "blob".into(),
                "120000".into(),
                12,
            ),
            file("garden/link/pruning.py"),
            file("garden/tests/__init__.py"),
            file("garden/tests/pruning.py"),
        ];
        let paths = candidate_paths(false, &entries, "pruning", Some("garden"));
        assert_eq!(paths, vec!["garden/tools/pruning.py"]);
        assert!(!valid_python_entry("garden/../tools/pruning.py"));
        assert!(!valid_python_entry("garden/a/b/c/d/e/f/g/pruning.py"));
    }

    #[test]
    fn operation_module_beats_related_helpers_with_same_package_terms() {
        let rows = vec![
            file("url_normalize/normalize_fragment.py"),
            file("url_normalize/normalize_host.py"),
            file("url_normalize/normalize.py"),
            file("url_normalize/normalize_url.py"),
        ];
        let paths = candidate_paths(false, &rows, "normalize url", None);
        assert_eq!(paths[0], "url_normalize/normalize_url.py");
        assert_eq!(paths[1], "url_normalize/normalize.py");
    }
    #[test]
    fn bounds_probes_and_is_order_independent() {
        let mut entries = (0..20)
            .map(|i| file(&format!("plant_{i}.py")))
            .collect::<Vec<_>>();
        let first = candidate_paths(false, &entries, "plant", None);
        assert_eq!(first.len(), 8);
        entries.reverse();
        assert_eq!(candidate_paths(false, &entries, "plant", None), first);
    }
}

#[cfg(test)]
mod rejection_tests {
    use super::*;
    fn blob(path: &str, mode: &str, size: u64) -> TreeEntry {
        (path.into(), "blob".into(), mode.into(), size)
    }
    #[test]
    fn distinguishes_incomplete_inventory_from_a_complete_empty_tree() {
        let (_, truncated) = candidate_paths_with_rejections(true, &[], "plant", None);
        assert_eq!(truncated.get("tree_truncated"), Some(&1));
        let (_, complete) = candidate_paths_with_rejections(false, &[], "plant", None);
        assert!(complete.is_empty());
        let (_, oversized) = candidate_paths_with_rejections(
            false,
            &vec![blob("a.py", "100644", 20); 257],
            "plant",
            None,
        );
        assert_eq!(oversized.get("tree_entry_limit"), Some(&1));
    }
    #[test]
    fn records_unsafe_and_nonruntime_python_paths_without_admitting_them() {
        let rows = vec![
            blob("garden/prune.py", "100644", 20),
            blob("../escape.py", "100644", 20),
            blob("garden/link.py", "120000", 20),
            blob("garden/huge.py", "100644", 131073),
            blob("tests/test_prune.py", "100644", 20),
            blob("README.md", "100644", 20),
        ];
        let (paths, counts) = candidate_paths_with_rejections(false, &rows, "prune", None);
        assert_eq!(paths, vec!["garden/prune.py"]);
        assert_eq!(counts.get("unsafe_entry_path"), Some(&1));
        assert_eq!(counts.get("nonregular_blob"), Some(&1));
        assert_eq!(counts.get("source_size"), Some(&1));
        assert_eq!(counts.get("nonruntime_path"), Some(&1));
        assert_eq!(counts.get("non_python_path"), Some(&1));
    }
}

#[cfg(test)]
mod tree_license_tests {
    use super::*;

    fn entry(path: &str, kind: &str, mode: &str, size: u64) -> TreeEntry {
        (path.into(), kind.into(), mode.into(), size)
    }

    #[test]
    fn root_license_requires_bounded_complete_inventory_and_regular_blob() {
        let good = entry("LICENSE.md", "blob", "100644", 131072);
        assert!(tree_root_license_present(
            false,
            std::slice::from_ref(&good)
        ));
        assert!(tree_root_license_present(
            false,
            &[entry("COPYING", "blob", "100755", 1)]
        ));
        assert!(!tree_root_license_present(
            true,
            std::slice::from_ref(&good)
        ));
        assert!(!tree_root_license_present(false, &vec![good; 257]));
        for invalid in [
            entry("docs/LICENSE", "blob", "100644", 32),
            entry("LICENSE", "blob", "120000", 32),
            entry("LICENSE", "tree", "040000", 32),
            entry("LICENSE", "blob", "100644", 0),
            entry("LICENSE", "blob", "100644", 131073),
            entry("LICENSE-other", "blob", "100644", 32),
        ] {
            assert!(!tree_root_license_present(false, &[invalid]));
        }
    }
}
