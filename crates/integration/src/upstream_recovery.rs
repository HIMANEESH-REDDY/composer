//! Bounded fallback across independently reviewed upstream package candidates.
//! Relies on Cargo's existing registry and resolution, never regenerates algorithms.
//! Each attempt invokes the existing offline Docker verifier, not host execution.
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
};

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{UpstreamCrateOptions, VerifiedRustError, verify_upstream_crate};

const MAX_CANDIDATES: usize = 5;
const MAX_ATTEMPTS: usize = 10;
const MAX_VERSIONS_PER_CANDIDATE: usize = 3;
const RECOVERY_EVIDENCE: &str = "composer-recovery-evidence.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamRecoveryCandidate {
    pub package: String,
    /// Exact release, semver constraint (e.g. ^0.11), or latest *cached* stable.
    pub version_requirement: String,
    /// Public API path relative to this published crate, e.g. str::jaro.
    pub public_symbol: String,
    /// Independently reviewed origin metadata (not cryptographically linked to .crate).
    pub upstream_repository: String,
    pub upstream_commit: String,
}

#[derive(Debug, Clone)]
pub struct UpstreamRecoveryOptions {
    pub target_root: PathBuf,
    pub output_root: PathBuf,
    pub target_alias: String,
    pub contract_test: PathBuf,
    pub registry_cache: PathBuf,
    pub candidates: Vec<UpstreamRecoveryCandidate>,
    pub reviewed_archive_pins: Option<std::collections::BTreeMap<String, String>>,
    pub strict_closure: bool,
    pub target_member: Option<String>,
    pub strict_git_cache: Option<PathBuf>,
    pub strict_git_pins: std::collections::BTreeMap<String, String>,
    pub disable_default_features: bool,
    pub macro_contract: bool,
    pub target_signature: Option<String>,
    pub license_reviewed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpstreamRecoveryAttempt {
    pub package: String,
    pub version: Option<String>,
    pub public_symbol: String,
    pub isolated_dependency: bool,
    pub status: String,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpstreamRecoveryResult {
    pub completed: bool,
    pub output_root: Option<PathBuf>,
    pub selected_package: Option<String>,
    pub selected_version: Option<String>,
    pub selected_symbol: Option<String>,
    pub tests_passed: bool,
    pub original_target_unchanged: bool,
    pub attempts: Vec<UpstreamRecoveryAttempt>,
    pub evidence_path: Option<PathBuf>,
    pub limitation: String,
}

impl UpstreamRecoveryResult {
    /// Only a fully rejected, unpublished pool of behavioral failures may
    /// request another independently reviewed pool. Diagnostics never prove success.
    pub fn behavioral_pool_exhausted(&self) -> bool {
        !self.completed
            && !self.tests_passed
            && self.original_target_unchanged
            && self.output_root.is_none()
            && self.evidence_path.is_none()
            && !self.attempts.is_empty()
            && self.attempts.iter().all(|a| {
                a.status == "rejected"
                    && a.explanation
                        .starts_with("docker_verification: behavioral_failure_reported: ")
            })
    }
}

fn version_constraint(input: &str) -> Result<VersionReq, VerifiedRustError> {
    if input == "latest" {
        return Ok(VersionReq::STAR);
    }
    if let Ok(version) = Version::parse(input) {
        return VersionReq::parse(&format!("={version}"))
            .map_err(|err| VerifiedRustError::Dependency(format!("invalid exact version: {err}")));
    }
    VersionReq::parse(input)
        .map_err(|err| VerifiedRustError::Dependency(format!("invalid semver range: {err}")))
}

fn registry_versions(cache: &Path, package: &str) -> Result<Vec<Version>, VerifiedRustError> {
    if package.is_empty()
        || package.len() > 64
        || !package.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
        })
    {
        return Err(VerifiedRustError::Unsafe("invalid registry package".into()));
    }
    let dir = cache.join("cache");
    let meta = fs::symlink_metadata(&dir).map_err(|_| {
        VerifiedRustError::Dependency("Cargo registry cache/cache is not provisioned".into())
    })?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(VerifiedRustError::Unsafe(
            "Cargo cache directory must be regular".into(),
        ));
    }
    let mut versions = BTreeSet::new();
    let registries = fs::read_dir(&dir)?.collect::<Result<Vec<_>, _>>()?;
    if registries.len() > 16 {
        return Err(VerifiedRustError::Unsafe(
            "too many registry cache roots".into(),
        ));
    }
    let prefix = format!("{package}-");
    for registry in registries {
        let name = registry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("index.crates.io-") || !registry.file_type()?.is_dir() {
            continue;
        }
        let entries = fs::read_dir(registry.path())?.collect::<Result<Vec<_>, _>>()?;
        if entries.len() > 30000 {
            return Err(VerifiedRustError::Unsafe(
                "Cargo cache entry limit exceeded".into(),
            ));
        }
        for entry in entries {
            let filename = entry.file_name().to_string_lossy().into_owned();
            let Some(version_string) = filename
                .strip_prefix(&prefix)
                .and_then(|v| v.strip_suffix(".crate"))
            else {
                continue;
            };
            if !entry.file_type()?.is_file() {
                continue;
            }
            if let Ok(version) = Version::parse(version_string)
                && version.pre.is_empty()
            {
                versions.insert(version);
            }
        }
    }
    let mut versions = versions.into_iter().collect::<Vec<_>>();
    versions.reverse();
    Ok(versions)
}

pub(crate) fn existing_dependency_keys(
    target: &Path,
) -> Result<BTreeSet<String>, VerifiedRustError> {
    let cargo: toml::Value = toml::from_str(&fs::read_to_string(target.join("Cargo.toml"))?)
        .map_err(|err| VerifiedRustError::Toml(err.to_string()))?;
    let mut keys = BTreeSet::new();
    let mut collect = |manifest: &toml::Value| {
        for group in ["dependencies", "build-dependencies", "dev-dependencies"] {
            if let Some(table) = manifest.get(group).and_then(toml::Value::as_table) {
                keys.extend(table.keys().cloned());
            }
        }
    };
    collect(&cargo);
    if let Some(targets) = cargo.get("target").and_then(toml::Value::as_table) {
        for target in targets.values() {
            collect(target);
        }
    }
    Ok(keys)
}

/// Preserve every existing dependency key, including namespaced aliases.
/// A collision with composer_<package> is not a reason to abandon a valid
/// upstream candidate: choose a bounded, deterministic unused alias.
pub(crate) fn isolation_alias(
    package: &str,
    existing: &BTreeSet<String>,
) -> Result<Option<String>, VerifiedRustError> {
    // Cargo exposes hyphenated dependency keys as underscored Rust crate
    // names. Reserve both spellings rather than creating duplicate imports.
    let occupied = |name: &str| {
        let normalized = name.replace('-', "_");
        existing
            .iter()
            .any(|key| key.replace('-', "_") == normalized)
    };
    if !occupied(package) {
        return Ok(None);
    }
    let prefix = format!("composer_{}", package.replace('-', "_"));
    for index in 0..=MAX_ATTEMPTS {
        let suffix = if index == 0 {
            String::new()
        } else {
            format!("_{}", index + 1)
        };
        let stem = prefix.chars().take(64 - suffix.len()).collect::<String>();
        let alias = format!("{stem}{suffix}");
        if alias != package && !occupied(&alias) {
            return Ok(Some(alias));
        }
    }
    Err(VerifiedRustError::Dependency(
        "no free namespaced Cargo dependency alias within recovery limit".into(),
    ))
}

/// Give each independently reviewed source one chance before retrying older
/// versions of a source. This avoids starving later sources under the global
/// bounded attempt budget.
fn fair_version_schedule(plans: &[Vec<Version>]) -> Vec<(usize, Version)> {
    let mut schedule = Vec::new();
    for version_index in 0..MAX_VERSIONS_PER_CANDIDATE {
        for (candidate_index, versions) in plans.iter().enumerate() {
            if let Some(version) = versions.get(version_index) {
                schedule.push((candidate_index, version.clone()));
            }
        }
    }
    schedule
}

/// Overlapping semver ranges must not spend the retry budget on the same
/// reviewed implementation. Preserve the first occurrence and fair ordering.
fn unique_attempt_schedule(
    candidates: &[UpstreamRecoveryCandidate],
    plans: &[Vec<Version>],
) -> Vec<(usize, Version)> {
    let mut seen = BTreeSet::new();
    fair_version_schedule(plans)
        .into_iter()
        .filter(|(index, version)| {
            let candidate = &candidates[*index];
            seen.insert((
                candidate.package.as_str(),
                version.clone(),
                candidate.public_symbol.as_str(),
                candidate.upstream_repository.as_str(),
                candidate.upstream_commit.as_str(),
            ))
        })
        .collect()
}

fn short_error(err: &VerifiedRustError) -> String {
    let kind = match err {
        VerifiedRustError::Docker(_) => "docker_verification",
        VerifiedRustError::Dependency(_) => "dependency_constraint",
        VerifiedRustError::Unsafe(_) => "safety_gate",
        _ => "integration_gate",
    };
    let raw = err.to_string();
    // Prefer the actual failure evidence over a prefix that may contain
    // successful tests from earlier test binaries. Logs are untrusted text;
    // these labels describe observed output, never authorize publication.
    if let VerifiedRustError::Docker(message) = err {
        if let Some(line) = message
            .lines()
            .find(|line| line.trim_start().starts_with("test result: FAILED."))
        {
            let diagnostic = raw
                .lines()
                .find(|line| {
                    line.contains("assertion failed")
                        || line.contains("assertion `left == right` failed")
                })
                .unwrap_or("");
            return format!(
                "{kind}: behavioral_failure_reported: {} | {}",
                line.chars().take(180).collect::<String>(),
                diagnostic.chars().take(160).collect::<String>()
            );
        }
        if let Some(line) = message
            .lines()
            .find(|line| line.trim_start().starts_with("error[E"))
            .or_else(|| {
                message.lines().find(|line| {
                    let line = line.trim_start();
                    line.starts_with("error: ") && !line.starts_with("error: could not compile")
                })
            })
            .or_else(|| {
                message
                    .lines()
                    .find(|line| line.starts_with("error: could not compile"))
            })
        {
            return format!(
                "{kind}: compilation_failure_reported: {}",
                line.chars().take(300).collect::<String>()
            );
        }
    }
    let summary = raw.chars().take(360).collect::<String>();
    format!("{kind}: {summary}")
}

fn version_plan(
    options: &UpstreamRecoveryOptions,
    candidate: &UpstreamRecoveryCandidate,
) -> Result<Vec<Version>, VerifiedRustError> {
    let req = version_constraint(&candidate.version_requirement)?;
    let versions = registry_versions(&options.registry_cache, &candidate.package)?;
    let matches = versions
        .into_iter()
        .filter(|version| req.matches(version))
        .filter(|version| {
            options
                .reviewed_archive_pins
                .as_ref()
                .is_none_or(|pins| pins.contains_key(&format!("{}@{}", candidate.package, version)))
        })
        .take(MAX_VERSIONS_PER_CANDIDATE)
        .collect::<Vec<_>>();
    if matches.is_empty() {
        return Err(VerifiedRustError::Dependency(format!(
            "no eligible stable, pre-cached and (when required) reviewed crates.io release matches {} {} (no network fetch attempted)",
            candidate.package, candidate.version_requirement
        )));
    }
    Ok(matches)
}

/// Try alternatives in stated preference order. All source and license review
/// is explicit, and no candidate may change the original target. A failed
/// behavioral assertion rejects that upstream before another is tried.
/// Incompatible existing versions may coexist via a namespaced Cargo alias.
/// This does not search GitHub itself: inputs are curated third-party candidates.
pub fn recover_upstream_crate(
    options: &UpstreamRecoveryOptions,
) -> Result<UpstreamRecoveryResult, VerifiedRustError> {
    if !options.license_reviewed {
        return Err(VerifiedRustError::ReviewRequired);
    }
    if !(1..=MAX_CANDIDATES).contains(&options.candidates.len()) {
        return Err(VerifiedRustError::Unsafe(
            "provide 1-5 independently reviewed upstream candidates".into(),
        ));
    }
    if options.output_root.exists() {
        return Err(VerifiedRustError::OutputExists(options.output_root.clone()));
    }
    if !matches!(
        options.output_root.components().next_back(),
        Some(Component::Normal(_))
    ) {
        return Err(VerifiedRustError::Unsafe(
            "recovery output must be a new normal directory".into(),
        ));
    }
    let original = options.target_root.canonicalize()?;
    let parent = options
        .output_root
        .parent()
        .ok_or_else(|| VerifiedRustError::Unsafe("output parent required".into()))?
        .canonicalize()?;
    let name = options
        .output_root
        .file_name()
        .ok_or_else(|| VerifiedRustError::Unsafe("output name required".into()))?;
    let final_output = parent.join(name);
    if final_output.starts_with(&original) || original.starts_with(&final_output) {
        return Err(VerifiedRustError::Unsafe(
            "output must not overlap original target".into(),
        ));
    }
    // Fail early for invalid target-owned contracts, rather than classifying
    // them as unsuccessful implementations during candidate fallback.
    let layout = crate::strict_workspace::StrictWorkspace::load(
        &original,
        options.target_member.as_deref(),
    )?;
    crate::reviewed::validate_contract_test_kind(
        &layout.target_dir,
        &options.contract_test,
        &options.target_alias,
        options.macro_contract,
    )?;

    let existing_keys = existing_dependency_keys(&layout.target_dir)?;
    let target_manifest: toml::Value =
        toml::from_str(&fs::read_to_string(layout.target_dir.join("Cargo.toml"))?)
            .map_err(|e| VerifiedRustError::Toml(e.to_string()))?;

    let mut attempts = Vec::new();
    let mut version_plans = vec![Vec::new(); options.candidates.len()];
    for (index, candidate) in options.candidates.iter().enumerate() {
        match version_plan(options, candidate) {
            Ok(versions) => version_plans[index] = versions,
            Err(err) => attempts.push(UpstreamRecoveryAttempt {
                package: candidate.package.clone(),
                version: None,
                public_symbol: candidate.public_symbol.clone(),
                isolated_dependency: false,
                status: "unavailable_or_invalid_candidate".into(),
                explanation: short_error(&err),
            }),
        }
    }

    for (candidate_index, version) in unique_attempt_schedule(&options.candidates, &version_plans) {
        if attempts.len() >= MAX_ATTEMPTS {
            break;
        }
        let candidate = &options.candidates[candidate_index];
        let expected_archive_sha256 = match &options.reviewed_archive_pins {
            None => None,
            Some(pins) => Some(
                pins.get(&format!("{}@{}", candidate.package, version))
                    .cloned()
                    .ok_or_else(|| {
                        VerifiedRustError::Unsafe("missing mandatory reviewed archive pin".into())
                    })?,
            ),
        };
        let reusable = if options.strict_closure && expected_archive_sha256.is_some() {
            target_manifest
                .get("dependencies")
                .and_then(toml::Value::as_table)
                .and_then(|deps| {
                    deps.iter()
                        .find(|(key, value)| {
                            (*key == &candidate.package || key.starts_with("composer_"))
                                && crate::upstream_crate::exact_dependency_matches(
                                    value,
                                    key,
                                    &candidate.package,
                                    &version.to_string(),
                                    options.disable_default_features,
                                )
                        })
                        .map(|(key, _)| key.clone())
                })
        } else {
            None
        };
        let alias = match reusable.as_ref() {
            Some(key) if key == &candidate.package => None,
            Some(key) => Some(key.clone()),
            None => match isolation_alias(&candidate.package, &existing_keys) {
                Ok(alias) => alias,
                Err(err) => {
                    // Alias exhaustion is specific to this candidate. Record it
                    // and keep independent reviewed alternatives eligible.
                    attempts.push(UpstreamRecoveryAttempt {
                        package: candidate.package.clone(),
                        version: Some(version.to_string()),
                        public_symbol: candidate.public_symbol.clone(),
                        isolated_dependency: false,
                        status: "rejected".into(),
                        explanation: short_error(&err),
                    });
                    continue;
                }
            },
        };
        let conflict = reusable.is_none() && alias.is_some();
        let scratch = parent.join(format!(".composer-recovery-{}.tmp", Uuid::new_v4()));
        let result = verify_upstream_crate(&UpstreamCrateOptions {
            target_root: original.clone(),
            output_root: scratch.clone(),
            package: candidate.package.clone(),
            version: version.to_string(),
            public_symbol: candidate.public_symbol.clone(),
            target_alias: options.target_alias.clone(),
            dependency_alias: alias.clone(),
            expected_archive_sha256,
            strict_closure_pins: if options.strict_closure {
                Some(options.reviewed_archive_pins.clone().ok_or_else(|| {
                    VerifiedRustError::Unsafe("strict closure requires review pins".into())
                })?)
            } else {
                None
            },
            target_member: options.target_member.clone(),
            strict_git_cache: options.strict_git_cache.clone(),
            strict_git_pins: options.strict_git_pins.clone(),
            disable_default_features: options.disable_default_features,
            macro_contract: options.macro_contract,
            target_signature: options.target_signature.clone(),
            contract_test: options.contract_test.clone(),
            registry_cache: options.registry_cache.clone(),
            upstream_repository: candidate.upstream_repository.clone(),
            upstream_commit: candidate.upstream_commit.clone(),
            license_reviewed: true,
        });
        match result {
            Ok(verified) => {
                attempts.push(UpstreamRecoveryAttempt {
                    package: candidate.package.clone(),
                    version: Some(version.to_string()),
                    public_symbol: candidate.public_symbol.clone(),
                    isolated_dependency: conflict,
                    status: "verified".into(),
                    explanation:
                        "Independent target tests and Cargo lockfile verified in offline Docker"
                            .into(),
                });
                let proof_path = scratch.join(RECOVERY_EVIDENCE);
                let proof = serde_json::json!({
                    "schema_version": 1,
                    "selected_package": candidate.package,
                    "selected_version": version.to_string(),
                    "selected_symbol": candidate.public_symbol,
                    "isolated_dependency": conflict,
                    "default_features_disabled": options.disable_default_features,
                    "macro_contract": options.macro_contract,
                    "registry_checksum": verified.registry_checksum,
                    "reviewed_archive_verified": verified.reviewed_archive_verified,
                    "attempts": attempts,
                    "network_disabled": true,
                    "target_unchanged": true,
                    "source_repository_claimed": candidate.upstream_repository,
                    "source_commit_claimed": candidate.upstream_commit,
                    "provenance_commit_matched_to_registry_artifact": false,
                    "tests_passed": true,
                });
                if let Err(err) = fs::write(&proof_path, serde_json::to_vec_pretty(&proof)?) {
                    let _ = fs::remove_dir_all(&scratch);
                    return Err(err.into());
                }
                if let Err(err) = fs::rename(&scratch, &final_output) {
                    let _ = fs::remove_dir_all(&scratch);
                    return Err(err.into());
                }
                return Ok(UpstreamRecoveryResult {
                        completed: true,
                        output_root: Some(final_output.clone()),
                        selected_package: Some(candidate.package.clone()),
                        selected_version: Some(version.to_string()),
                        selected_symbol: Some(candidate.public_symbol.clone()),
                        tests_passed: true,
                        original_target_unchanged: true,
                        attempts,
                        evidence_path: Some(final_output.join(RECOVERY_EVIDENCE)),
                        limitation: "Candidates require independent review; no online repository discovery or provenance matching. Docker is not VM isolation.".into(),
                    });
            }
            Err(err) => {
                // verify_upstream_crate publishes scratch only after tests
                // pass. Defend against partial artifacts anyway.
                let _ = fs::remove_dir_all(&scratch);
                attempts.push(UpstreamRecoveryAttempt {
                    package: candidate.package.clone(),
                    version: Some(version.to_string()),
                    public_symbol: candidate.public_symbol.clone(),
                    isolated_dependency: conflict,
                    status: "rejected".into(),
                    explanation: short_error(&err),
                });
            }
        }
    }
    Ok(UpstreamRecoveryResult {
        completed: false,
        output_root: None,
        selected_package: None,
        selected_version: None,
        selected_symbol: None,
        tests_passed: false,
        original_target_unchanged: true,
        attempts,
        evidence_path: None,
        limitation: "No reviewed, cached alternative passed independent tests; original target untouched. Candidate discovery and provenance matching remain external.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejection_summary_preserves_reported_failure_not_prior_success() {
        let noisy = format!(
            "{}\ntest result: FAILED. 0 passed; 1 failed\nassertion failed: expected behavior",
            "prior test passed\n".repeat(60)
        );
        let result = short_error(&VerifiedRustError::Docker(noisy));
        assert!(result.contains("behavioral_failure_reported"));
        assert!(result.contains("assertion failed"));
        assert!(
            short_error(&VerifiedRustError::Docker(
                "error[E0277]: trait bound not satisfied".into()
            ))
            .contains("compilation_failure_reported")
        );
        assert!(
            !short_error(&VerifiedRustError::Docker(
                "container could not start".into()
            ))
            .contains("behavioral_failure_reported")
        );
    }

    #[test]
    fn resolves_newest_cached_stable_version_and_semver_range() {
        let base = std::env::temp_dir().join(format!("composer-cache-{}", Uuid::new_v4()));
        let cache = base.join("cache/index.crates.io-test");
        fs::create_dir_all(&cache).unwrap();
        for name in [
            "strsim-0.10.0.crate",
            "strsim-0.11.0.crate",
            "strsim-0.11.1.crate",
            "strsim-0.12.0-alpha.1.crate",
            "unrelated-9.9.9.crate",
        ] {
            fs::write(cache.join(name), b"fixture").unwrap();
        }
        let versions = registry_versions(&base, "strsim").unwrap();
        assert_eq!(versions[0], Version::parse("0.11.1").unwrap());
        assert_eq!(versions.len(), 3);
        let req = version_constraint("^0.11").unwrap();
        assert_eq!(
            versions
                .into_iter()
                .filter(|v| req.matches(v))
                .collect::<Vec<_>>(),
            vec![
                Version::parse("0.11.1").unwrap(),
                Version::parse("0.11.0").unwrap()
            ],
        );
        let exact = version_constraint("0.11.1").unwrap();
        assert!(!exact.matches(&Version::parse("0.11.0").unwrap()));
        assert!(
            version_constraint("latest")
                .unwrap()
                .matches(&Version::parse("0.11.1").unwrap())
        );
        assert!(version_constraint("not a version!").is_err());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn bounded_recovery_gives_independent_candidates_a_fair_chance() {
        let plans = (0..MAX_CANDIDATES)
            .map(|_| {
                ["1.3.0", "1.2.0", "1.1.0"]
                    .iter()
                    .map(|v| Version::parse(v).unwrap())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let schedule = fair_version_schedule(&plans);
        assert_eq!(schedule.len(), MAX_CANDIDATES * MAX_VERSIONS_PER_CANDIDATE);
        let first_ten = schedule
            .iter()
            .take(MAX_ATTEMPTS)
            .map(|(index, _)| *index)
            .collect::<Vec<_>>();
        assert_eq!(first_ten, vec![0, 1, 2, 3, 4, 0, 1, 2, 3, 4]);
        assert_eq!(schedule[0].1, Version::parse("1.3.0").unwrap());
        assert_eq!(schedule[5].1, Version::parse("1.2.0").unwrap());

        let sparse = vec![
            vec![],
            vec![Version::parse("1.0.0").unwrap()],
            vec![
                Version::parse("2.0.0").unwrap(),
                Version::parse("1.0.0").unwrap(),
            ],
        ];
        assert_eq!(
            fair_version_schedule(&sparse)
                .iter()
                .map(|(index, _)| *index)
                .collect::<Vec<_>>(),
            vec![1, 2, 2]
        );
    }

    #[test]
    fn overlapping_ranges_do_not_repeat_identical_recovery_attempts() {
        let candidate = UpstreamRecoveryCandidate {
            package: "strsim".into(),
            version_requirement: "^0.11".into(),
            public_symbol: "jaro".into(),
            upstream_repository: "https://github.com/rapidfuzz/strsim-rs".into(),
            upstream_commit: "a".repeat(40),
        };
        let duplicate = UpstreamRecoveryCandidate {
            version_requirement: "=0.11.1".into(),
            ..candidate.clone()
        };
        let alternative = UpstreamRecoveryCandidate {
            public_symbol: "jaro_winkler".into(),
            ..candidate.clone()
        };
        let newest = Version::parse("0.11.1").unwrap();
        let older = Version::parse("0.11.0").unwrap();
        let plans = vec![
            vec![newest.clone(), older.clone()],
            vec![newest.clone()],
            vec![newest.clone()],
        ];
        assert_eq!(
            unique_attempt_schedule(&[candidate, duplicate, alternative], &plans),
            vec![(0, newest.clone()), (2, newest), (0, older)]
        );
    }

    #[test]
    fn normalized_dependency_names_cannot_collide() {
        let keys = BTreeSet::from(["foo_bar".into(), "composer-foo-bar".into()]);
        assert_eq!(
            isolation_alias("foo-bar", &keys).unwrap(),
            Some("composer_foo_bar_2".into())
        );
        let mut exhausted = BTreeSet::from(["foo_bar".into(), "composer_foo_bar".into()]);
        for i in 2..=MAX_ATTEMPTS + 1 {
            exhausted.insert(format!("composer_foo_bar_{i}"));
        }
        assert!(isolation_alias("foo-bar", &exhausted).is_err());
        assert_eq!(isolation_alias("independent", &exhausted).unwrap(), None);
    }

    #[test]
    fn target_specific_aliases_are_reserved() {
        let base = std::env::temp_dir().join(format!("composer-target-alias-{}", Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("Cargo.toml"), "[target.'cfg(windows)'.dependencies]\nstrsim='0.10'\n[target.'cfg(unix)'.dev-dependencies]\ncomposer_strsim='0.9'\n").unwrap();
        let keys = existing_dependency_keys(&base).unwrap();
        assert_eq!(
            isolation_alias("strsim", &keys).unwrap(),
            Some("composer_strsim_2".into())
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn dependency_isolation_preserves_existing_renamed_dependencies() {
        let base = std::env::temp_dir().join(format!("composer-alias-{}", Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        fs::write(
            base.join("Cargo.toml"),
            "[package]\nname = \"target\"\nversion = \"0.1.0\"\n             [dependencies]\nstrsim = \"=0.10.0\"\ncomposer_strsim = \"=0.9.0\"\n             [dev-dependencies]\ncomposer_strsim_2 = \"=0.8.0\"\n",
        )
        .unwrap();
        let keys = existing_dependency_keys(&base).unwrap();
        assert_eq!(
            isolation_alias("strsim", &keys).unwrap(),
            Some("composer_strsim_3".into())
        );
        assert_eq!(isolation_alias("textdistance", &keys).unwrap(), None);
        assert!(keys.contains("composer_strsim_2"));
        fs::remove_dir_all(base).unwrap();

        let long_package = "a".repeat(64);
        let mut keys = BTreeSet::new();
        keys.insert(long_package.clone());
        let alias = isolation_alias(&long_package, &keys).unwrap().unwrap();
        assert!(alias.starts_with("composer_"));
        assert!(alias.len() <= 64);
    }

    #[test]
    fn never_runs_unreviewed_recovery_or_accepts_unbounded_candidates() {
        let options = UpstreamRecoveryOptions {
            target_root: PathBuf::from("not-present"),
            output_root: PathBuf::from("should-not-exist"),
            target_alias: "ported_jaro".into(),
            contract_test: PathBuf::from("tests/external_contract.rs"),
            registry_cache: PathBuf::from("missing"),
            candidates: vec![],
            reviewed_archive_pins: None,
            strict_closure: false,
            target_member: None,
            strict_git_cache: None,
            strict_git_pins: Default::default(),
            disable_default_features: false,
            macro_contract: false,
            target_signature: None,
            license_reviewed: false,
        };
        assert!(matches!(
            recover_upstream_crate(&options),
            Err(VerifiedRustError::ReviewRequired),
        ));
        let options = UpstreamRecoveryOptions {
            license_reviewed: true,
            ..options
        };
        assert!(matches!(
            recover_upstream_crate(&options),
            Err(VerifiedRustError::Unsafe(_)),
        ));
    }
}
