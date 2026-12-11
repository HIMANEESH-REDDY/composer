pub(crate) fn enough_distinct_repositories<'a>(
    repositories: impl Iterator<Item = &'a str>,
) -> bool {
    repositories
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        >= 3
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiple_modules_of_one_repository_do_not_satisfy_search_diversity() {
        assert!(!enough_distinct_repositories(["a", "a", "a"].into_iter()));
        assert!(!enough_distinct_repositories(["a", "b", "a"].into_iter()));
        assert!(enough_distinct_repositories(["a", "b", "c"].into_iter()));
    }
}
