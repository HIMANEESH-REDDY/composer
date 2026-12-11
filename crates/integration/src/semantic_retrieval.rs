//! Offline embedding ranking. Candidate identities and permission remain Rust-owned.
//! The encoder receives only the explicit query and bounded reviewed API descriptions.
use crate::{
    UpstreamRecoveryCandidate, VerifiedRustError,
    api_signature::parse_rule,
    contract_driven::ReviewedApiInventory,
    external_discovery::{bounded_command_with_timeout, registry_source_roots},
};
use serde::Serialize;
use std::{collections::BTreeSet, fs, path::Path, process::Command};

#[derive(Debug, Serialize)]
pub struct SemanticRank {
    pub package: String,
    pub symbol: String,
    pub score: f64,
    pub embedding_score: f64,
    pub reranker_logit: Option<f64>,
    pub source_context: bool,
}

const ENCODER: &str = include_str!("semantic_encoder.py");
const PAIR_RERANKER: &str = concat!(
    include_str!("semantic_memory.py"),
    "\n",
    include_str!("semantic_pair_reranker.py")
);
const NIGHTJAR: &str = concat!(
    include_str!("semantic_memory.py"),
    "\n",
    include_str!("semantic_nightjar.py")
);

fn pinned_nightjar_requested(model: &Path) -> bool {
    model.is_absolute()
        && model.is_file()
        && model.file_name().and_then(|name| name.to_str()) == Some("model_quantized.onnx")
        && model
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            == Some("onnx")
}

fn lexical_terms(text: &str) -> BTreeSet<String> {
    const STOPWORDS: &[&str] = &[
        "a",
        "an",
        "the",
        "and",
        "or",
        "but",
        "for",
        "to",
        "of",
        "in",
        "on",
        "with",
        "by",
        "from",
        "as",
        "at",
        "is",
        "are",
        "be",
        "this",
        "that",
        "it",
        "its",
        "while",
        "not",
        "without",
        "rather",
        "instead",
        "compute",
        "calculate",
        "return",
        "compare",
        "check",
        "decide",
        "score",
        "function",
        "algorithm",
        "using",
        "used",
        "based",
        "whose",
    ];
    let insert = |value: &str, terms: &mut BTreeSet<String>| {
        if value.len() > 1 && !STOPWORDS.contains(&value) {
            terms.insert(value.to_owned());
        }
    };
    let mut terms = BTreeSet::new();
    let mut token = String::new();
    let flush = |token: &mut String, terms: &mut BTreeSet<String>| {
        if token.is_empty() {
            return;
        }
        insert(token, terms);
        let mut segment = String::new();
        let mut digits = None;
        for ch in token.chars() {
            let current = ch.is_ascii_digit();
            if digits.is_some_and(|previous| previous != current) {
                insert(&segment, terms);
                segment.clear();
            }
            digits = Some(current);
            segment.push(ch);
        }
        insert(&segment, terms);
        token.clear();
    };
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            token.push(ch.to_ascii_lowercase());
        } else {
            flush(&mut token, &mut terms);
        }
    }
    flush(&mut token, &mut terms);
    terms
}

// Normalize a small, domain-level vocabulary for contiguous text units.
// This is not a library/symbol alias table. Only explicit n-gram terms or
// descriptions of adjacent character/letter/token units count as evidence.
fn text_ngram_orders(text: &str) -> BTreeSet<u8> {
    let words = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    let mut orders = BTreeSet::new();
    for word in &words {
        match word.as_str() {
            "unigram" | "unigrams" => {
                orders.insert(1);
            }
            "bigram" | "bigrams" => {
                orders.insert(2);
            }
            "trigram" | "trigrams" => {
                orders.insert(3);
            }
            _ => {}
        }
    }
    let unit = |w: &str| {
        matches!(
            w,
            "character"
                | "characters"
                | "letter"
                | "letters"
                | "token"
                | "tokens"
                | "word"
                | "words"
        )
    };
    let adjacency = |w: &str| {
        matches!(
            w,
            "adjacent" | "neighboring" | "neighbouring" | "consecutive" | "contiguous"
        )
    };
    let pair = |w: &str| matches!(w, "pair" | "pairs" | "two" | "2");
    let triple = |w: &str| matches!(w, "triple" | "triples" | "three" | "3");
    for window in words.windows(3) {
        if adjacency(&window[0]) && unit(&window[1]) {
            if pair(&window[2]) {
                orders.insert(2);
            }
            if triple(&window[2]) {
                orders.insert(3);
            }
        }
        if adjacency(&window[0]) && unit(&window[2]) {
            if pair(&window[1]) {
                orders.insert(2);
            }
            if triple(&window[1]) {
                orders.insert(3);
            }
        }
    }
    orders
}

/// A conservative tie-break for an explicit, uniquely supported text-unit
/// concept. Do not boost ambiguous concepts or contrast clauses. The existing
/// type filter and independent verifier still control execution acceptance.
fn unique_ngram_evidence(query: &str, documents: &[String]) -> Vec<f64> {
    let (positive, negative) = contrast_parts(query);
    let lower = format!(" {} ", query.to_ascii_lowercase());
    let wanted = text_ngram_orders(positive);
    let mut result = vec![0.0; documents.len()];
    if wanted.len() != 1
        || !negative.is_empty()
        || [
            " rather than ",
            " instead of ",
            " without ",
            " not ",
            " no ",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
        || query.contains(['"', '\'', '`'])
    {
        return result;
    }
    let matches = documents
        .iter()
        .enumerate()
        .filter(|(_, doc)| !text_ngram_orders(doc).is_disjoint(&wanted))
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    if let [index] = matches.as_slice()
        && text_ngram_orders(&documents[*index]) == wanted
    {
        result[*index] = 0.15;
    }
    result
}
/// Compare only evidence that distinguishes otherwise type-compatible siblings.
/// Inflection normalization is generic and no package, symbol or query label is
/// used. Missing terms are not negative evidence; shared terms add no score.
fn sibling_evidence_scores(query: &str, documents: &[String]) -> Vec<f64> {
    fn terms(text: &str) -> BTreeSet<String> {
        let words = text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_ascii_lowercase)
            .collect::<Vec<_>>();
        let mut terms = lexical_terms(text);
        // "After the first" refers to a subsequent position, not the initial one.
        let after_initial = words.windows(2).any(|w| w == ["after", "first"])
            || words.windows(3).any(|w| w == ["after", "the", "first"]);
        if after_initial {
            terms.remove("first");
            terms.remove("after");
            terms.insert("subsequent".into());
        }
        terms
            .into_iter()
            .map(|term| {
                // General positional and comparative language, never API names.
                let canonical = match term.as_str() {
                    "start" | "starting" | "begin" | "beginning" | "initial" | "first"
                    | "leading" | "prefix" => "initial",
                    "continue" | "continuation" | "subsequent" | "remaining" | "tail"
                    | "suffix" => "subsequent",
                    "boost" | "bonus" | "increase" | "increment" | "raise" => "increase",
                    _ => &term,
                };
                if canonical.len() >= 5 && canonical.ends_with('s') && !canonical.ends_with("ss") {
                    canonical[..canonical.len() - 1].to_owned()
                } else {
                    canonical.to_owned()
                }
            })
            .collect()
    }
    let (positive, negative) = contrast_parts(query);
    let positive = terms(positive);
    let negative = terms(negative);
    let documents = documents.iter().map(|d| terms(d)).collect::<Vec<_>>();
    let mut scores = vec![0.0_f64; documents.len()];
    if documents.len() < 2 {
        return scores;
    }
    for (query_terms, sign) in [(&positive, 1.0), (&negative, -1.0)] {
        for term in query_terms {
            let hits = documents.iter().filter(|d| d.contains(term)).count();
            if hits == 0 || hits == documents.len() {
                continue;
            }
            let weight = 0.12 / hits as f64;
            for (score, doc) in scores.iter_mut().zip(&documents) {
                if doc.contains(term) {
                    *score += sign * weight;
                }
            }
        }
    }
    scores.iter_mut().for_each(|s| *s = s.clamp(-0.3, 0.3));
    scores
}

/// Explicit, unique concept evidence takes precedence over weaker generic
/// helper-token overlap. Preserve the established concept-only scoring path.
fn select_sibling_adjustments(concept: &[f64], lexical: &[f64]) -> Vec<f64> {
    if concept.iter().any(|score| *score > 0.0) {
        concept.to_vec()
    } else {
        lexical.to_vec()
    }
}

/// Recognize query expansions of source-documented abbreviations. Only
/// uppercase runs in candidate evidence are eligible; ambiguous expansions
/// or negated/quoted queries receive no extra score.
fn unique_abbreviation_evidence(query: &str, documents: &[String]) -> Vec<f64> {
    let mut result = vec![0.0; documents.len()];
    let lower = format!(" {} ", query.to_ascii_lowercase());
    if query.contains(['"', '\'', '`'])
        || [
            " not ",
            " without ",
            " rather than ",
            " instead of ",
            " no ",
        ]
        .iter()
        .any(|x| lower.contains(x))
    {
        return result;
    }
    let words = query
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let mut expansions = BTreeSet::new();
    for n in 3..=5 {
        for window in words.windows(n) {
            if window
                .iter()
                .all(|w| w.len() >= 3 && w.as_bytes()[0].is_ascii_alphabetic())
            {
                expansions.insert(
                    window
                        .iter()
                        .map(|w| (w.as_bytes()[0] as char).to_ascii_uppercase())
                        .collect::<String>(),
                );
            }
        }
    }
    let mut supported = BTreeSet::new();
    for (i, document) in documents.iter().enumerate() {
        let mut token = String::new();
        for ch in document.chars().chain(std::iter::once(' ')) {
            if ch.is_ascii_uppercase() {
                token.push(ch);
            } else {
                if expansions.contains(&token) {
                    supported.insert(i);
                }
                token.clear();
            }
        }
    }
    if supported.len() == 1 {
        result[*supported.iter().next().unwrap()] = 0.15;
    }
    result
}

fn contains_compound_conjunction(text: &str) -> bool {
    let mut token = String::new();
    for ch in text.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_alphanumeric() {
            token.push(ch.to_ascii_lowercase());
        } else if !token.is_empty() {
            if matches!(token.as_str(), "and" | "or" | "but") {
                return true;
            }
            token.clear();
        }
    }
    false
}

fn contrast_parts(query: &str) -> (&str, &str) {
    if query.contains(['"', '\'', '`']) {
        return (query, "");
    }
    let lower = query.to_ascii_lowercase();
    let mut found = Vec::new();
    for marker in [" rather than ", " instead of ", " without ", " not "] {
        found.extend(
            lower
                .match_indices(marker)
                .map(|(start, value)| (start, start + value.len())),
        );
    }
    if found.len() != 1 {
        return (query, "");
    }
    let (start, end) = found[0];
    let positive = query[..start].trim();
    let negative = query[end..].trim().trim_matches([' ', '.', '?', '!']);
    if lexical_terms(positive).len() < 2
        || lexical_terms(negative).is_empty()
        || contains_compound_conjunction(negative)
    {
        return (query, "");
    }
    (positive, negative)
}

fn lexical_specificity(
    query_terms: &BTreeSet<String>,
    documents: &[BTreeSet<String>],
    candidate: usize,
) -> f64 {
    if query_terms.is_empty() {
        return 0.0;
    }
    let count = documents.len() as f64;
    let mut total = 0.0;
    let mut matched = 0.0;
    for term in query_terms {
        let frequency = documents.iter().filter(|doc| doc.contains(term)).count() as f64;
        let weight = ((count + 1.0) / (frequency + 1.0)).ln() + 1.0;
        total += weight;
        if documents[candidate].contains(term) {
            matched += weight;
        }
    }
    if total == 0.0 { 0.0 } else { matched / total }
}

fn lexical_contrast_scores_from_terms(query: &str, evidence: &[BTreeSet<String>]) -> Vec<f64> {
    let (positive, negative) = contrast_parts(query);
    let positive = lexical_terms(positive);
    let negative = lexical_terms(negative);
    (0..evidence.len())
        .map(|candidate| {
            lexical_specificity(&positive, evidence, candidate)
                - lexical_specificity(&negative, evidence, candidate)
        })
        .collect()
}

fn lexical_contrast_scores(query: &str, documents: &[String]) -> Vec<f64> {
    let evidence = documents
        .iter()
        .map(|document| lexical_terms(document))
        .collect::<Vec<_>>();
    lexical_contrast_scores_from_terms(query, &evidence)
}

fn bounded_package_terms(root: &Path) -> BTreeSet<String> {
    use std::io::Read;

    const MAX_FILES: usize = 64;
    const MAX_DEPTH: usize = 6;
    const MAX_FILE_BYTES: usize = 64 * 1024;
    const MAX_TOTAL_BYTES: usize = 512 * 1024;
    const MAX_TERMS: usize = 8192;

    let Ok(root) = root.canonicalize() else {
        return BTreeSet::new();
    };
    let src = root.join("src");
    let Ok(meta) = fs::symlink_metadata(&src) else {
        return BTreeSet::new();
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return BTreeSet::new();
    }

    let mut stack = vec![(src, 0usize)];
    let mut files = 0usize;
    let mut bytes = 0usize;
    let mut terms = BTreeSet::new();
    while let Some((directory, depth)) = stack.pop() {
        if depth > MAX_DEPTH || files >= MAX_FILES || bytes >= MAX_TOTAL_BYTES {
            continue;
        }
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        let mut entries = entries.filter_map(Result::ok).collect::<Vec<_>>();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !file_type.is_file()
                || path.extension().and_then(|ext| ext.to_str()) != Some("rs")
                || files >= MAX_FILES
                || bytes >= MAX_TOTAL_BYTES
            {
                continue;
            }
            let Ok(canonical) = path.canonicalize() else {
                continue;
            };
            if !canonical.starts_with(&root) {
                continue;
            }
            let remaining = MAX_TOTAL_BYTES - bytes;
            let limit = MAX_FILE_BYTES.min(remaining);
            let Ok(file) = fs::File::open(&canonical) else {
                continue;
            };
            let mut buffer = Vec::with_capacity(limit);
            if file.take(limit as u64).read_to_end(&mut buffer).is_err() {
                continue;
            }
            files += 1;
            bytes += buffer.len();
            for term in lexical_terms(&String::from_utf8_lossy(&buffer)) {
                if terms.len() >= MAX_TERMS {
                    return terms;
                }
                terms.insert(term);
            }
        }
    }
    terms
}

pub(crate) struct RankingModel<'a> {
    pub model: &'a Path,
    pub reranker: Option<&'a Path>,
    pub source_context: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Scores {
    embedding: Vec<f64>,
    reranker: Option<Vec<f64>>,
}

struct PreparedRank {
    candidates: Vec<UpstreamRecoveryCandidate>,
    documents: Vec<String>,
    lexical_documents: Vec<String>,
    pair_documents: Vec<String>,
    sibling_documents: Vec<String>,
    candidate_roots: Vec<std::path::PathBuf>,
}

fn validate_complete_scores(
    scores: &Scores,
    count: usize,
    reranked: bool,
) -> Result<(), VerifiedRustError> {
    if scores.embedding.len() != count
        || scores
            .embedding
            .iter()
            .any(|s| !s.is_finite() || !(-1.001..=1.001).contains(s))
        || scores.reranker.is_some() != reranked
        || scores.reranker.as_ref().is_some_and(|v| {
            v.len() != count || v.iter().any(|s| !s.is_finite() || s.abs() > 100.0)
        })
    {
        return Err(VerifiedRustError::Unsafe(
            "incomplete or invalid semantic scores".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
fn rank(
    query: &str,
    signature: Option<&str>,
    kind: &str,
    ranking: RankingModel<'_>,
    registry: &Path,
    inventory: &ReviewedApiInventory,
    excluded: &[String],
) -> Result<(Vec<UpstreamRecoveryCandidate>, Vec<SemanticRank>), VerifiedRustError> {
    rank_filtered(
        (query, signature),
        kind,
        ranking,
        registry,
        inventory,
        excluded,
        |_| Ok(true),
    )
}

pub(crate) fn rank_filtered(
    request: (&str, Option<&str>),
    kind: &str,
    ranking: RankingModel<'_>,
    registry: &Path,
    inventory: &ReviewedApiInventory,
    excluded: &[String],
    mut admit: impl FnMut(&UpstreamRecoveryCandidate) -> Result<bool, VerifiedRustError>,
) -> Result<(Vec<UpstreamRecoveryCandidate>, Vec<SemanticRank>), VerifiedRustError> {
    let (query, signature) = request;
    let mut prepared = prepare_rank(
        query, signature, kind, &ranking, registry, inventory, excluded,
    )?;
    let keep = prepared
        .candidates
        .iter()
        .map(&mut admit)
        .collect::<Result<Vec<_>, _>>()?;
    fn retain<T>(items: &mut Vec<T>, keep: &[bool]) {
        if items.is_empty() {
            return;
        }
        let mut i = 0;
        items.retain(|_| {
            let yes = keep[i];
            i += 1;
            yes
        });
    }
    retain(&mut prepared.candidates, &keep);
    retain(&mut prepared.documents, &keep);
    retain(&mut prepared.lexical_documents, &keep);
    retain(&mut prepared.pair_documents, &keep);
    retain(&mut prepared.sibling_documents, &keep);
    retain(&mut prepared.candidate_roots, &keep);
    if prepared.candidates.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let scores = score_rank(query, &ranking, &prepared)?;
    finish_rank(query, kind, &ranking, prepared, scores)
}

fn prepare_rank(
    query: &str,
    signature: Option<&str>,
    kind: &str,
    ranking: &RankingModel<'_>,
    registry: &Path,
    inventory: &ReviewedApiInventory,
    excluded: &[String],
) -> Result<PreparedRank, VerifiedRustError> {
    let RankingModel {
        model,
        reranker,
        source_context,
    } = *ranking;
    if query.trim().is_empty() || query.chars().count() > 512 || query.chars().any(char::is_control)
    {
        return Err(VerifiedRustError::Unsafe("invalid semantic query".into()));
    }
    let nightjar = pinned_nightjar_requested(model);

    if !nightjar
        && (!model.is_absolute() || !model.is_dir() || !model.join("model.safetensors").is_file())
    {
        return Err(VerifiedRustError::Unsafe(
            "explicit absolute local safetensors directory or pinned NightJar INT8 ONNX file required"
                .into(),
        ));
    }
    if reranker
        .is_some_and(|p| !p.is_absolute() || !p.is_dir() || !p.join("model.safetensors").is_file())
    {
        return Err(VerifiedRustError::Unsafe(
            "explicit absolute local reranker safetensors directory required".into(),
        ));
    }
    let target = signature
        .map(|sig| parse_rule(&format!("candidate={sig}")))
        .transpose()?;
    let mut candidates = Vec::new();
    let mut documents = Vec::new();
    let mut lexical_documents = Vec::new();
    let mut pair_documents = Vec::new();
    let mut sibling_documents = Vec::new();
    let mut candidate_roots = Vec::new();
    for c in &inventory.approved_sources {
        let Ok(repo) = composer_repository::GitHubRepository::parse(&c.upstream_repository) else {
            continue;
        };
        if excluded.iter().any(|o| o.eq_ignore_ascii_case(&repo.owner)) {
            continue;
        }
        let key = format!("{}@{}", c.package, c.version_requirement);
        let Some(pin) = inventory.archive_sha256.get(&key) else {
            continue;
        };
        crate::registry_provenance::verify_archive(
            registry,
            &c.package,
            &c.version_requirement,
            pin,
        )?;
        let Some(roots) = registry_source_roots(registry, &c.package, &c.version_requirement)
        else {
            continue;
        };
        if roots.len() != 1 {
            continue;
        }
        let Some(api) =
            crate::api_discovery::semantic_public_api(&roots[0], kind, &c.public_symbol)
        else {
            continue;
        };
        // For generics and trait paths, type checking must be performed by
        // Rust, not by comparing unresolved type-variable spellings.
        if kind == "scalar"
            && !api
                .concrete_signature
                .as_ref()
                .zip(target.as_ref())
                .is_some_and(|((params, result), t)| params == &t.parameters && result == &t.result)
        {
            continue;
        }
        let mut doc = api.description;
        let mut context = api.implementation;
        let mut helper = String::new();
        // Preserve the existing root-scalar helper context when available.
        if kind == "scalar" && !c.public_symbol.contains("::") {
            let path = roots[0].join("src/lib.rs");
            let source = fs::read_to_string(path)?;
            if let Some((d, _, _)) =
                crate::api_discovery::semantic_scalar_document(&source, &c.public_symbol)
            {
                doc = d;
            }
            if nightjar {
                helper = crate::api_discovery::semantic_helper_evidence(&source, &c.public_symbol)
                    .unwrap_or_default();
            }
            if source_context
                && let Some(body) =
                    crate::api_discovery::semantic_implementation(&source, &c.public_symbol)
            {
                context = body;
            }
        }
        let desc = format!(
            "{}: {}",
            c.public_symbol.replace("::", " ").replace('_', " "),
            doc
        );
        // Keep a bounded static-evidence view for NightJar tie-breaking even
        // when the encoder itself is intentionally docs-only. This is derived
        // from the same archive-verified API and never executes upstream code.
        let lexical_document = format!(
            "{}\n{}",
            desc.chars().take(350).collect::<String>(),
            context.chars().take(800).collect::<String>()
        );
        let document = if source_context || kind != "scalar" {
            // Preserve code separately from prose so model token limits cannot
            // truncate all implementation evidence behind long documentation.
            format!(
                "{}\n{}",
                desc.chars().take(200).collect::<String>(),
                context.chars().take(800).collect::<String>()
            )
        } else {
            desc.chars().take(350).collect::<String>()
        };
        if nightjar && reranker.is_some() {
            // A learned second stage sees candidate-owned documentation,
            // not helper tokens or benchmark-specific term mappings.
            pair_documents.push(format!(
                "{}: {}",
                c.package,
                desc.chars().take(900).collect::<String>()
            ));
        }
        documents.push(document);
        sibling_documents.push(format!("{} {}", lexical_document, helper));
        lexical_documents.push(lexical_document);
        candidate_roots.push(roots[0].clone());
        candidates.push(c.clone());
    }
    Ok(PreparedRank {
        candidates,
        documents,
        lexical_documents,
        pair_documents,
        sibling_documents,
        candidate_roots,
    })
}

fn score_rank(
    query: &str,
    ranking: &RankingModel<'_>,
    prepared: &PreparedRank,
) -> Result<Scores, VerifiedRustError> {
    let RankingModel {
        model,
        reranker,
        source_context,
    } = *ranking;
    let nightjar = pinned_nightjar_requested(model);
    let documents = &prepared.documents;
    let pair_documents = &prepared.pair_documents;
    // NightJar's reviewed INT8 export is deliberately evaluated in small
    // batches. The final ordering is computed only after every candidate has
    // a score, so batching cannot silently truncate the reviewed pool.
    let batch_size = if nightjar { 8 } else { documents.len() };
    let mut scores = Scores {
        embedding: Vec::with_capacity(documents.len()),
        reranker: reranker.map(|_| Vec::with_capacity(documents.len())),
    };
    for batch in documents.chunks(batch_size) {
        let payload = serde_json::to_string(&(query, batch))?;
        if payload.encode_utf16().count() > 16000 {
            return Err(VerifiedRustError::Unsafe(
                "semantic payload too large".into(),
            ));
        }
        let mut command = Command::new("python");
        command
            .args(["-I", "-c", if nightjar { NIGHTJAR } else { ENCODER }])
            .arg(model)
            .arg(if nightjar {
                Path::new("")
            } else {
                reranker.unwrap_or_else(|| Path::new(""))
            })
            .arg(if source_context { "source" } else { "docs" })
            .arg(payload)
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("TOKENIZERS_PARALLELISM", "false")
            .env("OMP_NUM_THREADS", "2")
            .env("MKL_NUM_THREADS", "2");
        let raw = bounded_command_with_timeout(
            &mut command,
            "offline semantic encoder",
            std::time::Duration::from_secs(if reranker.is_some() { 180 } else { 120 }),
        )?;
        let part: Scores = serde_json::from_str(&raw)?;
        if part.embedding.len() != batch.len()
            || part
                .embedding
                .iter()
                .any(|s| !s.is_finite() || !(-1.001..=1.001).contains(s))
            || part.reranker.is_some() != (!nightjar && reranker.is_some())
            || part.reranker.as_ref().is_some_and(|v| {
                v.len() != batch.len() || v.iter().any(|s| !s.is_finite() || s.abs() > 100.0)
            })
        {
            return Err(VerifiedRustError::Unsafe(
                "invalid encoder or reranker scores".into(),
            ));
        }
        scores.embedding.extend(part.embedding);
        if let (Some(all), Some(current)) = (scores.reranker.as_mut(), part.reranker) {
            all.extend(current);
        }
    }
    if nightjar && let Some(reranker_path) = reranker {
        let mut pair_scores = Vec::with_capacity(documents.len());
        // Separate subprocesses: the INT8 session has already exited
        // before the cross-encoder is admitted. No overlapping model loads.
        for batch in pair_documents.chunks(8) {
            let payload = serde_json::to_string(&(query, batch))?;
            if payload.encode_utf16().count() > 16000 {
                return Err(VerifiedRustError::Unsafe(
                    "semantic pair payload too large".into(),
                ));
            }
            let mut command = Command::new("python");
            command
                .args(["-I", "-c", PAIR_RERANKER])
                .arg(reranker_path)
                .arg(payload)
                .env("HF_HUB_OFFLINE", "1")
                .env("TRANSFORMERS_OFFLINE", "1")
                .env("HF_HUB_DISABLE_TELEMETRY", "1")
                .env("TOKENIZERS_PARALLELISM", "false")
                .env("OMP_NUM_THREADS", "2")
                .env("MKL_NUM_THREADS", "2");
            let raw = bounded_command_with_timeout(
                &mut command,
                "offline semantic pair reranker",
                std::time::Duration::from_secs(180),
            )?;
            let part: Vec<f64> = serde_json::from_str(&raw)?;
            if part.len() != batch.len() || part.iter().any(|s| !s.is_finite() || s.abs() > 100.0) {
                return Err(VerifiedRustError::Unsafe(
                    "invalid semantic pair scores".into(),
                ));
            }
            pair_scores.extend(part);
        }
        scores.reranker = Some(pair_scores);
    }
    if scores.embedding.len() != documents.len()
        || scores
            .reranker
            .as_ref()
            .is_some_and(|values| values.len() != documents.len())
    {
        return Err(VerifiedRustError::Unsafe(
            "incomplete batched semantic scores".into(),
        ));
    }
    Ok(scores)
}

fn finish_rank(
    query: &str,
    kind: &str,
    ranking: &RankingModel<'_>,
    prepared: PreparedRank,
    scores: Scores,
) -> Result<(Vec<UpstreamRecoveryCandidate>, Vec<SemanticRank>), VerifiedRustError> {
    let PreparedRank {
        candidates,
        lexical_documents,
        sibling_documents,
        candidate_roots,
        ..
    } = prepared;
    let nightjar = pinned_nightjar_requested(ranking.model);
    let RankingModel {
        reranker,
        source_context,
        ..
    } = *ranking;
    if candidates.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    validate_complete_scores(&scores, candidates.len(), reranker.is_some())?;
    let cross_package = candidates
        .iter()
        .map(|candidate| candidate.package.as_str())
        .collect::<BTreeSet<_>>()
        .len()
        > 1;
    let static_rerank = nightjar && reranker.is_none() && kind == "scalar" && cross_package;
    // Same-package API descriptions often differ by a domain concept rather
    // than package-specific vocabulary. Keep this separate from the existing
    // cross-package contrast scorer; only archive-derived descriptions count.
    let concept_scores = if nightjar && reranker.is_none() && kind == "scalar" && !cross_package {
        unique_ngram_evidence(query, &lexical_documents)
    } else {
        vec![0.0; candidates.len()]
    };
    let sibling_scores = if nightjar && reranker.is_none() && kind == "scalar" && !cross_package {
        sibling_evidence_scores(query, &sibling_documents)
    } else {
        vec![0.0; candidates.len()]
    };
    let sibling_adjustments = if static_rerank {
        unique_abbreviation_evidence(query, &lexical_documents)
    } else {
        select_sibling_adjustments(&concept_scores, &sibling_scores)
    };
    let lexical_scores = if static_rerank {
        let local = lexical_contrast_scores(query, &lexical_documents);
        let spread = local
            .iter()
            .copied()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), score| {
                (low.min(score), high.max(score))
            });
        if spread.1 - spread.0 <= f64::EPSILON {
            let mut cache = std::collections::BTreeMap::new();
            let package_evidence = candidate_roots
                .iter()
                .map(|root| {
                    cache
                        .entry(root.clone())
                        .or_insert_with(|| bounded_package_terms(root))
                        .clone()
                })
                .collect::<Vec<_>>();
            lexical_contrast_scores_from_terms(query, &package_evidence)
        } else {
            local
        }
    } else {
        vec![0.0; candidates.len()]
    };
    let mut ordered: Vec<_> = candidates
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let embedding = scores.embedding[i];
            let logit = scores.reranker.as_ref().map(|v| v[i]);
            (
                c,
                logit.unwrap_or(embedding),
                embedding,
                logit,
                lexical_scores[i],
                sibling_adjustments[i],
            )
        })
        .collect();
    ordered.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then(b.2.total_cmp(&a.2))
            .then(a.0.package.cmp(&b.0.package))
            .then(a.0.public_symbol.cmp(&b.0.public_symbol))
    });
    if static_rerank || sibling_adjustments.iter().any(|score| *score != 0.0) {
        // Preserve cross-package recall policy; same-package evidence may
        // reorder within the existing five-candidate verification budget.
        let shortlist = ordered.len().min(if static_rerank { 3 } else { 5 });
        for item in &mut ordered[..shortlist] {
            item.1 += 0.4 * item.4 + item.5;
        }
        ordered[..shortlist].sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then(b.2.total_cmp(&a.2))
                .then(a.0.package.cmp(&b.0.package))
                .then(a.0.public_symbol.cmp(&b.0.public_symbol))
        });
    }
    let report = ordered
        .iter()
        .map(|(c, s, e, l, _, _)| SemanticRank {
            package: c.package.clone(),
            symbol: c.public_symbol.clone(),
            score: *s,
            embedding_score: *e,
            reranker_logit: *l,
            source_context: source_context || kind != "scalar",
        })
        .collect();
    let mut seen = BTreeSet::new();
    let (mut primary, rest): (Vec<_>, Vec<_>) = ordered
        .into_iter()
        .partition(|(c, _, _, _, _, _)| seen.insert(c.upstream_repository.clone()));
    primary.extend(rest);
    Ok((
        primary
            .into_iter()
            .take(5)
            .map(|(c, _, _, _, _, _)| c)
            .collect(),
        report,
    ))
}

#[cfg(test)]
mod replay_tests {
    use super::*;
    use serde::Deserialize;
    use std::{collections::BTreeMap, fs, path::PathBuf};

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ReplayCase {
        signature: String,
        query: String,
        expected_package: String,
        expected_symbol: String,
        domain: String,
        split: String,
    }

    #[test]
    fn lexical_evidence_distinguishes_checksum_families() {
        let documents = vec![
            "hash: Computes the CRC32 hash of a byte slice. Hasher new update finalize".to_owned(),
            "adler32 slice: Calculates the Adler-32 checksum of a byte slice. Adler32 new write slice checksum".to_owned(),
        ];
        let adler = lexical_contrast_scores(
            "Compute a two-accumulator modular checksum whose empty-buffer value is one",
            &documents,
        );
        assert!(adler[1] > adler[0]);

        let crc = lexical_contrast_scores(
            "Compute the reflected IEEE 32-bit polynomial checksum rather than an additive checksum",
            &documents,
        );
        assert!(crc[0] >= crc[1]);
    }

    #[test]
    fn explicit_text_units_disambiguate_sibling_apis_without_symbol_aliases() {
        let docs = vec![
            "compare two strings by matching nearby letters".to_owned(),
            "compare two strings with a common prefix".to_owned(),
            "similarity distance using bigrams".to_owned(),
        ];
        for query in [
            "Compare strings by shared adjacent character pairs",
            "proportion of neighboring letter pairs",
            "compare consecutive two letters",
            "overlap of bigrams",
        ] {
            assert_eq!(unique_ngram_evidence(query, &docs), vec![0.0, 0.0, 0.15]);
        }
        assert_eq!(
            unique_ngram_evidence("compare character pairs", &docs),
            vec![0.0; 3]
        );
        assert_eq!(
            unique_ngram_evidence("compare bigrams rather than edit operations", &docs),
            vec![0.0; 3]
        );
        assert_eq!(
            unique_ngram_evidence("compare bigrams and trigrams", &docs),
            vec![0.0; 3]
        );
        assert_eq!(
            unique_ngram_evidence(
                "compare bigrams",
                &[
                    "bigrams".into(),
                    "bigrams and trigrams".into(),
                    "bigrams".into()
                ]
            ),
            vec![0.0; 3]
        );
        assert_eq!(
            text_ngram_orders("contiguous three tokens"),
            BTreeSet::from([3])
        );
    }

    #[test]
    fn sibling_evidence_rewards_distinctive_terms_and_penalizes_exclusions() {
        let docs = vec![
            "shared compare substitution insertions deletions".into(),
            "shared compare transpositions range".into(),
            "shared compare transpositions prefix weighting".into(),
        ];
        let edit =
            sibling_evidence_scores("fewest insertion deletion substitution operations", &docs);
        assert!(edit[0] > edit[1] && edit[0] > edit[2]);
        let contrast =
            sibling_evidence_scores("match transpositions without prefix weighting", &docs);
        assert!(contrast[1] > contrast[2]);
        assert_eq!(
            sibling_evidence_scores("shared compare", &docs),
            vec![0.0; 3]
        );
    }

    #[test]
    fn weaker_helper_overlap_cannot_override_unique_concept_evidence() {
        assert_eq!(
            select_sibling_adjustments(&[0.0, 0.15], &[0.3, 0.0]),
            vec![0.0, 0.15]
        );
        assert_eq!(
            select_sibling_adjustments(&[0.0, 0.0], &[0.2, -0.1]),
            vec![0.2, -0.1]
        );
    }

    #[test]
    fn position_relations_and_abbreviations_are_candidate_agnostic() {
        let docs = vec![
            "validate initial element".into(),
            "validate continuation element".into(),
        ];
        assert!(
            sibling_evidence_scores("validate element after the first", &docs)[1]
                > sibling_evidence_scores("validate element after the first", &docs)[0]
        );
        assert!(
            sibling_evidence_scores("validate beginning element", &docs)[0]
                > sibling_evidence_scores("validate beginning element", &docs)[1]
        );
        let docs = vec!["parse JSON".into(), "parse SQL".into()];
        assert_eq!(
            unique_abbreviation_evidence("parse structured query language", &docs),
            vec![0.0, 0.15]
        );
        assert_eq!(
            unique_abbreviation_evidence("parse data without structured query language", &docs),
            vec![0.0, 0.0]
        );
        assert_eq!(
            unique_abbreviation_evidence(
                "parse structured query language",
                &["SQL reader".into(), "SQL writer".into()]
            ),
            vec![0.0, 0.0]
        );
    }

    #[test]
    fn contrast_split_is_conservative() {
        assert_eq!(
            contrast_parts("prefer alpha without beta"),
            ("prefer alpha", "beta")
        );
        assert_eq!(
            contrast_parts("prefer alpha without beta and gamma"),
            ("prefer alpha without beta and gamma", "")
        );
        assert_eq!(
            contrast_parts("match the literal \"not\" token"),
            ("match the literal \"not\" token", "")
        );
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct SessionOutput<T> {
        batches: Vec<T>,
        model_loads: usize,
        elapsed_seconds: f64,
        peak_working_set_bytes: Option<u64>,
    }

    // Session inputs are generated from the prepared reviewed candidate list,
    // never from expected benchmark answers. One bounded subprocess per stage.
    fn run_session<T: serde::de::DeserializeOwned>(
        script: &str,
        model: &Path,
        requests: &[(&str, &[String])],
        pair: bool,
        source_context: bool,
    ) -> Result<Vec<T>, VerifiedRustError> {
        use std::io::Write;
        let data = serde_json::to_vec(requests)?;
        if requests.is_empty() || requests.len() > 512 || data.len() > 4 * 1024 * 1024 {
            return Err(VerifiedRustError::Unsafe(
                "semantic session exceeds bounds".into(),
            ));
        }
        struct InputFile(PathBuf);
        impl Drop for InputFile {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }
        let file =
            std::env::temp_dir().join(format!("composer-semantic-{}.json", uuid::Uuid::new_v4()));
        let mut writer = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&file)?;
        let input = InputFile(file);
        writer.write_all(&data)?;
        drop(writer);
        let mut payload = std::ffi::OsString::from("@session:");
        payload.push(&input.0);
        let mut command = Command::new("python");
        command.args(["-I", "-c", script]).arg(model);
        if !pair {
            command
                .arg("")
                .arg(if source_context { "source" } else { "docs" });
        }
        command
            .arg(payload)
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("TOKENIZERS_PARALLELISM", "false")
            .env("OMP_NUM_THREADS", "2")
            .env("MKL_NUM_THREADS", "2");
        let raw = bounded_command_with_timeout(
            &mut command,
            "offline semantic session",
            std::time::Duration::from_secs(600),
        )?;
        let report: SessionOutput<T> = serde_json::from_str(&raw)?;
        if report.batches.len() != requests.len()
            || report.model_loads != 1
            || !report.elapsed_seconds.is_finite()
            || report.elapsed_seconds < 0.0
        {
            return Err(VerifiedRustError::Unsafe(
                "invalid semantic session response".into(),
            ));
        }
        println!(
            "SEMANTIC_SESSION_EVIDENCE {}",
            serde_json::json!({
                "stage": if pair { "cross_encoder" } else { "nightjar" },
                "batches": requests.len(),
                "model_loads": report.model_loads,
                "elapsed_seconds": report.elapsed_seconds,
                "peak_working_set_bytes": report.peak_working_set_bytes,
            })
        );
        Ok(report.batches)
    }

    fn score_replay_session(
        cases: &[ReplayCase],
        ranking: &RankingModel<'_>,
        prepared: &[PreparedRank],
    ) -> Result<Vec<Scores>, VerifiedRustError> {
        let mut requests = Vec::new();
        let mut owners = Vec::new();
        for (i, (case, plan)) in cases.iter().zip(prepared).enumerate() {
            for batch in plan.documents.chunks(8) {
                requests.push((case.query.as_str(), batch));
                owners.push(i);
            }
        }
        let mut result = prepared
            .iter()
            .map(|p| Scores {
                embedding: Vec::with_capacity(p.documents.len()),
                reranker: None,
            })
            .collect::<Vec<_>>();
        let embeddings: Vec<Scores> = run_session(
            NIGHTJAR,
            ranking.model,
            &requests,
            false,
            ranking.source_context,
        )?;
        for ((part, owner), (_, batch)) in embeddings.into_iter().zip(owners).zip(&requests) {
            validate_complete_scores(&part, batch.len(), false)?;
            result[owner].embedding.extend(part.embedding);
        }
        // No overlapping resident model allocations: the first subprocess
        // exited before a separate cross-encoder stage is admitted.
        if let Some(model) = ranking.reranker {
            let mut pairs = Vec::new();
            let mut owners = Vec::new();
            for (i, (case, plan)) in cases.iter().zip(prepared).enumerate() {
                result[i].reranker = Some(Vec::with_capacity(plan.documents.len()));
                for batch in plan.pair_documents.chunks(8) {
                    pairs.push((case.query.as_str(), batch));
                    owners.push(i);
                }
            }
            let logits: Vec<Vec<f64>> =
                run_session(PAIR_RERANKER, model, &pairs, true, ranking.source_context)?;
            for ((part, owner), (_, batch)) in logits.into_iter().zip(owners).zip(&pairs) {
                if part.len() != batch.len()
                    || part.iter().any(|s| !s.is_finite() || s.abs() > 100.0)
                {
                    return Err(VerifiedRustError::Unsafe(
                        "invalid semantic session logits".into(),
                    ));
                }
                result[owner]
                    .reranker
                    .as_mut()
                    .expect("initialized")
                    .extend(part);
            }
        }
        for (scores, plan) in result.iter().zip(prepared) {
            validate_complete_scores(scores, plan.documents.len(), ranking.reranker.is_some())?;
        }
        Ok(result)
    }

    #[test]
    #[ignore = "requires explicit local semantic model, reviewed inventory, registry cache and replay cases"]
    fn semantic_rank_replay_from_env() {
        let model = PathBuf::from(
            std::env::var_os("COMPOSER_SEMANTIC_EVAL_MODEL").expect("COMPOSER_SEMANTIC_EVAL_MODEL"),
        );
        let registry = PathBuf::from(
            std::env::var_os("COMPOSER_SEMANTIC_EVAL_REGISTRY")
                .expect("COMPOSER_SEMANTIC_EVAL_REGISTRY"),
        );
        let inventory_path = PathBuf::from(
            std::env::var_os("COMPOSER_SEMANTIC_EVAL_INVENTORY")
                .expect("COMPOSER_SEMANTIC_EVAL_INVENTORY"),
        );
        let cases_path = PathBuf::from(
            std::env::var_os("COMPOSER_SEMANTIC_EVAL_CASES").expect("COMPOSER_SEMANTIC_EVAL_CASES"),
        );
        let source_context =
            std::env::var("COMPOSER_SEMANTIC_EVAL_SOURCE_CONTEXT").as_deref() == Ok("1");
        let reranker = std::env::var_os("COMPOSER_SEMANTIC_EVAL_RERANKER").map(PathBuf::from);
        let inventory: ReviewedApiInventory =
            serde_json::from_slice(&fs::read(inventory_path).unwrap()).unwrap();
        let cases: Vec<ReplayCase> =
            serde_json::from_slice(&fs::read(cases_path).unwrap()).unwrap();
        assert!(
            (1..=64).contains(&cases.len()),
            "semantic replay requires 1-64 cases"
        );

        let mut top1 = 0usize;
        let mut rows = Vec::new();
        let mut domain_counts = BTreeMap::<String, (usize, usize)>::new();
        let mut split_counts = BTreeMap::<String, (usize, usize)>::new();

        let ranking_model = RankingModel {
            model: &model,
            reranker: reranker.as_deref(),
            source_context,
        };
        let use_session = pinned_nightjar_requested(&model)
            && std::env::var("COMPOSER_SEMANTIC_EVAL_SESSION").as_deref() != Ok("0");
        let ranked = if use_session {
            let plans = cases
                .iter()
                .map(|case| {
                    prepare_rank(
                        &case.query,
                        Some(&case.signature),
                        "scalar",
                        &ranking_model,
                        &registry,
                        &inventory,
                        &[],
                    )
                })
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert!(
                plans.iter().all(|plan| !plan.candidates.is_empty()),
                "empty prepared ranking"
            );
            let scores = score_replay_session(&cases, &ranking_model, &plans).unwrap();
            cases
                .iter()
                .zip(plans)
                .zip(scores)
                .map(|((case, plan), scores)| {
                    finish_rank(&case.query, "scalar", &ranking_model, plan, scores)
                        .unwrap()
                        .1
                })
                .collect::<Vec<_>>()
        } else {
            cases
                .iter()
                .map(|case| {
                    rank(
                        &case.query,
                        Some(&case.signature),
                        "scalar",
                        RankingModel {
                            model: &model,
                            reranker: reranker.as_deref(),
                            source_context,
                        },
                        &registry,
                        &inventory,
                        &[],
                    )
                    .unwrap()
                    .1
                })
                .collect::<Vec<_>>()
        };
        for (case, ranking) in cases.into_iter().zip(ranked) {
            assert!(!ranking.is_empty(), "empty ranking for {}", case.query);
            let expected_rank = ranking
                .iter()
                .position(|row| {
                    row.package == case.expected_package && row.symbol == case.expected_symbol
                })
                .map(|index| index + 1)
                .expect("expected reviewed candidate absent from ranking");
            let passed = expected_rank == 1;
            top1 += usize::from(passed);

            for (key, counts) in [
                (&case.domain, &mut domain_counts),
                (&case.split, &mut split_counts),
            ] {
                let entry = counts.entry(key.clone()).or_default();
                entry.0 += usize::from(passed);
                entry.1 += 1;
            }

            rows.push(serde_json::json!({
                "query": case.query,
                "expected_package": case.expected_package,
                "expected_symbol": case.expected_symbol,
                "domain": case.domain,
                "split": case.split,
                "rank": expected_rank,
                "top": {
                    "package": ranking[0].package,
                    "symbol": ranking[0].symbol,
                    "score": ranking[0].score,
                },
                "ranking": ranking,
            }));
        }

        let summarize = |counts: BTreeMap<String, (usize, usize)>| {
            counts
                .into_iter()
                .map(|(name, (passed, total))| {
                    (
                        name,
                        serde_json::json!({
                            "top1": passed,
                            "total": total,
                        }),
                    )
                })
                .collect::<BTreeMap<_, _>>()
        };
        println!(
            "SEMANTIC_REPLAY_EVIDENCE {}",
            serde_json::json!({
                "model": model,
                "source_context": source_context,
                "session_reuse": use_session,
                "top1": top1,
                "total": rows.len(),
                "domains": summarize(domain_counts),
                "splits": summarize(split_counts),
                "rows": rows,
            })
        );
    }
}
