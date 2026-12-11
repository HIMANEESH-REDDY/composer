use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use thiserror::Error;

use crate::{
    RepositoryGraph,
    model::{
        ImportDependency, ImportResolution, Symbol, SymbolKind, SymbolReference, SymbolResolution,
    },
};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FeatureCandidate {
    pub symbol_id: String,
    pub name: String,
    pub kind: SymbolKind,
    pub file_path: std::path::PathBuf,
    /// Lexical relevance score from 0 to 100. This is a ranking hint, not proof.
    pub score: u8,
    pub matched_terms: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FeatureBoundary {
    pub capability_id: String,
    pub description: String,
    pub boundary_strategy: String,
    pub seed_symbol_ids: Vec<String>,
    pub included_files: Vec<std::path::PathBuf>,
    pub included_symbol_ids: Vec<String>,
    pub unresolved_imports: Vec<ImportDependency>,
    pub unfollowed_symbol_references: Vec<SymbolReference>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum BoundaryError {
    #[error("capability id must use lowercase kebab-case")]
    InvalidCapabilityId,
    #[error("at least one seed symbol is required")]
    NoSeedSymbols,
    #[error("seed symbol '{0}' does not exist in the repository graph")]
    UnknownSeedSymbol(String),
}

pub fn recommend_feature_seeds(
    graph: &RepositoryGraph,
    capability_id: &str,
    description: &str,
    limit: usize,
) -> Vec<FeatureCandidate> {
    let (positive, excluded) = capability_scope(description);
    let terms = capability_terms(capability_id, &positive);
    let seeks_tests = terms.iter().any(|term| {
        matches!(
            term.as_str(),
            "test"
                | "tests"
                | "testing"
                | "fixtures"
                | "bench"
                | "benchmark"
                | "benchmarks"
                | "conformance"
        )
    });
    if terms.is_empty() || limit == 0 {
        return Vec::new();
    }

    let candidates = graph
        .symbols
        .iter()
        .filter(|symbol| !excluded_source_path(symbol, &excluded))
        .filter(|symbol| seeks_tests || !is_test_source(&symbol.file_path))
        .filter_map(|symbol| score_symbol(symbol, &terms))
        .filter(|candidate| candidate.score > 0)
        .collect::<Vec<_>>();

    let mut candidates = candidates;
    candidates.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.file_path.cmp(&right.file_path))
            .then_with(|| left.name.cmp(&right.name))
    });
    candidates.truncate(limit);
    candidates
}

pub fn analyze_feature_boundary(
    graph: &RepositoryGraph,
    capability_id: &str,
    description: &str,
    seed_symbol_ids: &[String],
) -> Result<FeatureBoundary, BoundaryError> {
    if !is_valid_capability_id(capability_id) {
        return Err(BoundaryError::InvalidCapabilityId);
    }
    if seed_symbol_ids.is_empty() {
        return Err(BoundaryError::NoSeedSymbols);
    }

    let symbols_by_id: HashMap<&str, &Symbol> = graph
        .symbols
        .iter()
        .map(|symbol| (symbol.id.as_str(), symbol))
        .collect();

    for seed in seed_symbol_ids {
        if !symbols_by_id.contains_key(seed.as_str()) {
            return Err(BoundaryError::UnknownSeedSymbol(seed.clone()));
        }
    }

    // Build adjacency indexes once, rather than rescanning every graph edge
    // for each file reached by the feature closure.
    let known_files: HashSet<&std::path::Path> =
        graph.files.iter().map(|file| file.path.as_path()).collect();
    let mut imports_by_file: HashMap<&std::path::Path, Vec<&ImportDependency>> = HashMap::new();
    for import in &graph.imports {
        imports_by_file
            .entry(import.source_file.as_path())
            .or_default()
            .push(import);
    }
    let mut references_by_file: HashMap<&std::path::Path, Vec<&SymbolReference>> = HashMap::new();
    for reference in &graph.references {
        references_by_file
            .entry(reference.source_file.as_path())
            .or_default()
            .push(reference);
    }

    let mut included_files = BTreeSet::new();
    let mut included_symbols = BTreeSet::new();
    let mut pending_files = VecDeque::new();

    for seed in seed_symbol_ids {
        let symbol = symbols_by_id[seed.as_str()];
        included_symbols.insert(seed.clone());
        if included_files.insert(symbol.file_path.clone()) {
            pending_files.push_back(symbol.file_path.clone());
        }
    }

    let mut unresolved_imports = Vec::new();
    let mut unfollowed_references = Vec::new();
    let mut handled_files = BTreeSet::new();
    let mut incomplete_local_edges = 0;

    while let Some(file_path) = pending_files.pop_front() {
        if !handled_files.insert(file_path.clone()) {
            continue;
        }

        // Python imports execute package initializers. Include their source
        // and transitive imports, rather than silently changing package behavior.
        if file_path.extension().is_some_and(|e| e == "py") {
            let mut parent = file_path.parent();
            while let Some(dir) = parent {
                if dir.as_os_str().is_empty() {
                    break;
                }
                let init = dir.join("__init__.py");
                if known_files.contains(init.as_path()) && included_files.insert(init.clone()) {
                    pending_files.push_back(init);
                }
                parent = dir.parent();
            }
        }
        for &import in imports_by_file
            .get(file_path.as_path())
            .into_iter()
            .flatten()
        {
            match import.resolution {
                ImportResolution::Local => {
                    let targets = if import.resolved_files.is_empty() {
                        import.resolved_file.iter().cloned().collect::<Vec<_>>()
                    } else {
                        import.resolved_files.clone()
                    };
                    if targets.is_empty()
                        || targets
                            .iter()
                            .any(|target| !known_files.contains(target.as_path()))
                    {
                        // Do not advertise incomplete graph edges as resolved.
                        let mut unresolved = import.clone();
                        unresolved.resolution = ImportResolution::UnresolvedOrExternal;
                        unresolved.resolved_file = None;
                        unresolved.resolved_files.clear();
                        unresolved_imports.push(unresolved);
                        incomplete_local_edges += 1;
                    }
                    for target in targets {
                        if known_files.contains(target.as_path())
                            && included_files.insert(target.clone())
                        {
                            pending_files.push_back(target);
                        }
                    }
                }
                ImportResolution::UnresolvedOrExternal | ImportResolution::Ambiguous => {
                    unresolved_imports.push(import.clone());
                }
            }
        }
    }

    // Finish the import closure before classifying references: transitive
    // imports discovered later must not depend on traversal order.
    for file_path in &included_files {
        // Call references are followed only when their target file is already
        // connected by a resolved import (or is this same file). Repository-wide
        // name matching alone is not sufficient evidence to pull in another file.
        for &reference in references_by_file
            .get(file_path.as_path())
            .into_iter()
            .flatten()
        {
            match reference.resolution {
                SymbolResolution::ScopedNameMatch
                | SymbolResolution::SameFileNameMatch
                | SymbolResolution::UniqueNameMatch => {
                    if let Some(target_id) = &reference.resolved_symbol_id {
                        if let Some(target_symbol) = symbols_by_id.get(target_id.as_str()) {
                            if included_files.contains(&target_symbol.file_path) {
                                included_symbols.insert(target_id.clone());
                            } else {
                                unfollowed_references.push(reference.clone());
                            }
                        } else {
                            unfollowed_references.push(reference.clone());
                        }
                    } else {
                        unfollowed_references.push(reference.clone());
                    }
                }
                SymbolResolution::AmbiguousNameMatch | SymbolResolution::Unresolved => {
                    unfollowed_references.push(reference.clone());
                }
            }
        }
    }

    for symbol in &graph.symbols {
        if included_files.contains(&symbol.file_path) {
            included_symbols.insert(symbol.id.clone());
        }
    }

    let mut warnings = vec![
        "The boundary is a conservative static approximation; dynamic imports, reflection, macros, dependency injection, and runtime registration can add hidden dependencies.".to_owned(),
        "Call references are linked by unique symbol-name matches only and followed across files only when a resolved import already connects the target file; this is not compiler-verified.".to_owned(),
        "Whole source files are included. Unrelated declarations in the same file may be included to preserve local context.".to_owned(),
    ];

    if graph.summary.inventory_truncated || graph.summary.files_skipped > 0 {
        warnings.push(format!(
            "Repository analysis is incomplete (truncated={}, skipped files={}); absence of a dependency is not evidence that it does not exist.",
            graph.summary.inventory_truncated, graph.summary.files_skipped
        ));
    }
    let syntax_errors = graph
        .files
        .iter()
        .filter(|file| included_files.contains(&file.path) && file.has_syntax_errors)
        .count();
    if syntax_errors > 0 {
        warnings.push(format!(
            "{syntax_errors} included file(s) have parser errors; dependency coverage is incomplete."
        ));
    }
    if incomplete_local_edges > 0 {
        warnings.push(format!(
            "{incomplete_local_edges} local import edge(s) lacked analyzed targets; recorded as unresolved."
        ));
    }
    if included_files
        .iter()
        .any(|file| !known_files.contains(file.as_path()))
    {
        warnings.push("A seed symbol points to a file absent from the analyzed inventory.".into());
    }

    if !unresolved_imports.is_empty() {
        warnings.push(format!(
            "{} import(s) remain unresolved or ambiguous; inspect them before treating the capsule as independently portable.",
            unresolved_imports.len()
        ));
    }
    if !unfollowed_references.is_empty() {
        warnings.push(format!(
            "{} call reference(s) were not followed into the capsule boundary; this includes unresolved/ambiguous matches and unique name matches without a connecting import edge.",
            unfollowed_references.len()
        ));
    }

    Ok(FeatureBoundary {
        capability_id: capability_id.to_owned(),
        description: description.to_owned(),
        boundary_strategy: "conservative_file_dependency_closure".to_owned(),
        seed_symbol_ids: seed_symbol_ids.to_vec(),
        included_files: included_files.into_iter().collect(),
        included_symbol_ids: included_symbols.into_iter().collect(),
        unresolved_imports,
        unfollowed_symbol_references: unfollowed_references,
        warnings,
    })
}

fn score_symbol(symbol: &Symbol, terms: &[String]) -> Option<FeatureCandidate> {
    let mut searchable = format!(
        "{} {} {}",
        symbol.name,
        symbol.file_path.to_string_lossy(),
        symbol.kind_name()
    );
    searchable = split_identifier_words(&searchable).join(" ");
    let searchable_terms: BTreeSet<String> = searchable
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();

    let matched_terms: Vec<String> = terms
        .iter()
        .filter(|term| searchable_terms.contains(term.as_str()))
        .cloned()
        .collect();

    if matched_terms.is_empty() {
        return None;
    }

    let score = ((matched_terms.len() as f32 / terms.len() as f32) * 100.0)
        .round()
        .clamp(1.0, 100.0) as u8;

    Some(FeatureCandidate {
        symbol_id: symbol.id.clone(),
        name: symbol.name.clone(),
        kind: symbol.kind,
        file_path: symbol.file_path.clone(),
        score,
        matched_terms,
    })
}

impl Symbol {
    fn kind_name(&self) -> &'static str {
        match self.kind {
            SymbolKind::Function => "function",
            SymbolKind::Method => "method",
            SymbolKind::Class => "class",
            SymbolKind::Struct => "struct",
            SymbolKind::Enum => "enum",
            SymbolKind::Trait => "trait",
            SymbolKind::Interface => "interface",
            SymbolKind::TypeAlias => "type",
            SymbolKind::Module => "module",
            SymbolKind::Constant => "constant",
            SymbolKind::Variable => "variable",
            SymbolKind::Macro => "macro",
        }
    }
}

fn capability_scope(description: &str) -> (String, Vec<Vec<String>>) {
    // Only interpret explicit, sentence-level exclusion lists. Do not guess
    // at the meaning of arbitrary negation embedded in a capability.
    let mut positive = Vec::new();
    let mut excluded = Vec::new();
    for clause in description.split(['.', ';', '!', '?']) {
        let clause = clause.trim();
        let lower = clause.to_ascii_lowercase();
        if let Some(scopes) = lower.strip_prefix("exclude ") {
            for scope in scopes.replace(" and ", ",").split(',') {
                let words = split_identifier_words(scope);
                if !words.is_empty() {
                    excluded.push(words);
                }
            }
        } else {
            positive.push(clause);
        }
    }
    (positive.join(" "), excluded)
}

// Test sources are legitimate when requested, but are not implementation seeds.
fn is_test_source(path: &std::path::Path) -> bool {
    let in_test_dir = path.parent().is_some_and(|parent| {
        parent.components().any(|part| {
            split_identifier_words(&part.as_os_str().to_string_lossy())
                .iter()
                .any(|word| {
                    matches!(
                        word.to_ascii_lowercase().as_str(),
                        "test"
                            | "tests"
                            | "spec"
                            | "specs"
                            | "fixtures"
                            | "bench"
                            | "benches"
                            | "benchmark"
                            | "benchmarks"
                            | "conformance"
                    )
                })
        })
    });
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    in_test_dir
        || stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with(".test")
        || stem.ends_with(".spec")
        || stem == "conftest"
}

fn excluded_source_path(symbol: &Symbol, excluded: &[Vec<String>]) -> bool {
    if excluded.is_empty() {
        return false;
    }
    let path = split_identifier_words(&symbol.file_path.to_string_lossy())
        .into_iter()
        .map(|word| word.to_ascii_lowercase())
        .collect::<Vec<_>>();
    excluded.iter().any(|scope| {
        path.windows(scope.len())
            .any(|part| part == scope.as_slice())
    })
}

fn capability_terms(capability_id: &str, description: &str) -> Vec<String> {
    let mut terms = BTreeSet::new();
    for word in split_identifier_words(&format!("{capability_id} {description}")) {
        let word = word.to_ascii_lowercase();
        if word.len() >= 3 && !is_stop_word(&word) {
            terms.insert(word);
        }
    }
    terms.into_iter().collect()
}

fn split_identifier_words(value: &str) -> Vec<String> {
    let mut normalized = String::with_capacity(value.len() + 8);
    let mut previous_is_lower_or_digit = false;

    for character in value.chars() {
        if character.is_ascii_uppercase() && previous_is_lower_or_digit {
            normalized.push(' ');
        }

        if character.is_ascii_alphanumeric() {
            normalized.push(character);
            previous_is_lower_or_digit =
                character.is_ascii_lowercase() || character.is_ascii_digit();
        } else {
            normalized.push(' ');
            previous_is_lower_or_digit = false;
        }
    }

    normalized.split_whitespace().map(str::to_owned).collect()
}

fn is_stop_word(value: &str) -> bool {
    matches!(
        value,
        "the"
            | "and"
            | "for"
            | "with"
            | "from"
            | "that"
            | "this"
            | "into"
            | "using"
            | "system"
            | "support"
            | "manage"
            | "management"
            | "feature"
            | "application"
            | "project"
    )
}

fn is_valid_capability_id(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
        && value.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::model::{
        AnalysisSummary, AnalyzedFile, ImportDependency, ImportResolution, RepositoryGraph, Symbol,
        SymbolKind, SymbolReference, SymbolResolution,
    };

    use super::*;

    fn graph() -> RepositoryGraph {
        let authentication = Symbol {
            id: "sym-auth".to_owned(),
            name: "authenticate_user".to_owned(),
            kind: SymbolKind::Function,
            file_path: PathBuf::from("src/auth.rs"),
            start_byte: 0,
            end_byte: 50,
            start_line: 1,
            end_line: 4,
            parent_symbol_id: None,
        };
        let verify = Symbol {
            id: "sym-verify".to_owned(),
            name: "verify_token".to_owned(),
            kind: SymbolKind::Function,
            file_path: PathBuf::from("src/token.rs"),
            start_byte: 0,
            end_byte: 30,
            start_line: 1,
            end_line: 3,
            parent_symbol_id: None,
        };
        let unrelated = Symbol {
            id: "sym-unrelated".to_owned(),
            name: "audit_log".to_owned(),
            kind: SymbolKind::Function,
            file_path: PathBuf::from("src/audit.rs"),
            start_byte: 0,
            end_byte: 20,
            start_line: 1,
            end_line: 2,
            parent_symbol_id: None,
        };

        RepositoryGraph {
            schema_version: 1,
            repository_root: PathBuf::from("."),
            files: vec![
                AnalyzedFile {
                    path: PathBuf::from("src/auth.rs"),
                    language: crate::SourceLanguage::Rust,
                    size_bytes: 100,
                    line_count: 10,
                    has_syntax_errors: false,
                    syntax_error_count: 0,
                },
                AnalyzedFile {
                    path: PathBuf::from("src/token.rs"),
                    language: crate::SourceLanguage::Rust,
                    size_bytes: 80,
                    line_count: 8,
                    has_syntax_errors: false,
                    syntax_error_count: 0,
                },
                AnalyzedFile {
                    path: PathBuf::from("src/audit.rs"),
                    language: crate::SourceLanguage::Rust,
                    size_bytes: 40,
                    line_count: 4,
                    has_syntax_errors: false,
                    syntax_error_count: 0,
                },
            ],
            symbols: vec![authentication, verify, unrelated],
            imports: vec![ImportDependency {
                source_file: PathBuf::from("src/auth.rs"),
                target: "crate::token".to_owned(),
                kind: "use_declaration".to_owned(),
                line: 1,
                resolution: ImportResolution::Local,
                resolved_file: Some(PathBuf::from("src/token.rs")),
                resolved_files: vec![PathBuf::from("src/token.rs")],
            }],
            references: vec![
                SymbolReference {
                    source_file: PathBuf::from("src/auth.rs"),
                    from_symbol_id: Some("sym-auth".to_owned()),
                    target_name: "verify_token".to_owned(),
                    line: 3,
                    resolved_symbol_id: Some("sym-verify".to_owned()),
                    resolution: SymbolResolution::UniqueNameMatch,
                },
                SymbolReference {
                    source_file: PathBuf::from("src/auth.rs"),
                    from_symbol_id: Some("sym-auth".to_owned()),
                    target_name: "audit_log".to_owned(),
                    line: 4,
                    resolved_symbol_id: Some("sym-unrelated".to_owned()),
                    resolution: SymbolResolution::UniqueNameMatch,
                },
            ],
            summary: AnalysisSummary::default(),
        }
    }

    #[test]
    fn recommends_symbols_using_identifier_terms() {
        let candidates = recommend_feature_seeds(&graph(), "authentication", "user login", 5);

        assert_eq!(candidates[0].symbol_id, "sym-auth");
        assert!(candidates[0].score > 0);
    }

    #[test]
    fn boundary_includes_transitive_import_and_call_dependencies() {
        let boundary = analyze_feature_boundary(
            &graph(),
            "authentication",
            "Authenticate a user",
            &["sym-auth".to_owned()],
        )
        .unwrap();

        assert_eq!(boundary.included_files.len(), 2);
        assert!(
            boundary
                .included_files
                .contains(&PathBuf::from("src/token.rs"))
        );
        assert_eq!(boundary.included_symbol_ids.len(), 2);
        assert!(
            !boundary
                .included_files
                .contains(&PathBuf::from("src/audit.rs"))
        );
        assert_eq!(boundary.unfollowed_symbol_references.len(), 1);
        assert_eq!(
            boundary.unfollowed_symbol_references[0].target_name,
            "audit_log"
        );
    }

    #[test]
    fn classifies_calls_after_transitive_import_closure() {
        let mut input = graph();
        input.imports.push(ImportDependency {
            source_file: PathBuf::from("src/token.rs"),
            target: "crate::audit".into(),
            kind: "use_declaration".into(),
            line: 1,
            resolution: ImportResolution::Local,
            resolved_file: Some(PathBuf::from("src/audit.rs")),
            resolved_files: vec![PathBuf::from("src/audit.rs")],
        });
        let boundary =
            analyze_feature_boundary(&input, "authentication", "auth", &["sym-auth".into()])
                .unwrap();
        assert_eq!(boundary.included_files.len(), 3);
        assert!(boundary.unfollowed_symbol_references.is_empty());
    }

    #[test]
    fn missing_local_targets_are_unresolved_not_included() {
        let mut input = graph();
        let missing = PathBuf::from("src/missing.rs");
        input.imports[0].resolved_files.push(missing.clone());
        let result =
            analyze_feature_boundary(&input, "authentication", "auth", &["sym-auth".into()])
                .unwrap();
        assert!(!result.included_files.contains(&missing));
        assert!(
            result
                .included_files
                .contains(&PathBuf::from("src/token.rs"))
        );
        assert_eq!(result.unresolved_imports.len(), 1);
        assert_eq!(
            result.unresolved_imports[0].resolution,
            ImportResolution::UnresolvedOrExternal
        );
    }

    #[test]
    fn incomplete_inventory_and_parser_errors_are_visible() {
        let mut input = graph();
        input.summary.inventory_truncated = true;
        input.summary.files_skipped = 1;
        input.files[0].has_syntax_errors = true;
        let result =
            analyze_feature_boundary(&input, "authentication", "auth", &["sym-auth".into()])
                .unwrap();
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("analysis is incomplete"))
        );
        assert!(result.warnings.iter().any(|w| w.contains("parser errors")));
    }

    #[test]
    fn cyclic_import_closure_terminates_without_duplicates() {
        let mut input = graph();
        input.imports.push(ImportDependency {
            source_file: PathBuf::from("src/token.rs"),
            target: "crate::auth".into(),
            kind: "use_declaration".into(),
            line: 1,
            resolution: ImportResolution::Local,
            resolved_file: Some(PathBuf::from("src/auth.rs")),
            resolved_files: vec![PathBuf::from("src/auth.rs")],
        });
        let result =
            analyze_feature_boundary(&input, "authentication", "auth", &["sym-auth".into()])
                .unwrap();
        assert_eq!(result.included_files.len(), 2);
        assert_eq!(result.included_symbol_ids.len(), 2);
        assert!(result.unresolved_imports.is_empty());
    }

    #[test]
    fn rejects_unknown_seed_ids() {
        let result = analyze_feature_boundary(
            &graph(),
            "authentication",
            "Authenticate a user",
            &["missing".to_owned()],
        );

        assert!(matches!(
            result,
            Err(BoundaryError::UnknownSeedSymbol(id)) if id == "missing"
        ));
    }

    #[test]
    fn rejects_empty_seeds() {
        let result = analyze_feature_boundary(&graph(), "authentication", "Authenticate", &[]);
        assert!(matches!(result, Err(BoundaryError::NoSeedSymbols)));
    }
}
