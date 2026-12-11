//! Local, advisory engineering history. Never substitutes for verification.
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) struct EngineeringMemory {
    root: PathBuf,
}
impl EngineeringMemory {
    pub(crate) fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        if !fs::symlink_metadata(root)?.file_type().is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "memory must be a directory",
            ));
        }
        Ok(Self {
            root: root.to_owned(),
        })
    }
    fn marker(&self, plan: &str, decision: &str, binding: &str, success: bool) -> PathBuf {
        let mut hash = Sha256::new();
        for value in [plan, decision, binding] {
            hash.update((value.len() as u64).to_be_bytes());
            hash.update(value.as_bytes());
        }
        self.root.join(format!(
            "{:x}.{}",
            hash.finalize(),
            if success { "verified" } else { "retryable" }
        ))
    }
    fn exists(&self, plan: &str, decision: &str, binding: &str, success: bool) -> bool {
        fs::symlink_metadata(self.marker(plan, decision, binding, success))
            .is_ok_and(|m| m.file_type().is_file() && m.len() == 0)
    }
    pub(crate) fn score(&self, plan: &str, decision: &str, binding: &str) -> i8 {
        i8::from(self.exists(plan, decision, binding, true))
            - i8::from(self.exists(plan, decision, binding, false))
    }
    pub(crate) fn record(&self, plan: &str, decision: &str, binding: &str, success: bool) {
        let path = self.marker(plan, decision, binding, success);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => eprintln!("warning: engineering memory marker could not be saved"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persists_scoped_advice_without_raw_payloads() {
        let root = std::env::temp_dir().join(format!(
            "composer-memory-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let m = EngineeringMemory::open(&root).unwrap();
        assert_eq!(m.score("p", "d", "a"), 0);
        m.record("p", "d", "a", true);
        m.record("p", "d", "b", false);
        m.record("p", "d", "a", true);
        let m = EngineeringMemory::open(&root).unwrap();
        assert_eq!(m.score("p", "d", "a"), 1);
        assert_eq!(m.score("p", "d", "b"), -1);
        assert_eq!(m.score("other", "d", "a"), 0);
        assert_eq!(m.score("p", "other", "a"), 0);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        m.record("p", "d", "a", false);
        assert_eq!(m.score("p", "d", "a"), 0);
        fs::remove_dir_all(root).unwrap();
    }
}
