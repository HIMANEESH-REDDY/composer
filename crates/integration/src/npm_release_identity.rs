pub(crate) fn matches_release(
    name: &str,
    version: &str,
    entry: &str,
    pinned_name: Option<&str>,
    pinned_version: Option<&str>,
    pinned_entry: Option<&str>,
) -> bool {
    pinned_name == Some(name)
        && pinned_version == Some(version)
        && pinned_entry.unwrap_or("index.js").trim_start_matches("./") == entry
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_mismatched_or_missing_pinned_manifest_identity() {
        assert!(!matches_release(
            "sample",
            "2.0.0",
            "index.js",
            Some("sample"),
            Some("1.0.0"),
            Some("index.js")
        ));
        assert!(!matches_release(
            "sample",
            "2.0.0",
            "index.js",
            Some("other"),
            Some("2.0.0"),
            None
        ));
        assert!(!matches_release(
            "sample",
            "2.0.0",
            "index.js",
            Some("sample"),
            None,
            None
        ));
        assert!(!matches_release(
            "sample",
            "2.0.0",
            "index.js",
            Some("sample"),
            Some("2.0.0"),
            Some("main.js")
        ));
        assert!(matches_release(
            "sample",
            "2.0.0",
            "index.js",
            Some("sample"),
            Some("2.0.0"),
            Some("./index.js")
        ));
        assert!(matches_release(
            "sample",
            "2.0.0",
            "index.js",
            Some("sample"),
            Some("2.0.0"),
            None
        ));
    }
}

/// Select a unique immutable tag commit; a tag is never execution approval.
pub(crate) fn unique_release_tag(pins: &[String]) -> Option<String> {
    let first = pins.first()?;
    if pins.iter().any(|p| {
        p.len() != 40 || !p.bytes().all(|b| b.is_ascii_hexdigit()) || !p.eq_ignore_ascii_case(first)
    }) {
        return None;
    }
    Some(first.to_ascii_lowercase())
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    #[test]
    fn rejects_ambiguous_or_invalid_release_tag_pins() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        assert_eq!(unique_release_tag(&[a.clone(), b]), None);
        assert_eq!(unique_release_tag(&["not-a-pin".into()]), None);
        assert_eq!(unique_release_tag(&[]), None);
        assert_eq!(
            unique_release_tag(&[a.clone(), a.to_ascii_uppercase()]),
            Some(a.clone())
        );
        assert_eq!(unique_release_tag(std::slice::from_ref(&a)), Some(a));
    }
}
