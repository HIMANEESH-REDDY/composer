//! Bounded, requirement-grounded search recovery. No repository or oracle inputs.
use std::collections::BTreeSet;

const MAX_QUERIES: usize = 8;

fn key(query: &str) -> String {
    query
        .split(|c: char| c.is_ascii_whitespace() || c == '-' || c == '_')
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

// Preserve literal named technical phrases before broad model suggestions.
// These are query hints, not evidence of capability or source approval.
pub(crate) fn multifield_grounded_queries(
    purpose: &str,
    language: Option<&str>,
    hints: Vec<String>,
) -> Vec<String> {
    let words: Vec<_> = purpose
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(64)
        .collect();
    let generic = |word: &str| {
        matches!(
            word.to_ascii_lowercase().as_str(),
            "a" | "an"
                | "the"
                | "and"
                | "or"
                | "of"
                | "to"
                | "in"
                | "on"
                | "by"
                | "for"
                | "from"
                | "with"
                | "using"
                | "against"
                | "between"
                | "into"
                | "parse"
                | "render"
                | "resolve"
                | "match"
                | "test"
                | "truncate"
                | "compare"
                | "convert"
                | "compute"
                | "calculate"
                | "find"
                | "check"
                | "validate"
                | "create"
                | "return"
                | "build"
                | "exact"
                | "unit"
                | "separately"
                | "supplied"
        )
    };
    let mut named = Vec::new();
    for (i, word) in words.iter().enumerate().skip(1) {
        if word.len() < 3 || generic(word) || !word.bytes().any(|b| b.is_ascii_uppercase()) {
            continue;
        }
        let phrase = words[i..]
            .iter()
            .take(3)
            .take_while(|w| !generic(w))
            .map(|w| w.to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        if !phrase.is_empty() {
            named.push(phrase);
        }
        // A named algorithm or format is also an exact registry search hint.
        if word.len() >= 7 {
            named.push(word.to_ascii_lowercase());
        }
        if named.len() >= 4 {
            break;
        }
    }
    let fallback = words
        .iter()
        .skip_while(|w| generic(w))
        .take(3)
        .take_while(|w| !generic(w))
        .map(|w| w.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    if fallback.split_whitespace().count() >= 2 {
        named.push(fallback);
    }
    let required = purpose.to_ascii_lowercase();
    // When a compound query is available, avoid searching bare generic words
    // copied from the requirement. Retain explicit named tokens and novel
    // registry-name hints: a package name need not appear in the requirement.
    let has_compound = named.iter().any(|q| q.split_whitespace().count() >= 2);
    let explicit_names = words
        .iter()
        .skip(1)
        .filter(|w| w.bytes().any(|b| b.is_ascii_uppercase()) && !generic(w))
        .map(|w| w.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let requirement_words = words
        .iter()
        .map(|w| w.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let non_search_term = |w: &str| {
        generic(w)
            || matches!(
                w,
                "boolean"
                    | "integer"
                    | "text"
                    | "string"
                    | "result"
                    | "output"
                    | "input"
                    | "value"
                    | "true"
                    | "false"
                    | "number"
                    | "one"
                    | "two"
                    | "zero"
            )
    };
    let mut seen = BTreeSet::new();
    named
        .into_iter()
        .chain(hints)
        .filter(|q| {
            let normalized = key(q);
            let wrong_language = language.is_some_and(|lang| {
                ["rust", "python", "javascript", "typescript", "golang"]
                    .iter()
                    .any(|foreign| {
                        !lang.eq_ignore_ascii_case(foreign)
                            && normalized.split_whitespace().any(|w| w == *foreign)
                            && !required
                                .split(|c: char| !c.is_ascii_alphanumeric())
                                .any(|w| w == *foreign)
                    })
            });
            let tokens = normalized.split_whitespace().collect::<Vec<_>>();
            let weak = has_compound
                && (tokens.iter().all(|w| non_search_term(w))
                    || (tokens.len() == 1
                        && requirement_words.contains(tokens[0])
                        && !explicit_names.contains(tokens[0])));
            !wrong_language
                && !weak
                && (2..=64).contains(&q.len())
                && q.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_'))
                && seen.insert(normalized)
        })
        .take(MAX_QUERIES)
        .collect()
}

#[cfg(test)]
mod multifield_query_tests {
    use super::*;
    #[test]
    fn named_technical_terms_survive_broad_and_wrong_language_hints() {
        let q = multifield_grounded_queries(
            "Compute exact Levenshtein edit distance between two text labels with unit insertion cost",
            Some("Python"),
            vec![
                "rust levenshtein distance".into(),
                "compute exact".into(),
                "cost".into(),
            ],
        );
        assert_eq!(q[0], "levenshtein edit distance");
        assert!(q.iter().any(|v| v == "levenshtein"));
        assert!(q.iter().all(|v| !v.contains("rust")));
        let q = multifield_grounded_queries(
            "Validate a JSON document against a separately supplied JSON Schema",
            Some("JavaScript"),
            vec!["validate json".into()],
        );
        assert!(q.iter().any(|v| v == "json schema"));
        assert!(q.len() <= MAX_QUERIES);
    }
    #[test]
    fn compound_search_avoids_generic_single_terms_but_preserves_novel_package_hints() {
        let q = multifield_grounded_queries(
            "Calculate Pearson correlation between two vectors and return a number",
            Some("Python"),
            vec![
                "return number".into(),
                "number".into(),
                "vectors".into(),
                "pearson".into(),
                "scipy".into(),
                "vector correlation".into(),
            ],
        );
        assert!(q.iter().any(|v| v == "pearson correlation"));
        assert!(q.iter().any(|v| v == "pearson"));
        assert!(q.iter().any(|v| v == "scipy"));
        assert!(q.iter().any(|v| v == "vector correlation"));
        assert!(
            !q.iter()
                .any(|v| ["return number", "number", "vectors"].contains(&v.as_str()))
        );
    }
    #[test]
    fn distinct_technical_names_are_not_benchmark_specific() {
        let q = multifield_grounded_queries(
            "Calculate Haversine distance between two coordinates",
            Some("Python"),
            vec![],
        );
        assert_eq!(q[0], "haversine distance");
        let q = multifield_grounded_queries(
            "Parse cron expression with timezone",
            Some("JavaScript"),
            vec![],
        );
        assert_eq!(q[0], "cron expression");
    }
}
// Explicit language constraints apply to model hints, not to literal technical
// vocabulary in the reviewed requirement (e.g. a Python Rust-source parser).
fn hint_matches_language(hint: &str, purpose: &str, language: &str) -> bool {
    let mentions = |text: &str, term: &str| {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word.eq_ignore_ascii_case(term))
    };
    !["rust", "python", "javascript", "typescript", "golang"]
        .iter()
        .any(|term| {
            !language.eq_ignore_ascii_case(term) && mentions(hint, term) && !mentions(purpose, term)
        })
}

pub(crate) fn language_bound_recovery_queries(
    inferred_purpose: &str,
    reviewed_description: &str,
    language: &str,
    queries: Vec<String>,
) -> Vec<String> {
    let description = if reviewed_description.trim().is_empty() {
        inferred_purpose
    } else {
        reviewed_description
    };
    let hints = queries
        .into_iter()
        .filter(|hint| hint_matches_language(hint, description, language))
        .collect();
    recovery_queries_for_slot(inferred_purpose, reviewed_description, hints)
}

// Preserve a short literal counted subject, including digit-bearing technical
// compounds such as UTF-8 or IPv6, instead of reducing it to its first token.
fn counted_subject_query(purpose: &str) -> Option<String> {
    let words: Vec<_> = purpose
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .filter(|word| !word.is_empty())
        .take(17)
        .map(str::to_ascii_lowercase)
        .collect();
    let [verb, rest @ ..] = words.as_slice() else {
        return None;
    };
    if verb != "count" {
        return None;
    }
    let end = rest
        .iter()
        .position(|w| matches!(w.as_str(), "in" | "of" | "from" | "using"))?;
    let subject: Vec<_> = rest[..end]
        .iter()
        .skip_while(|w| matches!(w.as_str(), "a" | "an" | "the" | "exact"))
        .collect();
    if !(2..=5).contains(&subject.len())
        || !subject.iter().all(|w| {
            (2..=32).contains(&w.len())
                && w.as_bytes()[0].is_ascii_alphabetic()
                && w.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
        })
    {
        return None;
    }
    let query = format!(
        "count {}",
        subject
            .into_iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    );
    (query.len() <= 64).then_some(query)
}

pub(crate) fn recovery_queries_for_slot(
    inferred_purpose: &str,
    reviewed_description: &str,
    queries: Vec<String>,
) -> Vec<String> {
    // Grounded recovery preserves the reviewed vocabulary alongside
    // architecture-bound model hints.
    let description = if reviewed_description.trim().is_empty() {
        inferred_purpose
    } else {
        reviewed_description
    };
    recovery_queries(description, queries)
}

// Preserve a literal multiword operation before broad hints can satisfy the
// advisory candidate-diversity threshold. This is not a compatibility verdict.
pub(crate) fn literal_operation_query(purpose: &str) -> Option<String> {
    let words = purpose
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    let (mut phrase, predicate) = match words.as_slice() {
        [verb, rest @ ..] if matches!(verb.as_str(), "compute" | "calculate" | "find") => {
            let boundary = rest.iter().position(|w| w == "of")?;
            (&rest[..boundary], false)
        }
        [verb, relation, rest @ ..] if verb == "check" && relation == "whether" => {
            let boundary = rest.iter().position(|w| w == "is")?;
            let tail = &rest[boundary + 1..];
            let end = tail
                .iter()
                .position(|w| {
                    matches!(
                        w.as_str(),
                        "including" | "excluding" | "using" | "when" | "if"
                    )
                })
                .unwrap_or(tail.len());
            (&tail[..end], true)
        }
        _ => return None,
    };
    while phrase
        .first()
        .is_some_and(|w| matches!(w.as_str(), "a" | "an" | "the" | "exact"))
    {
        phrase = &phrase[1..];
    }
    if !(2..=5).contains(&phrase.len())
        || phrase
            .iter()
            .any(|w| !(2..=32).contains(&w.len()) || !w.bytes().all(|b| b.is_ascii_alphabetic()))
    {
        return None;
    }
    let phrase = phrase.join(" ");
    let query = if predicate {
        format!("is {phrase}")
    } else {
        phrase
    };
    (query.len() <= 64).then_some(query)
}

// A reviewed transformation can specify its actual operation in a "by"
// clause. Prefer a bounded verb + subject from that clause over a generic
// normalization hint. No guessed library names or compatibility claims.
fn explicit_method_query(purpose: &str) -> Option<String> {
    let words: Vec<_> = purpose
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(32)
        .map(str::to_ascii_lowercase)
        .collect();
    if !matches!(
        words.first()?.as_str(),
        "normalize" | "clean" | "standardize" | "simplify" | "transform" | "format" | "sanitize"
    ) {
        return None;
    }
    let boundary = words.iter().position(|w| w == "by")?;
    if boundary < 2
        || words[..boundary].iter().any(|w| {
            matches!(
                w.as_str(),
                "not" | "never" | "without" | "except" | "avoid" | "avoiding"
            )
        })
    {
        return None;
    }
    let action = match words.get(boundary + 1)?.as_str() {
        "collapsing" => "collapse",
        "compressing" => "compress",
        "deduplicating" => "deduplicate",
        "merging" => "merge",
        "removing" => "remove",
        "replacing" => "replace",
        "trimming" => "trim",
        "rounding" => "round",
        "escaping" => "escape",
        "sorting" => "sort",
        _ => return None,
    };
    let subject = words[boundary + 2..]
        .iter()
        .find(|w| !matches!(w.as_str(), "a" | "an" | "the" | "all"))?;
    if !(3..=32).contains(&subject.len())
        || !subject.bytes().all(|b| b.is_ascii_alphabetic())
        || matches!(
            subject.as_str(),
            "not"
                | "never"
                | "without"
                | "except"
                | "and"
                | "or"
                | "using"
                | "only"
                | "each"
                | "every"
                | "other"
                | "some"
                | "input"
                | "output"
                | "value"
                | "values"
                | "data"
                | "text"
                | "string"
                | "characters"
        )
        || !words[1..boundary].contains(subject)
    {
        return None;
    }
    Some(format!("{action} {subject}"))
}

pub(crate) fn recovery_queries(purpose: &str, queries: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    let mut append = |query: String| {
        let normalized = key(&query);
        if (2..=64).contains(&query.len())
            && query
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_'))
            && !normalized.is_empty()
            && result.len() < MAX_QUERIES
            && seen.insert(normalized)
        {
            result.push(query);
        }
    };
    let words: Vec<_> = purpose
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| (2..=32).contains(&s.len()))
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
                    | "to"
                    | "of"
                    | "an"
                    | "is"
                    | "in"
                    | "on"
                    | "by"
            )
        })
        .take(16)
        .collect();
    // Retain model hints. HTML character references are commonly
    // described as entities, and codec libraries often advertise both
    // directions. Use that standard domain vocabulary only when the
    // requirement explicitly names the domain, subject and operation.
    let html_reference_codec = words.iter().any(|w| w == "html")
        && words
            .iter()
            .any(|w| matches!(w.as_str(), "decode" | "encode" | "decoding" | "encoding"))
        && (words
            .iter()
            .any(|w| matches!(w.as_str(), "entity" | "entities"))
            || words.windows(2).any(|w| {
                w[0] == "character" && matches!(w[1].as_str(), "reference" | "references")
            }));
    if let Some(query) = counted_subject_query(purpose) {
        append(query);
    }
    if let Some(query) = literal_operation_query(purpose) {
        append(query);
    }
    if let Some(query) = explicit_method_query(purpose) {
        append(query);
    }
    if let Some(query) = queries.first() {
        append(query.clone());
    }
    if html_reference_codec {
        append("html entities encoding decoding".into());
    }
    // Reserve the remaining grounded slots without expanding the budget.
    let hint_budget = if html_reference_codec { 4 } else { 5 };
    for query in queries.iter().take(hint_budget).skip(1) {
        append(query.clone());
    }
    if words.len() >= 2 {
        append(format!("{} {}", words[0], words[1]));
        append(words[words.len() - 2..].join(" "));
        if words.len() >= 3 {
            append(format!("{} {}", words[0], words[words.len() - 2]));
        }
    }
    // Fill any unused budget with remaining model hints, then literal terms.
    for query in queries.into_iter().skip(hint_budget) {
        append(query);
    }
    for word in words.into_iter().rev() {
        append(word);
    }
    result
}

// A literal operation plus the first named context after a purpose relation.
// This narrowly reserves a query for requirements with a coordinated operand
// and explicit destination/context; no inferred package identities are used.
pub(crate) fn operation_context_query(description: &str) -> Option<String> {
    let words = description
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>();
    let [operation, rest @ ..] = words.as_slice() else {
        return None;
    };
    let boundary = rest.iter().position(|w| w.eq_ignore_ascii_case("for"))?;
    if boundary < 3
        || !rest[..boundary]
            .iter()
            .any(|w| w.eq_ignore_ascii_case("and"))
    {
        return None;
    }
    let context = rest.get(boundary + 1)?;
    let valid = |w: &str| (3..=24).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_alphabetic());
    if !valid(operation) || !valid(context) || !context.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    Some(format!(
        "{} {}",
        operation.to_ascii_lowercase(),
        context.to_ascii_lowercase()
    ))
}

#[cfg(test)]
#[test]
fn literal_operation_context_query_is_bounded_and_not_identity_driven() {
    assert_eq!(
        operation_context_query("Escape ampersands and angle brackets for HTML text content")
            .as_deref(),
        Some("escape html")
    );
    assert_eq!(
        operation_context_query("Encode commas and quotes for CSV records").as_deref(),
        Some("encode csv")
    );
    assert_eq!(
        operation_context_query("Normalize tags and attributes for XML documents").as_deref(),
        Some("normalize xml")
    );
    for input in [
        "Parse an integer",
        "Encode commas for CSV records",
        "Escape tags and values for ordinary text",
        "Escape tags and values for X",
        "Escape tags and values for",
    ] {
        assert_eq!(operation_context_query(input), None, "{input}");
    }
}

// Reserve a separate, bounded description-search seam for scalar transformations.
pub(crate) fn description_recovery_query(
    purpose: &str,
    input: &str,
    output: &str,
) -> Option<String> {
    let role = |s: &str| (3..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic());
    if !role(input) || !role(output) || input.eq_ignore_ascii_case(output) {
        return None;
    }
    let words = purpose
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    // An operation on a text subject may be advertised as a string utility.
    // Use the literal operation and grammatical head immediately before
    // the input relation; do not use repository names or approval pins.
    if words.len() >= 4
        && matches!(words[words.len() - 2].as_str(), "in" | "from" | "of")
        && matches!(words[words.len() - 1].as_str(), "text" | "string")
    {
        let operation = &words[0];
        let subject = &words[words.len() - 3];
        if role(operation) && role(subject) && operation != subject {
            return Some(format!("{operation} {subject} string"));
        }
    }
    let boundary = words
        .iter()
        .position(|w| matches!(w.as_str(), "to" | "into"))?;
    // Multiword input representations often appear in library descriptions
    // alongside encoder/decoder terminology. Preserve the literal subject
    // from the requirement, not just the scalar field name, in the same
    // reserved search slot. No package identity or reviewed pin is consulted.
    if words.first().is_some_and(|w| w == "convert")
        && let Some(start) = words[..boundary]
            .iter()
            .position(|w| w.eq_ignore_ascii_case(input))
    {
        let subject = &words[start..boundary];
        if (2..=4).contains(&subject.len()) {
            let alternative = format!("{} encoder decoder", subject.join(" "));
            if alternative.len() <= 64 {
                return Some(alternative);
            }
        }
    }
    let context = words[boundary + 1..].iter().find(|w| {
        (3..=24).contains(&w.len())
            && !w.eq_ignore_ascii_case(input)
            && !w.eq_ignore_ascii_case(output)
            && !matches!(w.as_str(), "the" | "and" | "with" | "for" | "using")
    })?;
    let mut subject = input.to_ascii_lowercase();
    // A bounded alternative to literal singular field names in descriptions.
    if !subject.ends_with('s') {
        subject.push('s');
    }
    let query = format!("{} {} {}", subject, output.to_ascii_lowercase(), context);
    (query.len() <= 64).then_some(query)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiword_operations_survive_broad_model_hints() {
        for (description, expected) in [
            (
                "Compute the greatest common divisor of two positive integers",
                "greatest common divisor",
            ),
            (
                "Calculate the weighted arithmetic mean of three values",
                "weighted arithmetic mean",
            ),
            (
                "Find the shortest path of a weighted graph",
                "shortest path",
            ),
            (
                "Check whether a positive integer is an exact power of two including one",
                "is power of two",
            ),
            (
                "Check whether a string is a valid email address",
                "is valid email address",
            ),
            (
                "Check whether a date is a public holiday",
                "is public holiday",
            ),
        ] {
            let result = recovery_queries_for_slot(
                "Generic operation",
                description,
                (0..8).map(|n| format!("hint{n}")).collect(),
            );
            assert_eq!(result.first().map(String::as_str), Some(expected));
            assert!(result.len() <= 8);
            assert_eq!(
                result.iter().map(|q| key(q)).collect::<BTreeSet<_>>().len(),
                result.len()
            );
            assert!(result.iter().any(|q| q == "hint0"));
        }
    }

    #[test]
    fn construction_recovery_preserves_reviewed_domain_when_model_paraphrases() {
        let architecture = "Transform encoded text to plain text";
        let reviewed = "Decode HTML named and numeric character references";
        let hints = (0..8).map(|n| format!("hint{n}")).collect();
        let result = recovery_queries_for_slot(architecture, reviewed, hints);
        assert!(result.len() <= 8);
        assert_eq!(result[0], "hint0");
        assert!(
            result
                .iter()
                .take(7)
                .any(|q| q == "html entities encoding decoding"),
            "{result:?}"
        );
        let unrelated =
            recovery_queries_for_slot("Decode references", "Decode JSON references", vec![]);
        assert!(!unrelated.iter().any(|q| q.contains("html")));
    }

    #[test]
    fn scalar_description_recovery_uses_operation_subject_and_string_vocabulary() {
        for (description, expected) in [
            (
                "Count whitespace separated words in text",
                "count words string",
            ),
            (
                "Count newline separated lines in text",
                "count lines string",
            ),
            ("Reverse characters in text", "reverse characters string"),
        ] {
            assert_eq!(
                description_recovery_query(description, "value", "result").as_deref(),
                Some(expected)
            );
        }
        assert_eq!(
            description_recovery_query("Count items in a database", "value", "result"),
            None
        );
    }

    #[test]
    #[ignore = "requires live public GitHub metadata and pinned source inspection"]
    fn live_compact_description_discovery_recovers_sources() {
        for (description, expected_repo, expected_path) in [
            (
                "Count whitespace separated words in text",
                "tenheadedlion/eleventy-plugin-wordcount-extended",
                "src/wordcount.js",
            ),
            (
                "Count newline separated lines in text",
                "jamestalmage/num-lines",
                "index.js",
            ),
            ("Remove accents in text", "tyxla/remove-accents", "index.js"),
        ] {
            let query = description_recovery_query(description, "value", "result").unwrap();
            let mut counts = composer_integration::DiscoveryRejections::new();
            let report = composer_integration::discover_compact_javascript_description_git(
                &query,
                &[],
                &mut counts,
            )
            .unwrap();
            println!(
                "query={query}, candidates={:?}, rejections={counts:?}",
                report.candidates
            );
            assert!(
                report.candidates.iter().any(|c| c
                    .repository
                    .eq_ignore_ascii_case(&format!("https://github.com/{expected_repo}.git"))
                    && c.entrypoint == expected_path
                    && c.inspect_protocol()
                        .is_ok_and(|h| h.direct_json_process_hint
                            || (h.library_export_marker && !h.stdin_marker && !h.stdout_marker))),
                "source not recovered: {expected_repo}"
            );
        }
    }

    #[test]
    fn description_recovery_retains_multiword_conversion_subject() {
        for (description, input, output, expected) in [
            (
                "Convert a valid Roman numeral to an integer",
                "roman",
                "number",
                "roman numeral encoder decoder",
            ),
            (
                "Convert an escaped Unicode sequence to text",
                "unicode",
                "text",
                "unicode sequence encoder decoder",
            ),
        ] {
            assert_eq!(
                description_recovery_query(description, input, output).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    #[ignore = "requires live public GitHub and PyPI metadata"]
    fn live_requirement_description_recovers_exact_roman_parser() {
        let query = description_recovery_query(
            "Convert a valid Roman numeral to an integer",
            "roman",
            "number",
        )
        .unwrap();
        let mut counts = composer_integration::DiscoveryRejections::new();
        let report = composer_integration::discover_recent_python_description_git(
            &query,
            3,
            &[],
            &mut counts,
        )
        .unwrap();
        println!(
            "query={query}, candidates={:?}, rejections={counts:?}",
            report.candidates
        );
        assert!(
            report.candidates.iter().any(|c| c
                .repository
                .eq_ignore_ascii_case("https://github.com/jcarbaugh/python-serpente.git")
                && c.commit == "33f19c7a26a1a71698238278b7d2e3e22f6bb782"
                && c.entrypoint == "serpente.py"),
            "exact reviewed release absent from requirement-driven discovery"
        );
    }

    #[test]
    fn description_recovery_retains_subject_result_and_context() {
        assert_eq!(
            description_recovery_query(
                "Convert an integer to English cardinal words",
                "number",
                "words"
            )
            .as_deref(),
            Some("numbers words english")
        );
        assert_eq!(
            description_recovery_query("Convert a distance to metric units", "distance", "units")
                .as_deref(),
            Some("distances units metric")
        );
        assert_eq!(
            description_recovery_query(
                "Convert a distance to metric units",
                "distance",
                "units OR size:0"
            ),
            None
        );
        assert_eq!(
            description_recovery_query("Check an integer", "number", "even"),
            None
        );
    }
    #[test]
    fn reversible_html_character_reference_terms_survive_model_hint_budget() {
        for purpose in [
            "Decode HTML named and numeric character references",
            "Encode HTML character references",
            "Decode HTML entities",
        ] {
            let result = recovery_queries(purpose, (0..8).map(|n| format!("hint{n}")).collect());
            assert!(result.len() <= 8);
            assert!(
                result
                    .iter()
                    .take(6)
                    .any(|q| q == "html entities encoding decoding"),
                "{result:?}"
            );
            assert_eq!(result[0], "hint0");
        }
        let unrelated = recovery_queries("Decode JSON character references", vec![]);
        assert!(!unrelated.iter().any(|q| q.contains("html")));
    }

    #[test]
    fn preserves_grounded_multiword_recovery_under_full_model_budget() {
        let inputs = (0..7).map(|n| format!("generic{n}")).collect();
        let result = recovery_queries("Decode named character references", inputs);
        assert!(result.len() <= 8);
        assert!(
            result.iter().any(|q| q == "character references"),
            "{:?}",
            result
        );
        assert!(result.iter().any(|q| q == "decode named"), "{:?}", result);
    }
    #[test]
    fn keeps_model_names_and_deduplicates_recovery_queries() {
        let result = recovery_queries(
            "Measure soil moisture",
            vec!["soil-moisture".into(), "SOIL MOISTURE".into()],
        );
        assert_eq!(result[0], "soil-moisture");
        assert_eq!(
            result
                .iter()
                .filter(|q| q.replace('-', " ").eq_ignore_ascii_case("soil moisture"))
                .count(),
            1
        );
    }
}

#[cfg(test)]
mod unary_language_tests {
    use super::*;

    #[test]
    fn rejects_foreign_language_hints_without_losing_native_package_names() {
        let result = language_bound_recovery_queries(
            "Rust string conversion",
            "Convert camelCase identifier to snake_case",
            "Python",
            vec![
                "rust string conversion".into(),
                "casefy".into(),
                "snake case".into(),
            ],
        );
        assert!(result.iter().all(|q| !q.contains("rust")), "{result:?}");
        assert!(result.iter().any(|q| q == "casefy"));
        let explicit = language_bound_recovery_queries(
            "Parse Rust source",
            "Parse Rust source in Python",
            "Python",
            vec!["rust parser".into(), "typescript parser".into()],
        );
        assert!(explicit.iter().any(|q| q == "rust parser"));
        assert!(explicit.iter().all(|q| !q.contains("typescript")));
    }

    #[test]
    fn counted_subject_preserves_technical_compounds_before_generic_hints() {
        for (purpose, expected) in [
            ("Count UTF-8 bytes in a string", "count utf-8 bytes"),
            ("Count IPv6 addresses in text", "count ipv6 addresses"),
            (
                "Count newline separated records in text",
                "count newline separated records",
            ),
        ] {
            let result = language_bound_recovery_queries(
                purpose,
                purpose,
                "JavaScript",
                (0..8).map(|i| format!("hint{i}")).collect(),
            );
            assert_eq!(
                result.first().map(String::as_str),
                Some(expected),
                "{result:?}"
            );
            assert!(result.len() <= MAX_QUERIES);
            assert!(result.iter().any(|q| q == "hint0"));
        }
        assert_eq!(counted_subject_query("Count items in a database"), None);
        assert_eq!(counted_subject_query("Reverse UTF-8 bytes in text"), None);
    }
}

#[cfg(test)]
mod explicit_method_tests {
    use super::*;

    #[test]
    fn explicit_reviewed_operation_precedes_broad_unicode_hints() {
        let purpose = "Normalize Unicode whitespace by collapsing whitespace runs and trimming ends without changing other characters";
        let result = language_bound_recovery_queries(
            "Normalize Unicode",
            purpose,
            "Python",
            vec![
                "normalize unicode whitespace".into(),
                "collapse whitespace runs".into(),
                "normalize unicode".into(),
                "other characters".into(),
            ],
        );
        assert_eq!(
            result.first().map(String::as_str),
            Some("collapse whitespace"),
            "{result:?}"
        );
        assert!(result.iter().any(|q| q == "normalize unicode whitespace"));
        assert!(result.len() <= MAX_QUERIES);
    }

    #[test]
    fn method_grounding_generalizes_without_package_identities() {
        for (purpose, expected) in [
            (
                "Clean duplicate records by deduplicating records by identifier",
                "deduplicate records",
            ),
            (
                "Standardize trailing separators by trimming separators",
                "trim separators",
            ),
            (
                "Format decimal amounts by rounding amounts to two places",
                "round amounts",
            ),
            (
                "Normalize repeated delimiters by collapsing delimiters",
                "collapse delimiters",
            ),
        ] {
            let result = recovery_queries(purpose, (0..8).map(|i| format!("hint{i}")).collect());
            assert_eq!(result[0], expected, "{result:?}");
            assert!(result.iter().any(|q| q == "hint0"));
            assert!(result.len() <= MAX_QUERIES);
        }
    }

    #[test]
    fn method_grounding_refuses_negated_or_unrelated_clauses() {
        for purpose in [
            "Normalize whitespace without collapsing whitespace",
            "Normalize whitespace not by collapsing whitespace",
            "Normalize whitespace by not collapsing whitespace",
            "Normalize whitespace by replacing unrelated words",
            "Normalize whitespace by collapsing",
            "Normalize Unicode by collapsing text",
            "Count Unicode extended grapheme clusters in a string",
            "Sort records by descending size",
        ] {
            assert_eq!(explicit_method_query(purpose), None, "{purpose}");
        }
    }
}

/// Advisory acquisition plan grounded in field identities, never a source
/// catalog, known candidate or acceptance output.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AcquisitionPlan {
    pub source_symbol: String,
    pub registry_queries: Vec<String>,
}
pub(crate) fn acquisition_plan(
    purpose: &str,
    input: &str,
    output: &str,
    language: &str,
) -> Option<AcquisitionPlan> {
    if !matches!(language, "Python" | "JavaScript") {
        return None;
    }
    let tokens = |s: &str| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| (3..=24).contains(&w.len()))
            .map(str::to_ascii_lowercase)
            .filter(|w| {
                !matches!(
                    w.as_str(),
                    "raw"
                        | "normalized"
                        | "input"
                        | "output"
                        | "value"
                        | "result"
                        | "text"
                        | "string"
                        | "integer"
                        | "boolean"
                        | "data"
                )
            })
            .take(4)
            .collect::<Vec<_>>()
    };
    let subject = tokens(output);
    if subject.is_empty() {
        return None;
    }
    let verb = purpose
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find(|w| !w.is_empty())?
        .to_ascii_lowercase();
    let action = match verb.as_str() {
        "extract" | "lookup" | "find" => "get",
        "normalize" | "normalise" | "canonicalize" => "normalize",
        "calculate" | "compute" => "compute",
        "decode" | "encode" | "parse" | "format" | "convert" | "count" | "validate" | "check" => {
            verb.as_str()
        }
        _ => return None,
    };
    // Generic result labels must never become fabricated callable names.
    // A grounded description route owns these contracts instead.
    if subject.len() == 1
        && (subject[0] == action
            || matches!(
                subject[0].as_str(),
                "count" | "number" | "length" | "size" | "status"
            ))
    {
        return None;
    }
    let mut words = vec![action.to_owned()];
    words.extend(subject.iter().cloned());
    let source_symbol = if language == "Python" {
        words.join("_")
    } else {
        let mut s = words[0].clone();
        for word in words.iter().skip(1) {
            let mut chars = word.chars();
            s.extend(chars.next()?.to_uppercase());
            s.extend(chars);
        }
        s
    };
    if source_symbol.len() > 64
        || !source_symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    let mut context = tokens(input);
    context.retain(|w| !subject.contains(w));
    let mut queries = vec![];
    let mut seen = BTreeSet::new();
    let mut append = |parts: Vec<String>| {
        let s = parts.join(" ");
        if (3..=64).contains(&s.len()) && seen.insert(s.clone()) && queries.len() < 3 {
            queries.push(s);
        }
    };
    // A named method/format in the request may be a better registry noun
    // than the abstract operation. Derive it from literal words only.
    if let Some((_, method)) = purpose.to_ascii_lowercase().split_once(" using ") {
        let method = method
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| {
                (3..=24).contains(&w.len())
                    && !matches!(*w, "the" | "with" | "offline" | "local" | "based")
            })
            .take(2)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if method.len() == 2 {
            append(method);
        }
    }
    if let Some(acronym) = purpose
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find(|w| (3..=8).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_uppercase()))
    {
        let a = acronym.to_ascii_lowercase();
        if !subject.contains(&a) && action != "normalize" {
            append(vec![a, subject.last()?.clone()]);
        }
    }
    // Input/result pair is more discriminating than a generic verb.
    if !context.is_empty() {
        let mut pair = context;
        pair.extend(subject.iter().cloned());
        append(pair);
    }
    if action == "normalize" {
        let mut noun = subject.clone();
        noun.push("normalization".into());
        append(noun);
    }
    // Prefer operation-bearing queries over bare result nouns.
    append(words);
    append(subject.clone());
    Some(AcquisitionPlan {
        source_symbol,
        registry_queries: queries,
    })
}

#[cfg(test)]
mod acquisition_plan_tests {
    use super::*;
    #[test]
    fn fields_distinguish_operations_and_do_not_inherit_input_adjectives() {
        let p = acquisition_plan(
            "Extract hostname from normalized URL",
            "normalized_url",
            "hostname",
            "JavaScript",
        )
        .unwrap();
        assert_eq!(p.source_symbol, "getHostname");
        assert_eq!(p.registry_queries[0], "url hostname");
        let p = acquisition_plan(
            "Normalize absolute URL",
            "raw_url",
            "normalized_url",
            "Python",
        )
        .unwrap();
        assert_eq!(p.source_symbol, "normalize_url");
        assert_eq!(p.registry_queries[0], "url normalization");
        let p = acquisition_plan(
            "Extract pathname from normalized URL",
            "normalized_url",
            "pathname",
            "JavaScript",
        )
        .unwrap();
        assert_eq!(p.source_symbol, "getPathname");
    }
    #[test]
    fn unfamiliar_contract_and_safe_bounded_fallback() {
        let p = acquisition_plan(
            "Compute edit distance",
            "source_label",
            "edit_distance",
            "Python",
        )
        .unwrap();
        assert_eq!(p.source_symbol, "compute_edit_distance");
        assert!(p.registry_queries.len() <= 3);
        assert!(acquisition_plan("Perform operation", "input", "result", "Python").is_none());
        assert!(acquisition_plan("Extract name", "raw", "name", "Rust").is_none());
        let p = acquisition_plan(
            "Extract word",
            "raw_text",
            "name repo:private --flag",
            "JavaScript",
        )
        .unwrap();
        assert!(
            p.source_symbol
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        );
        assert!(
            p.registry_queries
                .iter()
                .all(|q| q.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' '))
        );
    }
}

#[cfg(test)]
mod acquisition11_query_tests {
    use super::*;
    #[test]
    fn generic_outputs_preserve_description_grounding() {
        for (purpose, output, expected) in [
            (
                "Count whitespace separated words in text",
                "count",
                "count words string",
            ),
            (
                "Count newline separated lines in text",
                "count",
                "count lines string",
            ),
            ("Remove accents in text", "result", "remove accents string"),
        ] {
            assert!(acquisition_plan(purpose, "value", output, "JavaScript").is_none());
            assert_eq!(
                description_recovery_query(purpose, "value", output).as_deref(),
                Some(expected)
            );
        }
    }
}
