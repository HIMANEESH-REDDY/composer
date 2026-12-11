//! Host-configured bounded Docker workers. No discovery or approval issuance.
//! Docker daemon and host PATH are trusted; image identity is not attestation.
use crate::{PortableAdapterFailure as E, PortableImplementationIdentity, PortableWorkerAdapter};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[path = "isolated_worker_supervisor.rs"]
mod supervisor;

const FLAGS: &[&str] = &[
    "--pull=never",
    "-i",
    "--network=none",
    "--ipc=none",
    "--read-only",
    "--cap-drop=ALL",
    "--security-opt=no-new-privileges",
    "--pids-limit=64",
    "--memory=512m",
    "--cpus=1",
    "--user",
    "65534:65534",
    "--ulimit",
    "nofile=256:256",
    "--log-driver=none",
];
const DEADLINE: Duration = Duration::from_secs(20);
const CONTROL: Duration = Duration::from_secs(10);
static NEXT: AtomicU64 = AtomicU64::new(0);

fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn safe_sibling(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !matches!(
            stem.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

/// An immutable host-owned artifact and reviewed invocation. The scheduler
/// independently verifies the binding and case before calling execute.
pub struct IsolatedWorkerAdapter {
    repository_url: String,
    commit_sha: String,
    image: String,
    executable: String,
    filename: String,
    script: Vec<u8>,
    siblings: BTreeMap<String, Vec<u8>>,
    args: Vec<String>,
    expected_sha256: String,
    measured_input: Option<String>,
    timeout: Duration,
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl IsolatedWorkerAdapter {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        repository_url: String,
        commit_sha: String,
        image: String,
        executable: String,
        filename: String,
        script: Vec<u8>,
        args: Vec<String>,
        expected: &[u8],
    ) -> Result<Self, E> {
        let valid_file = !filename.is_empty()
            && filename.len() <= 64
            && filename
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
            && filename != "."
            && filename != "..";
        if repository_url.is_empty()
            || repository_url.len() > 2048
            || !hex(&commit_sha, 40)
            || !image.strip_prefix("sha256:").is_some_and(|s| hex(s, 64))
            || !matches!(executable.as_str(), "python3" | "node")
            || !valid_file
            || script.is_empty()
            || script.len() > 64 * 1024
            || args.len() > 16
            || args.iter().any(|a| a.len() > 1024 || a.contains('\0'))
            || expected.len() > composer_core::MAX_CAPABILITY_FRAME_BYTES
        {
            return Err(E::Measurement);
        }
        Ok(Self {
            repository_url,
            commit_sha,
            image,
            executable,
            filename,
            script,
            siblings: BTreeMap::new(),
            args,
            expected_sha256: hash(expected),
            measured_input: None,
            timeout: DEADLINE,
        })
    }
    /// Add reviewed flat sibling files. No package installation or discovery.
    pub fn with_sibling_files(mut self, files: Vec<(String, Vec<u8>)>) -> Result<Self, E> {
        if files.len() > 15 {
            return Err(E::Resource);
        }
        if !files.is_empty() && !safe_sibling(&self.filename) {
            return Err(E::Measurement);
        }
        let mut seen = BTreeSet::from([self.filename.to_ascii_lowercase()]);
        let mut total = self.script.len();
        let mut siblings = BTreeMap::new();
        for (name, bytes) in files {
            if !safe_sibling(&name) || !seen.insert(name.to_ascii_lowercase()) {
                return Err(E::Measurement);
            }
            total = total.checked_add(bytes.len()).ok_or(E::Resource)?;
            if bytes.len() > 64 * 1024 || total > 512 * 1024 {
                return Err(E::Resource);
            }
            siblings.insert(name, bytes);
        }
        self.siblings = siblings;
        self.measured_input = None;
        Ok(self)
    }

    fn dependency_identity(&self) -> Result<String, E> {
        if self.siblings.is_empty() {
            return Ok(hash(b"composer-single-file-no-staged-dependencies-v1"));
        }
        let manifest: BTreeMap<_, _> = self
            .siblings
            .iter()
            .map(|(name, bytes)| (name, hash(bytes)))
            .collect();
        let encoded = serde_json::to_vec(&("composer-flat-worker-dependencies-v1", manifest))
            .map_err(|_| E::Measurement)?;
        Ok(hash(&encoded))
    }

    /// A shorter reviewed deadline is included in the binding identity.
    pub fn with_timeout(mut self, timeout: Duration) -> Result<Self, E> {
        if timeout.is_zero()
            || timeout > DEADLINE
            || !timeout.subsec_nanos().is_multiple_of(1_000_000)
        {
            return Err(E::Measurement);
        }
        self.timeout = timeout;
        self.measured_input = None;
        Ok(self)
    }
    /// Match the adapter's actual bounded policy to a reviewed contract.
    /// Duration refers to worker execution, excluding Docker control calls.
    pub(crate) fn check_contract(
        &self,
        runtime: &composer_core::RuntimeRequirements,
        expected: &[u8],
    ) -> Result<(), E> {
        use composer_core::{NetworkRequirement, StorageRequirement};
        if runtime.network != NetworkRequirement::None
            || runtime.storage != StorageRequirement::None
            || runtime
                .minimum_memory_bytes
                .is_some_and(|n| n > 512 * 1024 * 1024)
            || runtime
                .maximum_duration_ms
                .is_some_and(|n| u128::from(n) < self.timeout.as_millis())
            || hash(expected) != self.expected_sha256
        {
            return Err(E::Measurement);
        }
        Ok(())
    }

    fn inspect_image(&self) -> Result<(), E> {
        let out = supervisor::run(
            Command::new("docker").args(["image", "inspect", "--format", "{{.Id}}", &self.image]),
            &[],
            CONTROL,
        )
        .map_err(|_| E::Measurement)?;
        if !out.status.success()
            || !out.stderr.is_empty()
            || std::str::from_utf8(&out.stdout)
                .map_err(|_| E::Measurement)?
                .trim()
                != self.image
        {
            return Err(E::Measurement);
        }
        Ok(())
    }
    fn cleanup(id: &str) -> Result<(), E> {
        let removed = supervisor::run(
            Command::new("docker").args(["container", "rm", "-f", id]),
            &[],
            CONTROL,
        )
        .map_err(|_| E::Execution)?;
        if !removed.status.success() {
            return Err(E::Execution);
        }
        let filter = format!("id={id}");
        let out = supervisor::run(
            Command::new("docker").args([
                "container",
                "ls",
                "-a",
                "--no-trunc",
                "--filter",
                &filter,
                "--format",
                "{{.ID}}",
            ]),
            &[],
            CONTROL,
        )
        .map_err(|_| E::Execution)?;
        if !out.status.success() || !out.stdout.is_empty() || !out.stderr.is_empty() {
            return Err(E::Execution);
        }
        Ok(())
    }
}
impl PortableWorkerAdapter for IsolatedWorkerAdapter {
    fn measure(&mut self, input: &[u8]) -> Result<PortableImplementationIdentity, E> {
        self.measured_input = None;
        if input.len() > composer_core::MAX_CAPABILITY_FRAME_BYTES {
            return Err(E::Resource);
        }
        self.inspect_image()?;
        let input_hash = hash(input);
        let declaration = serde_json::to_vec(&serde_json::json!({
            "domain": "composer-isolated-single-file-worker-v1",
            "script": self.filename, "script_sha256": hash(&self.script),
            "entrypoint": self.executable, "args": self.args, "flags": FLAGS,
            "timeout_ms": self.timeout.as_millis() as u64,
            "reviewed_input_sha256": input_hash, "reviewed_output_sha256": self.expected_sha256
        }))
        .map_err(|_| E::Measurement)?;
        self.measured_input = Some(input_hash);
        Ok(PortableImplementationIdentity {
            repository_url: self.repository_url.clone(),
            commit_sha: self.commit_sha.clone(),
            implementation_sha256: hash(&declaration),
            runtime_sha256: self
                .image
                .strip_prefix("sha256:")
                .ok_or(E::Measurement)?
                .into(),
            dependencies_sha256: self.dependency_identity()?,
        })
    }
    fn execute(&mut self, input: &[u8]) -> Result<Vec<u8>, E> {
        if input.len() > composer_core::MAX_CAPABILITY_FRAME_BYTES {
            return Err(E::Resource);
        }
        if self.measured_input.take().as_deref() != Some(hash(input).as_str()) {
            return Err(E::Measurement);
        }
        self.inspect_image()?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| E::Execution)?
            .as_nanos();
        let name = format!(
            "composer-isolated-{}-{now}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let root = std::env::temp_dir().join(&name);
        fs::create_dir(&root).map_err(|_| E::Execution)?;
        let scratch = Scratch(root);
        let path = scratch.0.join(&self.filename);
        fs::write(&path, &self.script).map_err(|_| E::Execution)?;
        let host = path.to_str().ok_or(E::Execution)?;
        if host.contains(',') || host.contains('"') || host.contains('\n') || host.contains('\r') {
            return Err(E::Execution);
        }
        let target = format!("/worker/{}", self.filename);
        let mount = format!("type=bind,source={host},target={target},readonly");
        let mut command = Command::new("docker");
        command
            .arg("create")
            .args(FLAGS)
            .args(["--name", &name, "--mount", &mount]);
        for (filename, bytes) in &self.siblings {
            let path = scratch.0.join(filename);
            fs::write(&path, bytes).map_err(|_| E::Execution)?;
            let host = path.to_str().ok_or(E::Execution)?;
            let mount = format!("type=bind,source={host},target=/worker/{filename},readonly");
            command.args(["--mount", &mount]);
        }
        command
            .args(["--entrypoint", &self.executable, &self.image, &target])
            .args(&self.args);
        let created = supervisor::run(&mut command, &[], CONTROL);
        let id = created
            .ok()
            .filter(|o| o.status.success() && o.stderr.is_empty())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| hex(s, 64));
        let Some(id) = id else {
            // An ambiguous create is never treated as successful cleanup.
            let _ = supervisor::run(
                Command::new("docker").args(["container", "rm", "-f", &name]),
                &[],
                CONTROL,
            );
            return Err(E::Execution);
        };
        let result = supervisor::run(
            Command::new("docker").args(["start", "-a", "-i", &id]),
            input,
            self.timeout,
        );
        Self::cleanup(&id)?;
        let output = result.map_err(|e| match e {
            supervisor::Failure::InputLimit
            | supervisor::Failure::StdoutLimit
            | supervisor::Failure::StderrLimit
            | supervisor::Failure::Deadline => E::Resource,
            _ => E::Execution,
        })?;
        if !output.status.success() || !output.stderr.is_empty() {
            return Err(E::Execution);
        }
        Ok(output.stdout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn adapter(
        image: &str,
        executable: &str,
        filename: &str,
        script: Vec<u8>,
    ) -> Result<IsolatedWorkerAdapter, E> {
        IsolatedWorkerAdapter::new(
            "https://example.invalid/source".into(),
            "a".repeat(40),
            image.into(),
            executable.into(),
            filename.into(),
            script,
            vec![],
            b"expected",
        )
    }
    #[test]
    fn rejects_unpinned_image_unsupported_runtime_and_unsafe_path() {
        let image = format!("sha256:{}", "a".repeat(64));
        assert!(adapter("python:latest", "python3", "x.py", vec![1]).is_err());
        assert!(adapter(&image, "sh", "x.py", vec![1]).is_err());
        assert!(adapter(&image, "python3", "../x.py", vec![1]).is_err());
        assert!(adapter(&image, "python3", "x.py", vec![0; 65537]).is_err());
    }
    #[test]
    fn refuses_execution_before_measurement_without_starting_docker() {
        let mut a = adapter(
            &format!("sha256:{}", "a".repeat(64)),
            "python3",
            "x.py",
            vec![1],
        )
        .unwrap();
        assert_eq!(a.execute(b"input"), Err(E::Measurement));
    }
    #[test]
    fn sibling_manifest_is_order_independent_and_content_bound() {
        let make = || {
            adapter(
                &format!("sha256:{}", "a".repeat(64)),
                "python3",
                "x.py",
                vec![1],
            )
            .unwrap()
        };
        let a = make()
            .with_sibling_files(vec![("a.py".into(), vec![1]), ("b.py".into(), vec![2])])
            .unwrap();
        let b = make()
            .with_sibling_files(vec![("b.py".into(), vec![2]), ("a.py".into(), vec![1])])
            .unwrap();
        let c = make()
            .with_sibling_files(vec![("a.py".into(), vec![3]), ("b.py".into(), vec![2])])
            .unwrap();
        assert_eq!(
            a.dependency_identity().unwrap(),
            b.dependency_identity().unwrap()
        );
        assert_ne!(
            a.dependency_identity().unwrap(),
            c.dependency_identity().unwrap()
        );
        assert_ne!(
            a.dependency_identity().unwrap(),
            make().dependency_identity().unwrap()
        );
    }

    #[test]
    fn sibling_manifest_rejects_unsafe_collisions_and_limits() {
        let make = || {
            adapter(
                &format!("sha256:{}", "a".repeat(64)),
                "python3",
                "x.py",
                vec![1],
            )
            .unwrap()
        };
        for name in ["../x.py", "X.PY", "CON.py", "a.", "a/b.py", "a,b.py"] {
            assert!(
                make()
                    .with_sibling_files(vec![(name.into(), vec![1])])
                    .is_err()
            );
        }
        assert!(
            make()
                .with_sibling_files(vec![("a.py".into(), vec![]), ("A.py".into(), vec![])])
                .is_err()
        );
        assert!(
            make()
                .with_sibling_files(vec![("a.py".into(), vec![0; 65537])])
                .is_err()
        );
        assert!(
            make()
                .with_sibling_files((0..16).map(|n| (format!("f{n}.py"), vec![1])).collect())
                .is_err()
        );
        assert!(
            make()
                .with_sibling_files(
                    (0..8)
                        .map(|n| (format!("f{n}.py"), vec![0; 65536]))
                        .collect()
                )
                .is_err()
        );
    }
}
