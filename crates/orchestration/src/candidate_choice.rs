//! Deterministic scheduling of an already-eligible singleton. Never grants admission.
pub(crate) fn choose_singleton_or_else<T: Copy, E>(
    eligible: &[T],
    choose: impl FnOnce() -> Result<(T, bool), E>,
    empty_error: E,
) -> Result<(T, bool), E> {
    match eligible {
        [] => Err(empty_error),
        [only] => Ok((*only, false)),
        _ => choose(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn singleton_selection_skips_provider_and_empty_set_fails_closed() {
        let result = choose_singleton_or_else(&[7usize], || Err("provider unavailable"), "empty");
        assert_eq!(result, Ok((7, false)));
        let result = choose_singleton_or_else::<usize, _>(
            &[],
            || panic!("no model call for empty set"),
            "empty",
        );
        assert_eq!(result, Err("empty"));
    }

    #[test]
    fn ambiguous_selection_retains_advisory_path() {
        let result = choose_singleton_or_else(&[4usize, 8], || Ok((8, true)), "empty");
        assert_eq!(result, Ok((8, true)));
    }
}
