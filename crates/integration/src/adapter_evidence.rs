//! Artifact-backed evidence for the existing isolated JSON process route.
//! A review is an explicit external assertion, never inferred from file presence.
use crate::{
    AdapterCandidate, AdapterEvidence, AdapterKind, AdapterLanguage, OwnedNativeAbiSpec,
    PolyglotContractCase, compile_owned_native_abi, verify_capsule,
};
use composer_intelligence::SourceLanguage;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

const MAX_CONTRACT_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessAdapterReview {
    pub manifest_sha256: String,
    pub repository_url: String,
    pub commit_sha: String,
    pub entrypoint: PathBuf,
    pub contracts_sha256: String,
    pub runtime_image_id: String,
    pub source: AdapterLanguage,
    pub target: AdapterLanguage,
    pub license_reviewed: bool,
    pub dependency_closure_reviewed: bool,
    pub interface_reviewed: bool,
    pub independent_contract_reviewed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProcessAdapterObservation {
    pub route: AdapterKind,
    pub abi_sha256: Option<String>,
    pub manifest_sha256: String,
    pub contracts_sha256: String,
    pub verified_files: usize,
    pub contract_cases: usize,
    pub review_matches_artifacts: bool,
    pub runtime_present: bool,
    /// The capsule hash check does not establish upstream authenticity.
    pub upstream_authenticity_attested: bool,
    pub blockers: Vec<&'static str>,
}

fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn language_matches(lang: AdapterLanguage, p: &Path) -> bool {
    matches!(
        (lang, SourceLanguage::from_path(p)),
        (AdapterLanguage::Rust, Some(SourceLanguage::Rust))
            | (AdapterLanguage::Python, Some(SourceLanguage::Python))
            | (
                AdapterLanguage::JavaScript,
                Some(SourceLanguage::JavaScript)
            )
            | (
                AdapterLanguage::TypeScript,
                Some(SourceLanguage::TypeScript)
            )
            | (AdapterLanguage::Go, Some(SourceLanguage::Go))
            | (AdapterLanguage::C, Some(SourceLanguage::C))
            | (AdapterLanguage::Cpp, Some(SourceLanguage::Cpp))
    )
}
fn valid_entrypoint(
    r: &ProcessAdapterReview,
    manifest: &composer_intelligence::CapsuleManifest,
) -> bool {
    // Only file-backed, reviewed process entrypoints in this first slice.
    if r.source == AdapterLanguage::Rust {
        return r.entrypoint == Path::new("Cargo.toml")
            && manifest.files.iter().any(|f| {
                f.file_kind == "dependency_manifest"
                    && f.source_path.as_deref() == Some(r.entrypoint.as_path())
            })
            && manifest
                .included_source_files
                .iter()
                .any(|p| language_matches(r.source, p));
    }
    let extension = r
        .entrypoint
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("");
    if !matches!(
        (r.source, extension),
        (AdapterLanguage::Python, "py")
            | (AdapterLanguage::JavaScript, "js" | "mjs" | "cjs")
            | (AdapterLanguage::TypeScript, "ts" | "mts" | "cts")
            | (AdapterLanguage::Go, "go")
            | (AdapterLanguage::C, "c")
            | (AdapterLanguage::Cpp, "cpp" | "cc" | "cxx")
    ) {
        return false;
    }
    manifest.files.iter().any(|f| {
        f.file_kind == "source" && f.source_path.as_deref() == Some(r.entrypoint.as_path())
    })
}
fn read_contracts(path: &Path) -> Result<(String, Vec<PolyglotContractCase>), String> {
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.file_type().is_file() || m.len() > MAX_CONTRACT_BYTES as u64 {
        return Err("contract must be a bounded regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take((MAX_CONTRACT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_CONTRACT_BYTES {
        return Err("contract file exceeds limit".into());
    }
    let cases: Vec<PolyglotContractCase> =
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if !(1..=32).contains(&cases.len()) {
        return Err("expected one to 32 independent contract cases".into());
    }
    for (i, case) in cases.iter().enumerate() {
        if cases[..i]
            .iter()
            .any(|prior| prior.input == case.input && prior.expected_output != case.expected_output)
        {
            return Err("contradictory contract cases for identical input".into());
        }
    }
    Ok((format!("{:x}", Sha256::digest(&bytes)), cases))
}

/// Read-only Docker inspection. Does not pull images, start a runtime or execute capsule code.
pub fn observe_process_adapter(
    capsule: &Path,
    contracts: &Path,
    review: &ProcessAdapterReview,
) -> Result<(AdapterCandidate, ProcessAdapterObservation), String> {
    observe(capsule, contracts, review, inspect_image)
}
fn inspect_image(id: &str) -> bool {
    Command::new("docker")
        .args(["image", "inspect", "--format", "{{.Id}}", id])
        .output()
        .ok()
        .is_some_and(|out| {
            out.status.success()
                && std::str::from_utf8(&out.stdout)
                    .ok()
                    .is_some_and(|s| s.trim() == id)
        })
}
fn observe(
    capsule: &Path,
    contracts: &Path,
    r: &ProcessAdapterReview,
    inspect: impl FnOnce(&str) -> bool,
) -> Result<(AdapterCandidate, ProcessAdapterObservation), String> {
    observe_route(
        capsule,
        contracts,
        r,
        AdapterKind::ProcessBridge,
        None,
        |manifest, _cases| valid_entrypoint(r, manifest),
        inspect,
    )
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FfiAdapterReview {
    /// Review binds the capsule, contracts, runtime and source identity.
    /// For FFI entrypoint is the reviewed header; source=cpp and target=python.
    pub source_review: ProcessAdapterReview,
    pub signature: OwnedNativeAbiSpec,
    pub translation_units: Vec<String>,
    /// Digest of the exact spec, ordered units, and generated adapter draft.
    pub abi_sha256: String,
}

fn flat_cpp_unit(s: &str) -> bool {
    s.strip_suffix(".cpp").is_some_and(|n| {
        !n.is_empty()
            && n.len() <= 48
            && n.as_bytes()[0].is_ascii_alphabetic()
            && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }) && !s.to_ascii_lowercase().starts_with("composer_")
}

pub fn ffi_adapter_fingerprint(
    signature: &OwnedNativeAbiSpec,
    units: &[String],
) -> Result<String, String> {
    if !(1..=8).contains(&units.len())
        || units.iter().any(|u| !flat_cpp_unit(u))
        || units
            .iter()
            .map(|u| u.to_ascii_lowercase())
            .collect::<BTreeSet<_>>()
            .len()
            != units.len()
    {
        return Err("invalid native translation unit list".into());
    }
    let draft = compile_owned_native_abi(signature)?;
    let bytes = serde_json::to_vec(&("composer-owned-abi-observation-v1", signature, units, draft))
        .map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn ffi_membership(
    review: &FfiAdapterReview,
    manifest: &composer_intelligence::CapsuleManifest,
    cases: &[PolyglotContractCase],
) -> bool {
    let r = &review.source_review;
    let members = |name: &str| {
        manifest
            .files
            .iter()
            .any(|f| f.file_kind == "source" && f.source_path.as_deref() == Some(Path::new(name)))
    };
    let generated = ["composer_abi.h", "composer_abi.cpp", "composer_abi_main.py"];
    let collision = manifest.files.iter().any(|f| {
        generated.iter().any(|name| {
            f.source_path
                .as_ref()
                .is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(name))
                || f.capsule_path
                    .replace('\\', "/")
                    .eq_ignore_ascii_case(&format!("source/{name}"))
        })
    });
    r.source == AdapterLanguage::Cpp
        && r.target == AdapterLanguage::Python
        && r.entrypoint == Path::new(&review.signature.header)
        && members(&review.signature.header)
        && review.translation_units.iter().all(|u| members(u))
        && !collision
        && cases.iter().all(|c| {
            c.input.as_object().is_some_and(|o| {
                o.len() == 1
                    && o.get("args")
                        .and_then(|a| a.as_array())
                        .is_some_and(|a| a.len() == review.signature.parameters.len())
            }) && c
                .expected_output
                .as_object()
                .is_some_and(|o| o.len() == 1 && o.contains_key("result"))
        })
}

/// Read-only bounded C++/Python FFI candidate observation. The runtime image
/// must be reviewed separately; its presence alone does not prove tools exist.
/// No C++ compilation, Python execution, or ABI conformance claim is made.
pub fn observe_ffi_adapter(
    capsule: &Path,
    contracts: &Path,
    review: &FfiAdapterReview,
) -> Result<(AdapterCandidate, ProcessAdapterObservation), String> {
    observe_ffi(capsule, contracts, review, inspect_image)
}
fn observe_ffi(
    capsule: &Path,
    contracts: &Path,
    review: &FfiAdapterReview,
    inspect: impl FnOnce(&str) -> bool,
) -> Result<(AdapterCandidate, ProcessAdapterObservation), String> {
    let fingerprint = ffi_adapter_fingerprint(&review.signature, &review.translation_units)?;
    let exact = review.abi_sha256 == fingerprint;
    observe_route(
        capsule,
        contracts,
        &review.source_review,
        AdapterKind::Ffi,
        Some(fingerprint),
        |manifest, cases| exact && ffi_membership(review, manifest, cases),
        inspect,
    )
}
fn observe_route(
    capsule: &Path,
    contracts: &Path,
    r: &ProcessAdapterReview,
    route: AdapterKind,
    abi_sha256: Option<String>,
    interface_matches: impl FnOnce(
        &composer_intelligence::CapsuleManifest,
        &[PolyglotContractCase],
    ) -> bool,
    inspect: impl FnOnce(&str) -> bool,
) -> Result<(AdapterCandidate, ProcessAdapterObservation), String> {
    let verified = verify_capsule(capsule).map_err(|e| e.to_string())?;
    let (contracts_sha256, cases) = read_contracts(contracts)?;
    let manifest = &verified.manifest;
    let verification = &verified.verification;
    let source_matches = hex(&r.commit_sha, 40)
        && manifest.source_commit_sha.as_deref() == Some(r.commit_sha.as_str())
        && !r.repository_url.is_empty()
        && manifest.source_repository_url.as_deref() == Some(r.repository_url.as_str());
    let entry_matches = interface_matches(manifest, &cases);
    let review_matches = hex(&r.manifest_sha256, 64)
        && r.manifest_sha256 == verification.manifest_sha256
        && r.contracts_sha256 == contracts_sha256
        && source_matches
        && entry_matches;
    let valid_id = r
        .runtime_image_id
        .strip_prefix("sha256:")
        .is_some_and(|s| hex(s, 64));
    let runtime_present = valid_id && inspect(&r.runtime_image_id);
    let mut blockers = vec![];
    if !source_matches {
        blockers.push("source_pin_mismatch");
    }
    if !entry_matches {
        blockers.push(if route == AdapterKind::Ffi {
            "ffi_interface_or_fingerprint_mismatch"
        } else {
            "entrypoint_not_in_verified_capsule"
        });
    }
    if !review_matches {
        blockers.push("review_does_not_match_artifacts");
    }
    if !runtime_present {
        blockers.push("immutable_runtime_not_present");
    }
    if verification.license_evidence_files == 0 {
        blockers.push("license_artifact_missing");
    }
    let candidate = AdapterCandidate {
        kind: route,
        source: r.source,
        target: r.target,
        evidence: AdapterEvidence {
            pinned_source: review_matches,
            reviewed_license: review_matches
                && r.license_reviewed
                && verification.license_evidence_files > 0,
            reviewed_dependencies: review_matches && r.dependency_closure_reviewed,
            independent_contract: review_matches && r.independent_contract_reviewed,
            reviewed_interface: review_matches && r.interface_reviewed,
            pinned_runtime: runtime_present,
        },
    };
    Ok((
        candidate,
        ProcessAdapterObservation {
            route,
            abi_sha256,
            manifest_sha256: verification.manifest_sha256.clone(),
            contracts_sha256,
            verified_files: verification.verified_files,
            contract_cases: cases.len(),
            review_matches_artifacts: review_matches,
            runtime_present,
            upstream_authenticity_attested: verification.authenticity_attested,
            blockers,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AdapterPolicy, select_adapter};
    use composer_intelligence::{CapsuleOptions, analyze_repository, create_feature_capsule};
    struct Fixture {
        root: PathBuf,
        capsule: PathBuf,
        contracts: PathBuf,
        review: ProcessAdapterReview,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
    fn fixture() -> Fixture {
        let root = std::env::temp_dir().join(format!(
            "composer-adapter-evidence-{}",
            uuid::Uuid::new_v4()
        ));
        let source = root.join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("main.py"), "def double(x):\n    return x*2\n").unwrap();
        fs::write(source.join("LICENSE"), "MIT fixture\n").unwrap();
        let graph = analyze_repository(&source).unwrap();
        let seed = graph.symbols.iter().find(|s| s.name == "double").unwrap();
        let capsule = root.join("capsule");
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "double".into(),
                description: "double".into(),
                seed_symbol_ids: vec![seed.id.clone()],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        // Synthetic pinned provenance is test data, not upstream attestation.
        let mp = capsule.join("manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&mp).unwrap()).unwrap();
        let commit = "a".repeat(40);
        let url = "https://github.com/example/fixture".to_string();
        manifest["source_commit_sha"] = serde_json::json!(commit);
        manifest["source_repository_url"] = serde_json::json!(url);
        fs::write(&mp, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let contracts = root.join("contracts.json");
        fs::write(&contracts, br#"[{"input":2,"expected_output":4}]"#).unwrap();
        let review = ProcessAdapterReview {
            manifest_sha256: verify_capsule(&capsule)
                .unwrap()
                .verification
                .manifest_sha256,
            repository_url: url,
            commit_sha: commit,
            entrypoint: "main.py".into(),
            contracts_sha256: read_contracts(&contracts).unwrap().0,
            runtime_image_id: format!("sha256:{}", "b".repeat(64)),
            source: AdapterLanguage::Python,
            target: AdapterLanguage::JavaScript,
            license_reviewed: true,
            dependency_closure_reviewed: true,
            interface_reviewed: true,
            independent_contract_reviewed: true,
        };
        Fixture {
            root,
            capsule,
            contracts,
            review,
        }
    }
    fn selected(c: AdapterCandidate) -> Option<AdapterKind> {
        select_adapter(&[c], AdapterPolicy::default())
            .unwrap()
            .selected
    }
    #[test]
    fn exact_review_is_matched_but_never_attests_upstream() {
        let f = fixture();
        let (c, o) = observe(&f.capsule, &f.contracts, &f.review, |_| true).unwrap();
        assert_eq!(selected(c), Some(AdapterKind::ProcessBridge));
        assert!(o.review_matches_artifacts && o.runtime_present);
        assert!(!o.upstream_authenticity_attested);
    }
    #[test]
    fn modified_contract_or_review_blocks_selection() {
        let mut f = fixture();
        fs::write(&f.contracts, br#"[{"input":3,"expected_output":6}]"#).unwrap();
        let (c, o) = observe(&f.capsule, &f.contracts, &f.review, |_| true).unwrap();
        assert_eq!(selected(c), None);
        assert!(!o.review_matches_artifacts);
        f.review.contracts_sha256 = read_contracts(&f.contracts).unwrap().0;
        f.review.license_reviewed = false;
        assert_eq!(
            selected(
                observe(&f.capsule, &f.contracts, &f.review, |_| true)
                    .unwrap()
                    .0
            ),
            None
        );
    }
    #[test]
    fn tampered_capsule_is_rejected_before_runtime_probe() {
        let f = fixture();
        fs::write(f.capsule.join("source/main.py"), "changed\n").unwrap();
        assert!(
            observe(&f.capsule, &f.contracts, &f.review, |_| panic!(
                "runtime probe not allowed"
            ))
            .is_err()
        );
    }
    #[test]
    fn missing_runtime_and_incorrect_entrypoint_fail_closed() {
        let mut f = fixture();
        assert_eq!(
            selected(
                observe(&f.capsule, &f.contracts, &f.review, |_| false)
                    .unwrap()
                    .0
            ),
            None
        );
        f.review.entrypoint = "missing.py".into();
        assert_eq!(
            selected(
                observe(&f.capsule, &f.contracts, &f.review, |_| true)
                    .unwrap()
                    .0
            ),
            None
        );
        f.review.runtime_image_id = "python:latest".into();
        assert_eq!(
            selected(
                observe(&f.capsule, &f.contracts, &f.review, |_| panic!(
                    "mutable runtime"
                ))
                .unwrap()
                .0
            ),
            None
        );
    }
    #[test]
    fn portable_measurement_binds_real_files_and_rejects_changes() {
        let f = fixture();
        let deps = f.root.join("staged-deps");
        fs::create_dir(&deps).unwrap();
        fs::write(deps.join("package.whl"), b"first-party fixture bytes").unwrap();
        let m = portable_measurement::measure(&f.capsule, &deps, &f.contracts, &f.review, |id| {
            Ok(id.into())
        })
        .unwrap();
        let again =
            portable_measurement::measure(&f.capsule, &deps, &f.contracts, &f.review, |id| {
                Ok(id.into())
            })
            .unwrap();
        assert_eq!(m, again);
        assert_eq!(m.dependency_files, 1);
        fs::write(deps.join("package.whl"), b"changed fixture bytes").unwrap();
        let changed =
            portable_measurement::measure(&f.capsule, &deps, &f.contracts, &f.review, |id| {
                Ok(id.into())
            })
            .unwrap();
        assert_eq!(m.implementation_sha256, changed.implementation_sha256);
        assert_ne!(
            m.dependency_staging_sha256,
            changed.dependency_staging_sha256
        );
        assert!(
            portable_measurement::measure(&f.capsule, &deps, &f.contracts, &f.review, |_| Ok(
                "wrong".into()
            ))
            .is_err()
        );
        fs::write(f.capsule.join("unlisted.py"), b"fixture").unwrap();
        assert!(
            portable_measurement::measure(&f.capsule, &deps, &f.contracts, &f.review, |_| panic!(
                "must reject before inspect"
            ))
            .is_err()
        );
    }

    #[test]
    fn portable_measurement_binds_reviewed_contract_cases() {
        let mut f = fixture();
        let deps = f.root.join("staged-deps");
        fs::create_dir(&deps).unwrap();
        let first =
            portable_measurement::measure(&f.capsule, &deps, &f.contracts, &f.review, |id| {
                Ok(id.into())
            })
            .unwrap();
        fs::write(&f.contracts, br#"[{"input":3,"expected_output":6}]"#).unwrap();
        assert!(
            portable_measurement::measure(&f.capsule, &deps, &f.contracts, &f.review, |_| panic!(
                "must reject stale review"
            ))
            .is_err()
        );
        f.review.contracts_sha256 = read_contracts(&f.contracts).unwrap().0;
        let second =
            portable_measurement::measure(&f.capsule, &deps, &f.contracts, &f.review, |id| {
                Ok(id.into())
            })
            .unwrap();
        assert_ne!(first.contracts_sha256, second.contracts_sha256);
        assert_ne!(first.implementation_sha256, second.implementation_sha256);
        assert_eq!(first.manifest_sha256, second.manifest_sha256);
        assert_eq!(
            first.dependency_staging_sha256,
            second.dependency_staging_sha256
        );
    }

    #[test]
    fn portable_measurement_rejects_tampering_and_overlapping_roots() {
        let f = fixture();
        let deps = f.root.join("staged-deps");
        fs::create_dir(&deps).unwrap();
        assert!(
            portable_measurement::measure(
                &f.capsule,
                &f.capsule,
                &f.contracts,
                &f.review,
                |_| panic!("must reject overlap")
            )
            .is_err()
        );
        fs::write(f.capsule.join("source/main.py"), b"changed").unwrap();
        assert!(
            portable_measurement::measure(&f.capsule, &deps, &f.contracts, &f.review, |_| panic!(
                "must reject changed source"
            ))
            .is_err()
        );
    }

    #[test]
    #[ignore = "requires exact already-cached Python image; read-only Docker inspection"]
    fn portable_measurement_inspects_actual_pinned_runtime() {
        let mut f = fixture();
        f.review.runtime_image_id =
            "sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7".into();
        let deps = f.root.join("staged-deps");
        fs::create_dir(&deps).unwrap();
        let m = measure_portable_artifacts(&f.capsule, &deps, &f.contracts, &f.review).unwrap();
        assert_eq!(m.runtime_image_id, f.review.runtime_image_id);
        assert_eq!(m.dependency_files, 0);
        println!(
            "measured capsule files: {}, implementation: {}, dependency staging: {}, runtime: {}",
            m.capsule_files,
            m.implementation_sha256,
            m.dependency_staging_sha256,
            m.runtime_image_id
        );
        f.review.runtime_image_id = format!("sha256:{}", "0".repeat(64));
        assert!(measure_portable_artifacts(&f.capsule, &deps, &f.contracts, &f.review).is_err());
    }

    fn ffi_fixture() -> (Fixture, FfiAdapterReview) {
        use crate::NativeValue;
        let mut f = fixture();
        let path = f.capsule.join("manifest.json");
        let mut manifest: composer_intelligence::CapsuleManifest =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for (name, source) in [
            ("math.hpp", "int64_t twice(int64_t);\n"),
            (
                "math.cpp",
                "#include \"math.hpp\"\nint64_t twice(int64_t x){return x*2;}\n",
            ),
        ] {
            let relative = format!("source/{name}");
            fs::write(f.capsule.join(&relative), source).unwrap();
            manifest.files.push(composer_intelligence::CapsuleFile {
                source_path: Some(name.into()),
                capsule_path: relative,
                file_kind: "source".into(),
                size_bytes: source.len() as u64,
                sha256: format!("{:x}", Sha256::digest(source.as_bytes())),
            });
            manifest.included_source_files.push(name.into());
        }
        fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        fs::write(
            &f.contracts,
            br#"[{"input":{"args":[2]},"expected_output":{"result":4}}]"#,
        )
        .unwrap();
        f.review.manifest_sha256 = verify_capsule(&f.capsule)
            .unwrap()
            .verification
            .manifest_sha256;
        f.review.contracts_sha256 = read_contracts(&f.contracts).unwrap().0;
        f.review.entrypoint = "math.hpp".into();
        f.review.source = AdapterLanguage::Cpp;
        f.review.target = AdapterLanguage::Python;
        let signature = OwnedNativeAbiSpec {
            header: "math.hpp".into(),
            function: "twice".into(),
            parameters: vec![NativeValue::I64],
            result: NativeValue::I64,
        };
        let units = vec!["math.cpp".to_string()];
        let review = FfiAdapterReview {
            source_review: f.review.clone(),
            abi_sha256: ffi_adapter_fingerprint(&signature, &units).unwrap(),
            signature,
            translation_units: units,
        };
        (f, review)
    }

    #[test]
    fn ffi_artifacts_and_exact_signature_fingerprint_are_checked() {
        let (f, mut r) = ffi_fixture();
        let (candidate, observation) = observe_ffi(&f.capsule, &f.contracts, &r, |_| true).unwrap();
        assert_eq!(selected(candidate), Some(AdapterKind::Ffi));
        assert_eq!(
            observation.abi_sha256.as_deref(),
            Some(r.abi_sha256.as_str())
        );
        assert!(!observation.upstream_authenticity_attested);
        r.signature.function = "different".into();
        assert_eq!(
            selected(
                observe_ffi(&f.capsule, &f.contracts, &r, |_| true)
                    .unwrap()
                    .0
            ),
            None
        );
    }

    #[test]
    fn ffi_rejects_unverified_units_and_malformed_contracts() {
        let (f, mut r) = ffi_fixture();
        r.translation_units = vec!["absent.cpp".into()];
        r.abi_sha256 = ffi_adapter_fingerprint(&r.signature, &r.translation_units).unwrap();
        assert_eq!(
            selected(
                observe_ffi(&f.capsule, &f.contracts, &r, |_| true)
                    .unwrap()
                    .0
            ),
            None
        );
        r.translation_units = vec!["../math.cpp".into()];
        assert!(observe_ffi(&f.capsule, &f.contracts, &r, |_| panic!("invalid units")).is_err());
        r.translation_units = vec!["math.cpp".into()];
        r.abi_sha256 = ffi_adapter_fingerprint(&r.signature, &r.translation_units).unwrap();
        fs::write(
            &f.contracts,
            br#"[{"input":{"args":[2,3]},"expected_output":{"result":4}}]"#,
        )
        .unwrap();
        r.source_review.contracts_sha256 = read_contracts(&f.contracts).unwrap().0;
        assert_eq!(
            selected(
                observe_ffi(&f.capsule, &f.contracts, &r, |_| true)
                    .unwrap()
                    .0
            ),
            None
        );
    }

    #[test]
    fn ffi_review_and_runtime_gates_are_preserved() {
        let (f, mut r) = ffi_fixture();
        assert_eq!(
            selected(
                observe_ffi(&f.capsule, &f.contracts, &r, |_| false)
                    .unwrap()
                    .0
            ),
            None
        );
        r.source_review.license_reviewed = false;
        assert_eq!(
            selected(
                observe_ffi(&f.capsule, &f.contracts, &r, |_| true)
                    .unwrap()
                    .0
            ),
            None
        );
        r.source_review.target = AdapterLanguage::Rust;
        assert_eq!(
            selected(
                observe_ffi(&f.capsule, &f.contracts, &r, |_| true)
                    .unwrap()
                    .0
            ),
            None
        );
    }

    #[test]
    fn contradictory_cases_rejected() {
        let f = fixture();
        fs::write(
            &f.contracts,
            br#"[{"input":2,"expected_output":4},{"input":2,"expected_output":5}]"#,
        )
        .unwrap();
        assert!(
            observe(&f.capsule, &f.contracts, &f.review, |_| panic!(
                "invalid contract"
            ))
            .is_err()
        );
    }
}

#[path = "portable_artifact_measurement.rs"]
mod portable_measurement;
pub use portable_measurement::{PortableArtifactMeasurement, measure_portable_artifacts};
