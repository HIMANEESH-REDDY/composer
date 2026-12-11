//! Transaction-local memoization of successful advisory inspections.
//! No source, authorization or runtime verification is cached.
use std::collections::BTreeMap;

type Key = (String, String, String, String);

pub(crate) struct InspectionCache<V> {
    values: BTreeMap<Key, V>,
    hits: usize,
}
impl<V> Default for InspectionCache<V> {
    fn default() -> Self {
        Self {
            values: BTreeMap::new(),
            hits: 0,
        }
    }
}
impl<V: Clone> InspectionCache<V> {
    pub(crate) fn inspect<E>(
        &mut self,
        (repository, commit, language, entrypoint): (&str, &str, &str, &str),
        fetch: impl FnOnce() -> Result<V, E>,
    ) -> Result<V, E> {
        // Exact spelling is deliberate; no alias can bypass the original
        // validation of a malformed repository, pin or entrypoint.
        let key = (
            repository.to_owned(),
            commit.to_owned(),
            language.to_owned(),
            entrypoint.to_owned(),
        );
        if let Some(hint) = self.values.get(&key) {
            self.hits += 1;
            return Ok(hint.clone());
        }
        let hint = fetch()?;
        // Existing discovery limits keep the normal transaction well below this.
        // At capacity, fetch normally rather than reusing a different identity.
        if self.values.len() < 1024 {
            self.values.insert(key, hint.clone());
        }
        Ok(hint)
    }
    pub(crate) fn hits(&self) -> usize {
        self.hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn identical_pinned_inspections_are_reused_but_distinct_identity_is_not() {
        let mut cache = InspectionCache::default();
        let calls = Cell::new(0);
        let fetch = || {
            calls.set(calls.get() + 1);
            Ok::<_, ()>(42)
        };
        let key = ("https://github.com/a/b.git", "a", "Python", "one.py");
        assert_eq!(cache.inspect(key, fetch), Ok(42));
        assert_eq!(cache.inspect(key, fetch), Ok(42));
        assert_eq!(calls.get(), 1);
        for other in [
            ("https://github.com/a/c.git", "a", "Python", "one.py"),
            ("https://github.com/a/b.git", "b", "Python", "one.py"),
            ("https://github.com/a/b.git", "a", "JavaScript", "one.py"),
            ("https://github.com/a/b.git", "a", "Python", "two.py"),
        ] {
            assert_eq!(cache.inspect(other, fetch), Ok(42));
        }
        assert_eq!(calls.get(), 5);
        assert_eq!(cache.hits(), 1);
        let mut next = InspectionCache::default();
        assert_eq!(next.inspect(key, fetch), Ok(42));
        assert_eq!(calls.get(), 6);
    }

    #[test]
    fn failed_inspection_is_not_cached() {
        let mut cache = InspectionCache::default();
        let key = ("repo", "pin", "Python", "one.py");
        assert_eq!(
            cache.inspect(key, || Err::<u32, _>("transient")),
            Err("transient")
        );
        assert_eq!(cache.inspect(key, || Ok::<_, &str>(7)), Ok(7));
        assert_eq!(
            cache.inspect(key, || panic!("must reuse successful inspection")),
            Ok::<_, &str>(7)
        );
        assert_eq!(cache.hits(), 1);
    }
}
