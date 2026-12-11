// Rank metadata only; all input candidates must remain available for review.
use std::{cmp::Reverse, collections::BTreeSet};

fn terms(text: &str) -> BTreeSet<String> {
    // Preserve normal word boundaries and recognize camelCase/PascalCase
    // identifiers, including acronym transitions such as decodeHTMLEntities.
    let chars: Vec<_> = text.chars().collect();
    let mut separated = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(char::is_ascii_lowercase);
            if prev.is_ascii_lowercase() || (prev.is_ascii_uppercase() && next_lower) {
                separated.push(' ');
            }
        }
        separated.push(c);
    }
    separated
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| (3..=64).contains(&s.len()))
        .map(str::to_ascii_lowercase)
        .filter(|s| {
            !matches!(
                s.as_str(),
                "the"
                    | "and"
                    | "for"
                    | "with"
                    | "into"
                    | "from"
                    | "using"
                    | "create"
                    | "build"
                    | "return"
                    | "convert"
                    | "check"
                    | "compute"
                    | "function"
                    | "library"
                    | "utility"
                    | "python"
                    | "javascript"
                    | "module"
            )
        })
        .collect()
}

/// Exact metadata term overlap is a review-order heuristic, not capability proof.
pub(crate) fn match_score(purpose: &str, candidate: (&str, &str, &str)) -> usize {
    let query = terms(purpose);
    let (repository, entrypoint, description) = candidate;
    let name = repository
        .rsplit('/')
        .next()
        .unwrap_or(repository)
        .trim_end_matches(".git");
    let name_terms = terms(name);
    let entry_terms = terms(entrypoint);
    let desc_terms = terms(description);
    // Coverage is primary: repeating one requirement term in multiple fields
    // must not outweigh matching more distinct requirement terms. Field weights
    // resolve ties without making metadata evidence a behavioral claim.
    let mut coverage = 0;
    let mut weighted = 0;
    for t in &query {
        let weight = usize::from(name_terms.contains(t)) * 3
            + usize::from(entry_terms.contains(t)) * 3
            + usize::from(desc_terms.contains(t)) * 2;
        coverage += usize::from(weight > 0);
        weighted += weight;
    }
    coverage * (8 * query.len() + 1) + weighted
}

/// Recognize exact compact spellings of a compound conversion destination.
/// This is a narrow name-ranking hint, not a semantic compatibility check.
pub(crate) fn callable_name_score(purpose: &str, name: &str) -> usize {
    let ordinary = match_score(purpose, ("", name, ""));
    let lower = purpose.to_ascii_lowercase();
    let Some(verb) = lower.split_whitespace().next() else {
        return ordinary;
    };
    if !matches!(verb, "convert" | "transform" | "change") {
        return ordinary;
    }
    let Some((_, target)) = purpose
        .rsplit_once(" to ")
        .or_else(|| purpose.rsplit_once(" into "))
    else {
        return ordinary;
    };
    let target = target.trim();
    // Only compare whole compound destinations and whole identifiers.
    // No substring search, arbitrary stemming, or source-case boost.
    let compact = |value: &str| -> Option<String> {
        if !(5..=64).contains(&value.len())
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' '))
        {
            return None;
        }
        Some(
            value
                .bytes()
                .filter(|b| b.is_ascii_alphanumeric())
                .map(|b| b.to_ascii_lowercase() as char)
                .collect(),
        )
    };
    if terms(target).len() >= 2
        && let (Some(destination), Some(identifier)) = (compact(target), compact(name))
        && destination == identifier
    {
        let count = terms(purpose).len();
        // Stay inside the original callable-name score range.
        return ordinary.max(count * (8 * count + 4));
    }
    ordinary
}

pub(crate) fn ranked_indices(purpose: &str, candidates: &[(&str, &str, &str)]) -> Vec<usize> {
    let mut indices: Vec<_> = (0..candidates.len()).collect();
    indices.sort_by_key(|&i| (Reverse(match_score(purpose, candidates[i])), i));
    indices
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camel_case_callable_names_contribute_operation_and_subject_evidence() {
        let candidates = [
            (
                "https://example.test/a/tools",
                "report.js",
                "Generic parser",
            ),
            (
                "https://example.test/b/tools",
                "parseQuantity.js",
                "Utilities",
            ),
        ];
        assert_eq!(ranked_indices("Parse quantity", &candidates), vec![1, 0]);
        assert!(match_score("Decode HTML entities", ("", "decodeHTMLEntities", "")) > 0);
        assert_eq!(match_score("Parse quantity", ("", "unrelated", "")), 0);
    }

    #[test]
    fn compact_conversion_destination_beats_source_spelling() {
        let p = "Convert camelCase identifier to snake_case";
        assert_eq!(match_score(p, ("", "snakecase", "")), 0);
        let target = callable_name_score(p, "snakecase");
        assert!(target > callable_name_score(p, "camelcase"));
        assert!(target > callable_name_score(p, "camelCase"));
        assert_eq!(target, callable_name_score(p, "snake_case"));
        assert_eq!(target, callable_name_score(p, "snakeCase"));
        assert!(target > callable_name_score(p, "notSnakeCase"));
        assert_eq!(callable_name_score(p, "snakecases"), 0);
        assert_eq!(callable_name_score(p, "pascalcase"), 0);
    }

    #[test]
    fn compact_destination_rule_generalizes_and_does_not_change_other_operations() {
        let p = "Transform an identifier into kebab-case";
        assert!(callable_name_score(p, "kebabcase") > callable_name_score(p, "camelcase"));
        let p = "Convert a number to upperCamelCase";
        assert!(
            callable_name_score(p, "uppercamelcase") > callable_name_score(p, "lowerCamelCase")
        );
        let p = "Check whether a name uses snake_case";
        assert_eq!(
            callable_name_score(p, "snakecase"),
            match_score(p, ("", "snakecase", ""))
        );
        let p = "Convert a number to text";
        assert_eq!(
            callable_name_score(p, "text"),
            match_score(p, ("", "text", ""))
        );
    }

    #[test]
    fn metadata_ranking_preserves_every_alternative_and_prefers_direct_evidence() {
        let candidates = [
            (
                "https://example.test/a/chat",
                "index.js",
                "Chat messaging utility",
            ),
            (
                "https://example.test/b/plant-care",
                "pruning.py",
                "Pruning calendar",
            ),
            (
                "https://example.test/c/soil",
                "soil.py",
                "Soil moisture report",
            ),
            (
                "https://example.test/d/calendar",
                "index.js",
                "Generic calendar",
            ),
            (
                "https://example.test/b/plant-care",
                "schedule.py",
                "Pruning schedule",
            ),
        ];
        let order = ranked_indices("Create a pruning calendar", &candidates);
        assert_eq!(order.len(), candidates.len());
        assert_eq!(
            order
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>(),
            (0..candidates.len()).collect()
        );
        assert_eq!(order.first(), Some(&1));
        assert!(
            order.iter().position(|i| *i == 4).unwrap()
                < order.iter().position(|i| *i == 0).unwrap()
        );
        assert_eq!(
            ranked_indices("Create a pruning calendar", &candidates),
            order
        );
    }
}

// Type tier remains authoritative; this priority only orders advisory review.
pub(crate) fn callable_review_priority<'a>(
    rows: impl Iterator<Item = (&'a str, u64)>,
) -> (u8, u64) {
    rows.map(|(evidence, score)| {
        let tier = match evidence {
            "declared_compatible" if score > 0 => 3,
            "declared_compatible" => 2,
            "unknown_type" => 1,
            _ => 0,
        };
        (tier, if tier == 0 { 0 } else { score })
    })
    .max()
    .unwrap_or_default()
}

// Candidate ordering must not let a weak name-only match erase stronger
// repository metadata when neither callable has a known scalar signature.
// Both scores use the same purpose terms. The max avoids double counting
// overlapping evidence. Declared type compatibility remains authoritative.
// This is advisory ordering only: no admission or behavioral evidence.
pub(crate) fn candidate_review_priority<'a>(
    metadata_score: usize,
    rows: impl Iterator<Item = (&'a str, u64)>,
) -> (u8, u64, u64) {
    let (tier, name_score) = callable_review_priority(rows);
    let metadata = metadata_score as u64;
    if tier == 1 {
        (tier, metadata.max(name_score), name_score.min(metadata))
    } else {
        (tier, name_score, metadata)
    }
}

#[cfg(test)]
mod review_priority_tests {
    use super::*;
    #[test]
    fn retained_bom_candidates_prefer_stronger_metadata_when_types_are_unknown() {
        let purpose = "Remove one leading Unicode byte-order mark";
        let stream = match_score(
            purpose,
            (
                "https://github.com/gulpjs/remove-bom-stream.git",
                "index.js",
                "npm remove-bom-stream@2.0.0: Remove a UTF8 BOM at the start of the stream.",
            ),
        );
        let scalar = match_score(
            purpose,
            (
                "https://github.com/sindresorhus/strip-bom.git",
                "index.js",
                "npm strip-bom@5.0.0: Strip UTF-8 byte order mark (BOM) from a string",
            ),
        );
        let stream_name = match_score(purpose, ("", "removeBomStream", "")) as u64;
        let scalar_name = match_score(purpose, ("", "stripBom", "")) as u64;
        // Reproduce the observed misordering of the old heuristic.
        assert!(
            callable_review_priority([("unknown_type", stream_name)].into_iter())
                > callable_review_priority([("unknown_type", scalar_name)].into_iter())
        );
        assert!(
            candidate_review_priority(scalar, [("unknown_type", scalar_name)].into_iter())
                > candidate_review_priority(stream, [("unknown_type", stream_name)].into_iter())
        );
    }

    #[test]
    fn candidate_review_keeps_type_tiers_and_name_evidence() {
        let priority = |meta, ty, score| candidate_review_priority(meta, [(ty, score)].into_iter());
        assert!(priority(1, "unknown_type", 100) > priority(10, "unknown_type", 3));
        assert!(priority(0, "declared_compatible", 0) > priority(1000, "unknown_type", 1000));
        assert!(priority(1000, "contradictory_type", 1000) < priority(0, "unknown_type", 0));
        assert!(priority(30, "unknown_type", 20) > priority(30, "unknown_type", 5));
        assert!(
            candidate_review_priority(999, std::iter::empty()) < priority(0, "unknown_type", 0)
        );
    }

    #[test]
    fn stronger_callable_names_break_unknown_type_ties_without_overruling_known_types() {
        let generic = callable_review_priority([("unknown_type", 3)].into_iter());
        let relevant = callable_review_priority([("unknown_type", 6)].into_iter());
        assert!(relevant > generic);
        assert!(callable_review_priority([("declared_compatible", 0)].into_iter()) > relevant);
        assert!(callable_review_priority([("contradictory_type", 99)].into_iter()) < generic);
    }
}

// Static observations never establish runtime compatibility.
pub(crate) fn unary_type_evidence(
    input: &str,
    output: &str,
    observed_in: &str,
    observed_out: &str,
) -> &'static str {
    if (observed_in != "unknown" && observed_in != input)
        || (observed_out != "unknown" && observed_out != output)
    {
        "contradictory_type"
    } else if observed_in == "unknown" || observed_out == "unknown" {
        "unknown_type"
    } else {
        "declared_compatible"
    }
}
#[cfg(test)]
mod callable_type_tests {
    use super::*;
    #[test]
    fn separates_matching_annotations_unknowns_and_contradictions() {
        assert_eq!(
            unary_type_evidence("text", "integer", "text", "integer"),
            "declared_compatible"
        );
        assert_eq!(
            unary_type_evidence("integer", "boolean", "unknown", "boolean"),
            "unknown_type"
        );
        assert_eq!(
            unary_type_evidence("text", "integer", "unknown", "boolean"),
            "contradictory_type"
        );
        assert_eq!(
            unary_type_evidence("integer", "text", "text", "text"),
            "contradictory_type"
        );
    }
}

#[cfg(test)]
mod capability_coverage_tests {
    use super::*;
    #[test]
    fn distinct_requirement_terms_beat_repetition_of_one_term() {
        let candidates = [
            (
                "https://example.test/parse-filepath.git",
                "index.js",
                "npm parse-filepath: parses a filepath into an object",
            ),
            (
                "https://example.test/parse-int.git",
                "index.js",
                "Strict integer parsing",
            ),
        ];
        assert_eq!(
            ranked_indices("Parse a base-ten integer string", &candidates),
            vec![1, 0]
        );
    }
    #[test]
    fn predicates_require_subject_and_distinguishing_property() {
        let candidates = [
            (
                "https://example.test/is-positive-integer.git",
                "integer.js",
                "check if a number is a positive integer",
            ),
            (
                "https://example.test/is-even-integer.git",
                "index.js",
                "Check if an integer is even",
            ),
        ];
        assert_eq!(
            ranked_indices("Check whether an integer is even", &candidates),
            vec![1, 0]
        );
    }
}
