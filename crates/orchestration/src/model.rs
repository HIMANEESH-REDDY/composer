use std::{collections::BTreeMap, path::PathBuf};

use composer_core::{ArchitecturePlan, ArchitectureRepair, DecisionCategory, FailureClass};
use composer_integration::{
    GlueOptions, PolyglotDependencyRequest, PolyglotOptions, UpstreamRecoveryCandidate,
};
use serde::{Deserialize, Serialize};

pub const EXECUTION_SCHEMA_VERSION: u32 = 1;
pub const MAX_BINDING_RULES: usize = 512;
pub const MAX_ENGINE_EXECUTIONS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineFamily {
    Source,
    Integration,
    Verifier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    InspectRepository,
    AnalyzeRepository,
    RecommendFeature,
    BuildCapsule,
    DiscoverExternalRust,
    DiscoverPublicGit,
    VerifyCapsule,
    PlanCompatibility,
    ResolveNativeDependencies,
    StageIntegration,
    WireRust,
    VerifyRust,
    VerifyPolyglot,
    VerifyPolyglotWithDependencies,
    ComposeGlueSearch,
    ContractDrivenRust,
    ContractBatchRust,
    RecoverUpstreamRust,
}

impl EngineKind {
    pub const ALL: [Self; 18] = [
        Self::InspectRepository,
        Self::AnalyzeRepository,
        Self::RecommendFeature,
        Self::BuildCapsule,
        Self::DiscoverExternalRust,
        Self::DiscoverPublicGit,
        Self::VerifyCapsule,
        Self::PlanCompatibility,
        Self::ResolveNativeDependencies,
        Self::StageIntegration,
        Self::WireRust,
        Self::VerifyRust,
        Self::VerifyPolyglot,
        Self::VerifyPolyglotWithDependencies,
        Self::ComposeGlueSearch,
        Self::ContractDrivenRust,
        Self::ContractBatchRust,
        Self::RecoverUpstreamRust,
    ];

    pub fn family(self) -> EngineFamily {
        match self {
            Self::InspectRepository
            | Self::AnalyzeRepository
            | Self::RecommendFeature
            | Self::BuildCapsule
            | Self::DiscoverExternalRust
            | Self::DiscoverPublicGit => EngineFamily::Source,
            Self::PlanCompatibility
            | Self::ResolveNativeDependencies
            | Self::StageIntegration
            | Self::WireRust => EngineFamily::Integration,
            Self::VerifyCapsule
            | Self::VerifyRust
            | Self::VerifyPolyglot
            | Self::VerifyPolyglotWithDependencies
            | Self::ComposeGlueSearch
            | Self::ContractDrivenRust
            | Self::ContractBatchRust
            | Self::RecoverUpstreamRust => EngineFamily::Verifier,
        }
    }

    pub fn supports_category(self, category: DecisionCategory) -> bool {
        match self {
            Self::InspectRepository
            | Self::AnalyzeRepository
            | Self::RecommendFeature
            | Self::BuildCapsule
            | Self::DiscoverExternalRust
            | Self::DiscoverPublicGit => {
                matches!(
                    category,
                    DecisionCategory::Boundary | DecisionCategory::State
                )
            }
            Self::PlanCompatibility
            | Self::ResolveNativeDependencies
            | Self::StageIntegration
            | Self::WireRust => category == DecisionCategory::Interface,
            Self::VerifyCapsule => category == DecisionCategory::Verification,
            Self::VerifyRust
            | Self::VerifyPolyglot
            | Self::VerifyPolyglotWithDependencies
            | Self::ComposeGlueSearch
            | Self::ContractDrivenRust
            | Self::RecoverUpstreamRust => matches!(
                category,
                DecisionCategory::FailureRecovery
                    | DecisionCategory::Verification
                    | DecisionCategory::Repair
            ),
            Self::ContractBatchRust => {
                matches!(
                    category,
                    DecisionCategory::Verification | DecisionCategory::Repair
                )
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceAssurance {
    Execution,
    IndependentVerification,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingManifest {
    pub schema_version: u32,
    #[serde(default)]
    pub rules: Vec<BindingRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingRule {
    pub selector: BindingSelector,
    pub binding: DecisionBinding,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingSelector {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsystem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<DecisionCategory>,
}

impl BindingSelector {
    pub fn specificity(&self) -> usize {
        usize::from(self.decision_id.is_some())
            + usize::from(self.subsystem.is_some())
            + usize::from(self.category.is_some())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "engine", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionBinding {
    InspectRepository {
        repository_url: String,
        workspace: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<String>,
    },
    AnalyzeRepository {
        repository: PathBuf,
    },
    RecommendFeature {
        repository: PathBuf,
        capability_id: String,
        description: String,
        #[serde(default = "default_recommendation_limit")]
        limit: usize,
    },
    BuildCapsule {
        repository: PathBuf,
        capability_id: String,
        description: String,
        seed_symbol_ids: Vec<String>,
        output_dir: PathBuf,
    },
    DiscoverExternalRust {
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        function_name: Option<String>,
        #[serde(default = "default_api_kind")]
        api_kind: String,
        registry_cache: PathBuf,
        #[serde(default)]
        exclude_owners: Vec<String>,
        #[serde(default = "default_discovery_limit")]
        max_candidates: usize,
    },
    DiscoverPublicGit {
        query: String,
        #[serde(default = "default_git_limit")]
        limit: usize,
        #[serde(default)]
        exclude_owners: Vec<String>,
        #[serde(default)]
        registry_absent_only: bool,
    },
    VerifyCapsule {
        capsule_root: PathBuf,
    },
    PlanCompatibility {
        capsule_root: PathBuf,
        target_root: PathBuf,
    },
    ResolveNativeDependencies {
        ecosystem: String,
        requirements: BTreeMap<String, String>,
        cache: PathBuf,
        reviewed_local_cache: bool,
    },
    StageIntegration {
        capsule_root: PathBuf,
        target_root: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        destination: Option<PathBuf>,
    },
    WireRust {
        capsule_root: PathBuf,
        target_root: PathBuf,
        license_reviewed: bool,
    },
    VerifyRust {
        capsule_root: PathBuf,
        target_root: PathBuf,
        output_root: PathBuf,
        license_reviewed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registry_cache: Option<PathBuf>,
        #[serde(default)]
        api_aliases: Vec<String>,
        #[serde(default)]
        api_signatures: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reviewed_api_rule: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contract_test: Option<PathBuf>,
    },
    VerifyPolyglot {
        options: PolyglotOptions,
    },
    VerifyPolyglotWithDependencies {
        options: PolyglotOptions,
        dependency_requests: Vec<PolyglotDependencyRequest>,
    },
    ComposeGlueSearch {
        options: GlueOptions,
        max_attempts: usize,
    },
    ContractDrivenRust {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discovery_decision_id: Option<String>,
        query: String,
        inventory: PathBuf,
        target: PathBuf,
        output: PathBuf,
        target_alias: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_signature: Option<String>,
        contract_test: PathBuf,
        registry_cache: PathBuf,
        #[serde(default)]
        excluded_owners: Vec<String>,
        #[serde(default = "default_api_kind")]
        api_kind: String,
        #[serde(default)]
        disable_default_features: bool,
        license_reviewed: bool,
        #[serde(default)]
        strict_closure: bool,
        #[serde(default)]
        compiler_pool: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic_model: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic_reranker: Option<PathBuf>,
        #[serde(default)]
        semantic_source_context: bool,
        #[serde(default)]
        semantic_compiler_filter: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_member: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strict_git_cache: Option<PathBuf>,
    },
    ContractBatchRust {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        discovery_decision_ids: Vec<String>,
        target: PathBuf,
        output: PathBuf,
        plan: PathBuf,
        inventory: PathBuf,
        registry_cache: PathBuf,
        #[serde(default)]
        excluded_owners: Vec<String>,
        license_reviewed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_member: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git_cache: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic_model: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic_reranker: Option<PathBuf>,
        #[serde(default)]
        semantic_source_context: bool,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        reviewed_stage_candidates: BTreeMap<String, Vec<UpstreamRecoveryCandidate>>,
    },
    RecoverUpstreamRust {
        target_root: PathBuf,
        output_root: PathBuf,
        target_alias: String,
        contract_test: PathBuf,
        registry_cache: PathBuf,
        candidates: Vec<UpstreamRecoveryCandidate>,
        #[serde(default)]
        reviewed_archive_pins: Option<BTreeMap<String, String>>,
        #[serde(default)]
        strict_closure: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_member: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strict_git_cache: Option<PathBuf>,
        #[serde(default)]
        strict_git_pins: BTreeMap<String, String>,
        #[serde(default)]
        disable_default_features: bool,
        #[serde(default)]
        macro_contract: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_signature: Option<String>,
        license_reviewed: bool,
    },
}

impl DecisionBinding {
    pub fn engine_kind(&self) -> EngineKind {
        match self {
            Self::InspectRepository { .. } => EngineKind::InspectRepository,
            Self::AnalyzeRepository { .. } => EngineKind::AnalyzeRepository,
            Self::RecommendFeature { .. } => EngineKind::RecommendFeature,
            Self::BuildCapsule { .. } => EngineKind::BuildCapsule,
            Self::DiscoverExternalRust { .. } => EngineKind::DiscoverExternalRust,
            Self::DiscoverPublicGit { .. } => EngineKind::DiscoverPublicGit,
            Self::VerifyCapsule { .. } => EngineKind::VerifyCapsule,
            Self::PlanCompatibility { .. } => EngineKind::PlanCompatibility,
            Self::ResolveNativeDependencies { .. } => EngineKind::ResolveNativeDependencies,
            Self::StageIntegration { .. } => EngineKind::StageIntegration,
            Self::WireRust { .. } => EngineKind::WireRust,
            Self::VerifyRust { .. } => EngineKind::VerifyRust,
            Self::VerifyPolyglot { .. } => EngineKind::VerifyPolyglot,
            Self::VerifyPolyglotWithDependencies { .. } => {
                EngineKind::VerifyPolyglotWithDependencies
            }
            Self::ComposeGlueSearch { .. } => EngineKind::ComposeGlueSearch,
            Self::ContractDrivenRust { .. } => EngineKind::ContractDrivenRust,
            Self::ContractBatchRust { .. } => EngineKind::ContractBatchRust,
            Self::RecoverUpstreamRust { .. } => EngineKind::RecoverUpstreamRust,
        }
    }

    pub fn family(&self) -> EngineFamily {
        self.engine_kind().family()
    }

    pub fn supports_category(&self, category: DecisionCategory) -> bool {
        self.engine_kind().supports_category(category)
    }

    pub fn assurance(&self) -> EvidenceAssurance {
        match self.family() {
            EngineFamily::Verifier => EvidenceAssurance::IndependentVerification,
            EngineFamily::Source | EngineFamily::Integration => EvidenceAssurance::Execution,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionExecutionStatus {
    Pending,
    AwaitingBinding,
    Executed,
    Verified,
    Failed,
    Blocked,
    Superseded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineEvidence {
    pub engine: EngineKind,
    pub family: EngineFamily,
    pub assurance: EvidenceAssurance,
    pub summary: String,
    pub payload_sha256: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionExecutionRecord {
    pub decision_id: String,
    pub subsystem: String,
    pub category: DecisionCategory,
    pub routed_family: EngineFamily,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineKind>,
    pub status: DecisionExecutionStatus,
    #[serde(default)]
    pub reused_evidence: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_class: Option<FailureClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionSummary {
    pub decisions_total: usize,
    pub executed: usize,
    pub verified: usize,
    pub failed: usize,
    pub awaiting_binding: usize,
    pub blocked: usize,
    pub superseded: usize,
    #[serde(default)]
    pub pending: usize,
    #[serde(default)]
    pub budget_exhausted: bool,
    pub engine_executions: usize,
    pub cached_evidence_reuses: usize,
    pub dispatch_complete: bool,
    pub verification_complete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairAttempt {
    pub decision_id: String,
    pub binding_sha256: String,
    pub failure_class: FailureClass,
    pub failure: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionOutcome {
    pub schema_version: u32,
    pub source_plan_revision: u32,
    pub source_plan_sha256: String,
    pub executed_plan: ArchitecturePlan,
    pub records: Vec<DecisionExecutionRecord>,
    pub evidence: Vec<EngineEvidence>,
    pub summary: ExecutionSummary,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repair_attempts: Vec<RepairAttempt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<ArchitectureRepair>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SchedulerOptions {
    pub auto_repair: bool,
    pub max_engine_executions: usize,
}

impl Default for SchedulerOptions {
    fn default() -> Self {
        Self {
            auto_repair: true,
            max_engine_executions: MAX_ENGINE_EXECUTIONS,
        }
    }
}

fn default_recommendation_limit() -> usize {
    20
}

fn default_discovery_limit() -> usize {
    5
}

fn default_git_limit() -> usize {
    5
}

fn default_api_kind() -> String {
    "scalar".into()
}
