//! Conservative language binding for explicit natural-language component declarations.
use crate::IntentCapability;
use std::collections::{BTreeMap, BTreeSet};

const LANGUAGES: [&str; 6] = ["Rust", "Python", "TypeScript", "Go", "C", "C++"];
fn words(s: &str) -> Vec<&str> {
    s.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '+' && c != '-' && c != '_')
        })
        .filter(|w| !w.is_empty())
        .collect()
}
fn terms(s: &str) -> BTreeSet<String> {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() >= 3)
        .map(str::to_ascii_lowercase)
        .filter(|w| {
            !matches!(
                w.as_str(),
                "the"
                    | "and"
                    | "for"
                    | "that"
                    | "with"
                    | "component"
                    | "service"
                    | "application"
                    | "returns"
                    | "return"
                    | "json"
                    | "input"
                    | "output"
                    | "rust"
                    | "python"
                    | "typescript"
                    | "go"
                    | "ascii"
                    | "utf"
                    | "from"
                    | "into"
                    | "accepts"
                    | "depends"
            )
        })
        .collect()
}
fn similar(a: &str, b: &str) -> bool {
    a == b || (a.len() >= 5 && b.len() >= 5 && a[..5] == b[..5])
}

/// Explicit declarations such as "a Python text normalization component" or
/// "a Go component computes..." must bind uniquely to an inferred capability.
/// Unrecognized multi-language prose is refused rather than guessed.
pub(crate) fn bind_explicit_languages(
    requirement: &str,
    caps: &[IntentCapability],
) -> Result<BTreeMap<String, String>, String> {
    let tokens = words(requirement);
    let mentions = tokens
        .iter()
        .enumerate()
        .filter(|(_, w)| LANGUAGES.contains(w))
        .map(|(i, w)| (i, *w))
        .collect::<Vec<_>>();
    let unique = mentions.iter().map(|(_, l)| *l).collect::<BTreeSet<_>>();
    if unique.is_empty() {
        return Ok(BTreeMap::new());
    }
    if unique.len() == 1 {
        return Ok(caps
            .iter()
            .map(|c| (c.id.clone(), unique.iter().next().unwrap().to_string()))
            .collect());
    }
    let mut declarations = Vec::new();
    for (pos, lang) in mentions.iter().copied() {
        let rest = &tokens[pos + 1..];
        let Some(end) = rest
            .iter()
            .take(7)
            .position(|w| w.eq_ignore_ascii_case("component") || w.eq_ignore_ascii_case("service"))
        else {
            continue;
        };
        let role = if end > 0 {
            rest[..end].join(" ")
        } else {
            rest[end + 1..]
                .iter()
                .take(8)
                .take_while(|w| {
                    !matches!(**w, "depends" | "that" | "and" | "A" | "An" | "The")
                        && !LANGUAGES.contains(w)
                })
                .copied()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let role = terms(&role);
        if role.is_empty() {
            return Err("explicit language declaration has no identifiable role".into());
        }
        declarations.push((lang, role));
    }
    if declarations.len() != caps.len()
        || declarations
            .iter()
            .map(|(l, _)| *l)
            .collect::<BTreeSet<_>>()
            != unique
    {
        return Err(
            "ambiguous explicit multi-language declarations; cannot preserve role assignments"
                .into(),
        );
    }
    let mut result = BTreeMap::new();
    for (lang, role) in declarations {
        let mut scored = caps
            .iter()
            .map(|c| {
                let id = terms(&c.id);
                let desc = terms(&c.description);
                let score = role
                    .iter()
                    .map(|w| {
                        if id.iter().any(|x| similar(w, x)) {
                            4
                        } else if desc.iter().any(|x| similar(w, x)) {
                            1
                        } else {
                            0
                        }
                    })
                    .sum::<usize>();
                (score, &c.id)
            })
            .collect::<Vec<_>>();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        if scored[0].0 == 0
            || scored.get(1).is_some_and(|x| x.0 == scored[0].0)
            || result.insert(scored[0].1.clone(), lang.into()).is_some()
        {
            return Err("ambiguous explicit language-to-capability mapping".into());
        }
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn cap(id: &str, description: &str) -> IntentCapability {
        IntentCapability {
            id: id.into(),
            description: description.into(),
            search_queries: vec!["library".into()],
            depends_on: vec![],
        }
    }
    #[test]
    fn binds_declared_roles_independent_of_model_order() {
        let caps = [
            cap("sha256-digest", "SHA-256 digest"),
            cap("text-normalize", "trim text"),
        ];
        let r=bind_explicit_languages("Build a text digest application with a Python text normalization component and a Rust digest component.",&caps).unwrap();
        assert_eq!(r["text-normalize"], "Python");
        assert_eq!(r["sha256-digest"], "Rust");
        assert!(bind_explicit_languages("Use Python and Rust.", &caps).is_err());
    }
    #[test]
    fn refuses_ambiguous_roles() {
        let caps = [
            cap("first", "text processing"),
            cap("second", "text processing"),
        ];
        assert!(
            bind_explicit_languages("A Python text component and a Rust text component.", &caps)
                .is_err()
        );
    }
}
