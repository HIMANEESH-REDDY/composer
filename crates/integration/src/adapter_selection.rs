//! Deterministic, language-neutral adapter planning. Never executes a candidate.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterKind {
    NativeImport,
    ProcessBridge,
    Ffi,
    #[serde(rename = "webassembly")]
    WebAssembly,
    Api,
}
impl AdapterKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NativeImport => "native_import",
            Self::ProcessBridge => "process_bridge",
            Self::Ffi => "ffi",
            Self::WebAssembly => "webassembly",
            Self::Api => "api",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Rust,
    Python,
    #[serde(rename = "javascript")]
    JavaScript,
    #[serde(rename = "typescript")]
    TypeScript,
    Go,
    C,
    Cpp,
    Other,
}
impl Language {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "rust" => Self::Rust,
            "python" => Self::Python,
            "javascript" => Self::JavaScript,
            "typescript" => Self::TypeScript,
            "go" => Self::Go,
            "c" => Self::C,
            "cpp" => Self::Cpp,
            "other" => Self::Other,
            _ => return None,
        })
    }
}
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdapterEvidence {
    pub pinned_source: bool,
    pub reviewed_license: bool,
    pub reviewed_dependencies: bool,
    pub independent_contract: bool,
    /// Route-specific evidence: exact import/signature, JSON protocol, or reviewed ABI.
    pub reviewed_interface: bool,
    /// Immutable runtime for isolated execution, including the FFI harness.
    pub pinned_runtime: bool,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterCandidate {
    pub kind: AdapterKind,
    pub source: Language,
    pub target: Language,
    pub evidence: AdapterEvidence,
}
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdapterPolicy {
    /// In-process integration is opt-in; process isolation is the default.
    pub allow_in_process: bool,
    pub offline_only: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CandidateAssessment {
    pub kind: AdapterKind,
    pub blockers: Vec<&'static str>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdapterPlan {
    /// A route recommendation only, not authorization or verification.
    pub selected: Option<AdapterKind>,
    pub assessments: Vec<CandidateAssessment>,
}
fn assess(candidate: &AdapterCandidate, policy: AdapterPolicy) -> CandidateAssessment {
    use AdapterKind::*;
    use Language::*;
    let e = candidate.evidence;
    let mut blockers = Vec::new();
    if !e.pinned_source {
        blockers.push("source_not_pinned");
    }
    if !e.reviewed_license {
        blockers.push("license_not_reviewed");
    }
    if !e.reviewed_dependencies {
        blockers.push("dependencies_not_reviewed");
    }
    if !e.independent_contract {
        blockers.push("independent_contract_missing");
    }
    if !e.reviewed_interface {
        blockers.push("interface_not_reviewed");
    }
    if !e.pinned_runtime {
        blockers.push("runtime_not_pinned");
    }
    match candidate.kind {
        NativeImport => {
            if !policy.allow_in_process {
                blockers.push("in_process_not_allowed");
            }
            if (candidate.source, candidate.target) != (Rust, Rust) {
                blockers.push("native_import_route_not_implemented");
            }
        }
        ProcessBridge => {
            // JSON process runner has these supported source languages. The
            // target also needs an existing compatible JSON invocation boundary.
            if matches!(candidate.source, Other) || matches!(candidate.target, Other) {
                blockers.push("process_runtime_not_supported");
            }
        }
        Ffi => {
            // Existing verified path is bounded C++ -> Python ctypes within
            // the isolated process harness, not arbitrary ABI interoperability.
            if (candidate.source, candidate.target) != (Cpp, Python) {
                blockers.push("ffi_route_not_implemented");
            }
        }
        WebAssembly => blockers.push("wasm_runtime_not_implemented"),
        Api => {
            if policy.offline_only {
                blockers.push("external_api_disallowed_offline");
            }
            blockers.push("api_generator_only_no_general_verified_runner");
        }
    }
    CandidateAssessment {
        kind: candidate.kind,
        blockers,
    }
}
/// Choose from reviewed options for one logical edge. No unreviewed route
/// becomes eligible as a fallback. Ranking is fixed and input-order independent.
pub fn select_adapter(
    candidates: &[AdapterCandidate],
    policy: AdapterPolicy,
) -> Result<AdapterPlan, &'static str> {
    if candidates.is_empty() || candidates.len() > 5 {
        return Err("expected one to five distinct adapter kinds");
    }
    let mut assessments: Vec<_> = candidates.iter().map(|c| assess(c, policy)).collect();
    assessments.sort_by_key(|a| a.kind);
    if assessments.windows(2).any(|w| w[0].kind == w[1].kind) {
        return Err("duplicate adapter kind");
    }
    let endpoints = (candidates[0].source, candidates[0].target);
    if candidates.iter().any(|c| (c.source, c.target) != endpoints) {
        return Err("candidates must describe the same source and target languages");
    }
    let selected = assessments
        .iter()
        .find(|a| a.blockers.is_empty())
        .map(|a| a.kind);
    Ok(AdapterPlan {
        selected,
        assessments,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use AdapterKind::*;
    use Language::*;
    fn c(kind: AdapterKind, source: Language, target: Language) -> AdapterCandidate {
        AdapterCandidate {
            kind,
            source,
            target,
            evidence: AdapterEvidence {
                pinned_source: true,
                reviewed_license: true,
                reviewed_dependencies: true,
                independent_contract: true,
                reviewed_interface: true,
                pinned_runtime: true,
            },
        }
    }
    #[test]
    fn serialized_language_and_adapter_spellings_are_stable() {
        for (language, spelling) in [(JavaScript, "javascript"), (TypeScript, "typescript")] {
            assert_eq!(serde_json::to_value(language).unwrap(), spelling);
            assert_eq!(
                serde_json::from_value::<Language>(serde_json::json!(spelling)).unwrap(),
                language
            );
        }
        assert_eq!(serde_json::to_value(WebAssembly).unwrap(), "webassembly");
    }
    #[test]
    fn rust_native_is_opt_in_and_default_is_isolated() {
        let candidates = [c(ProcessBridge, Rust, Rust), c(NativeImport, Rust, Rust)];
        assert_eq!(
            select_adapter(&candidates, AdapterPolicy::default())
                .unwrap()
                .selected,
            Some(ProcessBridge)
        );
        assert_eq!(
            select_adapter(
                &candidates,
                AdapterPolicy {
                    allow_in_process: true,
                    offline_only: true
                }
            )
            .unwrap()
            .selected,
            Some(NativeImport)
        );
    }
    #[test]
    fn cross_language_process_and_deterministic_order() {
        let a = c(NativeImport, Python, JavaScript);
        let b = c(ProcessBridge, Python, JavaScript);
        let p = AdapterPolicy {
            allow_in_process: true,
            offline_only: true,
        };
        let left = select_adapter(&[a, b], p).unwrap();
        assert_eq!(left.selected, Some(ProcessBridge));
        assert_eq!(left, select_adapter(&[b, a], p).unwrap());
        assert!(
            left.assessments[0]
                .blockers
                .contains(&"native_import_route_not_implemented")
        );
    }
    #[test]
    fn reviewed_cpp_python_ffi_only_when_process_is_unavailable() {
        let mut process = c(ProcessBridge, Cpp, Python);
        let ffi = c(Ffi, Cpp, Python);
        assert_eq!(
            select_adapter(&[ffi, process], AdapterPolicy::default())
                .unwrap()
                .selected,
            Some(ProcessBridge)
        );
        process.evidence.reviewed_interface = false;
        assert_eq!(
            select_adapter(&[process, ffi], AdapterPolicy::default())
                .unwrap()
                .selected,
            Some(Ffi)
        );
        assert_eq!(
            select_adapter(&[c(Ffi, Rust, Python)], AdapterPolicy::default())
                .unwrap()
                .selected,
            None
        );
    }
    #[test]
    fn unsupported_runtimes_fail_closed() {
        let p = AdapterPolicy {
            allow_in_process: true,
            offline_only: true,
        };
        let result = select_adapter(
            &[
                c(Api, Other, Python),
                c(WebAssembly, Other, Python),
                c(ProcessBridge, Other, Python),
            ],
            p,
        )
        .unwrap();
        assert_eq!(result.selected, None);
        assert!(
            result
                .assessments
                .iter()
                .any(|a| a.blockers.contains(&"external_api_disallowed_offline"))
        );
    }
    #[test]
    fn every_evidence_gate_is_mandatory() {
        for i in 0..6 {
            let mut candidate = c(ProcessBridge, Python, Go);
            let e = &mut candidate.evidence;
            match i {
                0 => e.pinned_source = false,
                1 => e.reviewed_license = false,
                2 => e.reviewed_dependencies = false,
                3 => e.independent_contract = false,
                4 => e.reviewed_interface = false,
                _ => e.pinned_runtime = false,
            }
            assert_eq!(
                select_adapter(&[candidate], AdapterPolicy::default())
                    .unwrap()
                    .selected,
                None
            );
        }
    }
    #[test]
    fn ambiguous_candidates_are_rejected() {
        let a = c(ProcessBridge, Python, Go);
        assert!(select_adapter(&[a, a], AdapterPolicy::default()).is_err());
        assert!(select_adapter(&[a, c(Ffi, Cpp, Python)], AdapterPolicy::default()).is_err());
        assert!(select_adapter(&[], AdapterPolicy::default()).is_err());
    }
    #[test]
    fn process_languages_and_unavailable_fallback() {
        for language in [Rust, Python, JavaScript, TypeScript, Go, C, Cpp] {
            assert_eq!(
                select_adapter(
                    &[c(ProcessBridge, language, Rust)],
                    AdapterPolicy::default()
                )
                .unwrap()
                .selected,
                Some(ProcessBridge)
            );
        }
        let mut a = c(ProcessBridge, Python, Go);
        a.evidence.reviewed_license = false;
        assert_eq!(
            select_adapter(
                &[a, c(Api, Python, Go), c(WebAssembly, Python, Go)],
                AdapterPolicy::default()
            )
            .unwrap()
            .selected,
            None
        );
    }
}
