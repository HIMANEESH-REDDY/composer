use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    CapabilityPriority, CapabilityRequirement, ProjectConstraints, ProjectSpec, SpecValidationError,
};

const MAX_REQUIREMENT_CHARS: usize = 4_000;
pub const MAX_INFERRED_CAPABILITIES: usize = 128;
const MAX_FAILURES: usize = 64;
const MAX_EVIDENCE_CHARS: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplicationArchetype {
    GeneralApplication,
    DesktopApplication,
    Browser,
    AutonomousAgent,
    WebService,
    WebFrontend,
    MobileApplication,
    Authentication,
    Payments,
    Realtime,
    DataIntensive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionCategory {
    Boundary,
    Interface,
    State,
    FailureRecovery,
    Security,
    Observability,
    Performance,
    Verification,
    Repair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionRisk {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionStatus {
    Planned,
    Blocked,
    Failed,
    Verified,
    Superseded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchitectureStatus {
    Planned,
    RepairPlanned,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureDecision {
    pub id: String,
    pub subsystem: String,
    pub category: DecisionCategory,
    pub title: String,
    pub rationale: String,
    pub dependencies: Vec<String>,
    pub acceptance_criteria: Vec<String>,
    pub risk: DecisionRisk,
    pub status: DecisionStatus,
    pub revision: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_for: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubsystemPlan {
    pub id: String,
    pub title: String,
    pub purpose: String,
    pub depends_on: Vec<String>,
    pub risk: DecisionRisk,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionWave {
    pub index: usize,
    pub decision_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureRisk {
    pub id: String,
    pub subsystem: String,
    pub description: String,
    pub mitigation_decision_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureSummary {
    pub subsystem_count: usize,
    pub decision_count: usize,
    pub execution_wave_count: usize,
    pub high_or_critical_risk_decisions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitecturePlan {
    pub schema_version: u32,
    pub revision: u32,
    pub status: ArchitectureStatus,
    pub requirement: String,
    pub project: ProjectSpec,
    pub inferred_archetypes: Vec<ApplicationArchetype>,
    pub subsystems: Vec<SubsystemPlan>,
    pub decisions: Vec<ArchitectureDecision>,
    pub execution_waves: Vec<ExecutionWave>,
    pub risk_register: Vec<ArchitectureRisk>,
    pub summary: ArchitectureSummary,
}

impl ArchitecturePlan {
    pub fn validate(&self) -> Result<(), ArchitectureError> {
        if self.schema_version != 1 {
            return Err(ArchitectureError::InvalidPlan(
                "architecture schema_version must be 1".into(),
            ));
        }
        self.project.validate()?;
        validate_requirement(&self.requirement)?;

        if self.subsystems.is_empty() || self.decisions.is_empty() {
            return Err(ArchitectureError::InvalidPlan(
                "architecture must contain subsystems and decisions".into(),
            ));
        }

        let mut subsystem_ids = HashSet::new();
        for subsystem in &self.subsystems {
            if !valid_id(&subsystem.id) || !subsystem_ids.insert(subsystem.id.as_str()) {
                return Err(ArchitectureError::InvalidPlan(format!(
                    "invalid or duplicate subsystem id: {}",
                    subsystem.id
                )));
            }
            if subsystem.title.trim().is_empty() || subsystem.purpose.trim().is_empty() {
                return Err(ArchitectureError::InvalidPlan(format!(
                    "subsystem {} is missing title or purpose",
                    subsystem.id
                )));
            }
        }
        for subsystem in &self.subsystems {
            let mut seen = HashSet::new();
            for dependency in &subsystem.depends_on {
                if dependency == &subsystem.id
                    || !subsystem_ids.contains(dependency.as_str())
                    || !seen.insert(dependency)
                {
                    return Err(ArchitectureError::InvalidPlan(format!(
                        "subsystem {} references unknown/self dependency {}",
                        subsystem.id, dependency
                    )));
                }
            }
        }

        // Validate the subsystem DAG independently of the decision DAG.
        // A caller-supplied graph must not hide a cycle by omitting decision edges.
        let mut pending: BTreeMap<&str, usize> = self
            .subsystems
            .iter()
            .map(|s| (s.id.as_str(), s.depends_on.len()))
            .collect();
        let mut successors: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for s in &self.subsystems {
            for dep in &s.depends_on {
                successors
                    .entry(dep.as_str())
                    .or_default()
                    .push(s.id.as_str());
            }
        }
        let mut ready: VecDeque<&str> = pending
            .iter()
            .filter(|(_, n)| **n == 0)
            .map(|(id, _)| *id)
            .collect();
        let mut visited = 0;
        while let Some(id) = ready.pop_front() {
            visited += 1;
            if let Some(children) = successors.get(id) {
                for child in children {
                    let count = pending.get_mut(child).expect("validated subsystem");
                    *count -= 1;
                    if *count == 0 {
                        ready.push_back(child);
                    }
                }
            }
        }
        if visited != self.subsystems.len() {
            return Err(ArchitectureError::InvalidPlan(
                "cyclic subsystem dependency".into(),
            ));
        }

        let mut decision_ids = HashSet::new();
        let subsystem_set = self
            .subsystems
            .iter()
            .map(|item| item.id.as_str())
            .collect::<HashSet<_>>();
        for decision in &self.decisions {
            if !valid_id(&decision.id) || !decision_ids.insert(decision.id.as_str()) {
                return Err(ArchitectureError::InvalidPlan(format!(
                    "invalid or duplicate decision id: {}",
                    decision.id
                )));
            }
            if !subsystem_set.contains(decision.subsystem.as_str()) {
                return Err(ArchitectureError::InvalidPlan(format!(
                    "decision {} references unknown subsystem {}",
                    decision.id, decision.subsystem
                )));
            }
            if decision.title.trim().is_empty()
                || decision.rationale.trim().is_empty()
                || decision.acceptance_criteria.is_empty()
            {
                return Err(ArchitectureError::InvalidPlan(format!(
                    "decision {} is missing required content",
                    decision.id
                )));
            }
        }
        for decision in &self.decisions {
            let mut seen = HashSet::new();
            for dependency in &decision.dependencies {
                if dependency == &decision.id
                    || !decision_ids.contains(dependency.as_str())
                    || !seen.insert(dependency)
                {
                    return Err(ArchitectureError::InvalidPlan(format!(
                        "decision {} references unknown/self dependency {}",
                        decision.id, dependency
                    )));
                }
            }
        }

        let waves = topological_waves(&self.decisions)?;
        if self.execution_waves.len() != waves.len()
            || self
                .execution_waves
                .iter()
                .zip(&waves)
                .any(|(stored, actual)| {
                    stored.index != actual.index
                        || stored.decision_ids.iter().collect::<BTreeSet<_>>()
                            != actual.decision_ids.iter().collect::<BTreeSet<_>>()
                        || stored.decision_ids.len() != actual.decision_ids.len()
                })
        {
            return Err(ArchitectureError::InvalidPlan(
                "execution waves do not match decision DAG".into(),
            ));
        }
        let expected = summarize(&self.subsystems, &self.decisions, &waves);
        if expected.subsystem_count != self.summary.subsystem_count
            || expected.decision_count != self.summary.decision_count
            || expected.execution_wave_count != self.summary.execution_wave_count
            || expected.high_or_critical_risk_decisions
                != self.summary.high_or_critical_risk_decisions
        {
            return Err(ArchitectureError::InvalidPlan(
                "architecture summary does not match graph".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    Build,
    Dependency,
    Contract,
    Runtime,
    Security,
    Performance,
    Packaging,
    Test,
    Integration,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FailureObservation {
    pub decision_id: String,
    pub class: FailureClass,
    pub evidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureFailureReport {
    pub failures: Vec<FailureObservation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairStrategy {
    RebuildBoundary,
    ReplaceDependency,
    AddAdapter,
    ChangeExecutionStrategy,
    AddGuardrail,
    Rebudget,
    RepairPackaging,
    StrengthenVerification,
    ReplanIntegration,
    DiagnoseFirst,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairAction {
    pub failed_decision_id: String,
    pub strategy: RepairStrategy,
    pub diagnosis_decision_id: String,
    pub correction_decision_id: String,
    pub verification_decision_id: String,
    pub impacted_decision_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureRepair {
    pub source_revision: u32,
    pub revision: u32,
    pub actions: Vec<RepairAction>,
    pub revised_plan: ArchitecturePlan,
}

#[derive(Debug, Error)]
pub enum ArchitectureError {
    #[error("application requirement must not be empty")]
    EmptyRequirement,
    #[error("application requirement must be at most {MAX_REQUIREMENT_CHARS} characters")]
    RequirementTooLong,
    #[error("project specification is invalid: {0}")]
    ProjectSpec(#[from] SpecValidationError),
    #[error("architecture plan is invalid: {0}")]
    InvalidPlan(String),
    #[error("failure report must contain 1-{MAX_FAILURES} failures")]
    InvalidFailureCount,
    #[error("failure report references unknown or duplicate decision: {0}")]
    UnknownOrDuplicateFailure(String),
    #[error("failure evidence for {0} is empty or too large")]
    InvalidFailureEvidence(String),
}

#[derive(Clone, Copy)]
struct SubsystemBlueprint {
    id: &'static str,
    title: &'static str,
    purpose: &'static str,
    depends_on: &'static [&'static str],
    risk: DecisionRisk,
}

#[derive(Clone, Copy)]
struct AspectBlueprint {
    suffix: &'static str,
    category: DecisionCategory,
    title: &'static str,
    rationale: &'static str,
    acceptance: &'static [&'static str],
}

const ASPECTS: [AspectBlueprint; 8] = [
    AspectBlueprint {
        suffix: "boundary",
        category: DecisionCategory::Boundary,
        title: "Responsibility boundary",
        rationale: "Make ownership, non-goals and hand-off points explicit before implementation choices can couple the subsystem to its neighbors.",
        acceptance: &[
            "Owned responsibilities and explicit non-goals are documented.",
            "Every upstream and downstream hand-off has one accountable subsystem.",
        ],
    },
    AspectBlueprint {
        suffix: "contract",
        category: DecisionCategory::Interface,
        title: "Interface and compatibility contract",
        rationale: "Stable inputs, outputs, versioning and compatibility rules are required before independently implemented pieces can be composed safely.",
        acceptance: &[
            "Inputs, outputs, error semantics and versioning rules are machine-checkable.",
            "Compatibility behavior is defined for one supported and one rejected case.",
        ],
    },
    AspectBlueprint {
        suffix: "state",
        category: DecisionCategory::State,
        title: "State ownership and lifecycle",
        rationale: "State must have one owner, persistence policy and lifecycle so retries, concurrency and restarts do not create contradictory sources of truth.",
        acceptance: &[
            "State owner, lifetime and persistence boundary are explicit.",
            "Concurrent update and restart behavior have deterministic outcomes.",
        ],
    },
    AspectBlueprint {
        suffix: "failure",
        category: DecisionCategory::FailureRecovery,
        title: "Failure classification and recovery",
        rationale: "Expected failures need bounded retries, rollback and escalation rules so autonomous execution changes strategy rather than looping.",
        acceptance: &[
            "Expected failure classes map to bounded recovery actions.",
            "Repeated identical failure is detected and escalated instead of retried forever.",
        ],
    },
    AspectBlueprint {
        suffix: "security",
        category: DecisionCategory::Security,
        title: "Security and trust boundary",
        rationale: "Untrusted inputs, credentials, permissions and privileged actions must be separated before implementation or tool execution begins.",
        acceptance: &[
            "Trusted and untrusted inputs are identified with explicit validation boundaries.",
            "Secrets and privileged actions have least-privilege storage and execution rules.",
        ],
    },
    AspectBlueprint {
        suffix: "observability",
        category: DecisionCategory::Observability,
        title: "Observability and evidence",
        rationale: "The subsystem needs structured evidence that distinguishes build success, runtime behavior and end-user task completion.",
        acceptance: &[
            "Logs and metrics identify the subsystem, operation and failure class.",
            "Acceptance evidence can distinguish successful construction from successful live behavior.",
        ],
    },
    AspectBlueprint {
        suffix: "performance",
        category: DecisionCategory::Performance,
        title: "Performance and resource budget",
        rationale: "Latency, memory, CPU, storage and startup budgets prevent locally correct choices from making the composed application unusable.",
        acceptance: &[
            "At least one measurable latency or throughput budget is defined.",
            "Memory/CPU/storage constraints have a reproducible measurement method.",
        ],
    },
    AspectBlueprint {
        suffix: "acceptance",
        category: DecisionCategory::Verification,
        title: "Independent acceptance gate",
        rationale: "A subsystem is not complete until independent tests verify behavior, failure handling and integration with its declared dependencies.",
        acceptance: &[
            "Positive, negative and recovery cases are independently executable.",
            "The gate fails closed and records evidence before downstream decisions are considered complete.",
        ],
    },
];

const BASE_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "product-contract",
        "Product contract",
        "Translate the high-level requirement into user-visible outcomes, non-goals and measurable success.",
        &[],
        DecisionRisk::High,
    ),
    sb(
        "architecture-boundaries",
        "Architecture boundaries",
        "Define process, module and service boundaries that constrain later implementation choices.",
        &["product-contract"],
        DecisionRisk::High,
    ),
    sb(
        "configuration",
        "Configuration",
        "Own configuration sources, precedence, validation and environment-specific values.",
        &["architecture-boundaries"],
        DecisionRisk::Medium,
    ),
    sb(
        "data-model",
        "Data model",
        "Define durable and transient data shapes, identity, migrations and retention.",
        &["architecture-boundaries"],
        DecisionRisk::High,
    ),
    sb(
        "api-boundary",
        "API boundary",
        "Define internal/external request contracts and compatibility rules.",
        &["architecture-boundaries", "data-model"],
        DecisionRisk::High,
    ),
    sb(
        "state-management",
        "State management",
        "Coordinate application state, concurrency, persistence and lifecycle.",
        &["data-model", "configuration"],
        DecisionRisk::High,
    ),
    sb(
        "error-handling",
        "Error handling",
        "Classify failures and provide bounded recovery and escalation semantics.",
        &["api-boundary", "state-management"],
        DecisionRisk::High,
    ),
    sb(
        "security",
        "Application security",
        "Establish trust boundaries, secret handling, permissions and abuse resistance.",
        &["architecture-boundaries", "configuration"],
        DecisionRisk::Critical,
    ),
    sb(
        "observability",
        "Observability",
        "Provide logs, traces, metrics and evidence for implementation and live behavior.",
        &["error-handling", "security"],
        DecisionRisk::High,
    ),
    sb(
        "performance",
        "Performance",
        "Establish measurable latency, throughput, memory and startup budgets.",
        &["state-management", "observability"],
        DecisionRisk::High,
    ),
    sb(
        "testing",
        "Testing strategy",
        "Define unit, integration, system, negative and recovery acceptance layers.",
        &["api-boundary", "error-handling", "security"],
        DecisionRisk::High,
    ),
    sb(
        "build-system",
        "Build system",
        "Make builds reproducible, pinned and diagnosable across supported environments.",
        &["configuration", "testing"],
        DecisionRisk::High,
    ),
    sb(
        "release",
        "Release",
        "Define artifact production, versioning, provenance, signing and rollback.",
        &["build-system", "security", "observability"],
        DecisionRisk::High,
    ),
    sb(
        "operations",
        "Operations",
        "Define deployment/runtime health, recovery, support evidence and operational limits.",
        &["release", "observability"],
        DecisionRisk::High,
    ),
    sb(
        "documentation",
        "Engineering documentation",
        "Keep architecture decisions, contracts, runbooks and acceptance evidence reproducible.",
        &["product-contract", "testing"],
        DecisionRisk::Medium,
    ),
];

const DESKTOP_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "desktop-runtime",
        "Desktop runtime",
        "Own native process lifecycle, event loop and web/native boundary.",
        &["architecture-boundaries", "configuration", "security"],
        DecisionRisk::High,
    ),
    sb(
        "os-integration",
        "Operating-system integration",
        "Define filesystem, protocol, notifications, process and permission integration.",
        &["desktop-runtime", "security"],
        DecisionRisk::High,
    ),
    sb(
        "window-lifecycle",
        "Window lifecycle",
        "Coordinate window creation, restore, close, crash and multi-window behavior.",
        &["desktop-runtime", "state-management"],
        DecisionRisk::Medium,
    ),
    sb(
        "installer-updater",
        "Installer and updater",
        "Produce reproducible installation, update and rollback behavior on clean machines.",
        &["desktop-runtime", "build-system", "release"],
        DecisionRisk::Critical,
    ),
    sb(
        "desktop-security",
        "Desktop sandboxing",
        "Constrain IPC, native commands, file access and privileged host capabilities.",
        &["desktop-runtime", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "desktop-performance",
        "Desktop performance",
        "Measure startup, idle memory, window responsiveness and background resource use.",
        &["desktop-runtime", "performance"],
        DecisionRisk::High,
    ),
];

const BROWSER_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "browser-engine",
        "Browser engine",
        "Select and contain the rendering/runtime engine with a stable embedding contract.",
        &["architecture-boundaries", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "webview-host",
        "WebView host",
        "Own browser-engine process integration, lifecycle and host messaging.",
        &["browser-engine", "desktop-runtime"],
        DecisionRisk::Critical,
    ),
    sb(
        "navigation",
        "Navigation",
        "Implement URL handling, redirects, history transitions and navigation verification.",
        &["webview-host", "state-management"],
        DecisionRisk::High,
    ),
    sb(
        "tabs-sessions",
        "Tabs and sessions",
        "Own tab isolation, session restore, background behavior and task/tab relationships.",
        &["navigation", "state-management"],
        DecisionRisk::High,
    ),
    sb(
        "history-bookmarks",
        "History and bookmarks",
        "Define user navigation history, bookmarking and retention.",
        &["navigation", "data-model"],
        DecisionRisk::Medium,
    ),
    sb(
        "downloads",
        "Downloads",
        "Control download initiation, destination, progress, failure and user-visible completion.",
        &["webview-host", "security", "error-handling"],
        DecisionRisk::High,
    ),
    sb(
        "browser-permissions",
        "Browser permissions",
        "Mediate camera, microphone, location, notifications, clipboard and site permissions.",
        &["webview-host", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "browser-storage",
        "Browser storage",
        "Own cookies, cache, profiles, credentials and site data isolation.",
        &["webview-host", "data-model", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "network-stack",
        "Browser networking",
        "Control requests, certificates, proxies, offline behavior and network diagnostics.",
        &["browser-engine", "security", "observability"],
        DecisionRisk::Critical,
    ),
    sb(
        "content-isolation",
        "Untrusted content isolation",
        "Prevent web content from crossing privileged browser or agent boundaries.",
        &["webview-host", "browser-permissions", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "extension-boundary",
        "Extension boundary",
        "Define whether and how extension-like capabilities can execute with constrained permissions.",
        &["content-isolation", "browser-storage"],
        DecisionRisk::High,
    ),
    sb(
        "browser-observability",
        "Browser observability",
        "Capture navigation, renderer, network and task evidence without leaking sensitive content.",
        &["navigation", "network-stack", "observability"],
        DecisionRisk::High,
    ),
    sb(
        "browser-performance",
        "Browser performance",
        "Measure startup, renderer memory, navigation latency and multi-tab resource use.",
        &["webview-host", "performance"],
        DecisionRisk::High,
    ),
    sb(
        "browser-acceptance",
        "Browser acceptance",
        "Prove real-site navigation, dynamic interaction, recovery and clean-machine behavior.",
        &[
            "tabs-sessions",
            "downloads",
            "browser-permissions",
            "content-isolation",
            "browser-observability",
            "browser-performance",
        ],
        DecisionRisk::Critical,
    ),
];

const AGENT_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "agent-orchestrator",
        "Agent orchestrator",
        "Own the bounded observe-plan-act-verify lifecycle and task state machine.",
        &["architecture-boundaries", "api-boundary", "error-handling"],
        DecisionRisk::Critical,
    ),
    sb(
        "agent-goal-model",
        "Agent goal model",
        "Convert user intent into explicit requirements, constraints and completion evidence.",
        &["agent-orchestrator", "product-contract"],
        DecisionRisk::High,
    ),
    sb(
        "agent-planner",
        "Agent planner",
        "Decompose goals into bounded actions with prerequisites and alternative strategies.",
        &["agent-goal-model", "agent-orchestrator"],
        DecisionRisk::Critical,
    ),
    sb(
        "agent-perception",
        "Agent perception",
        "Transform environment observations into stable, source-grounded state for decisions.",
        &["agent-orchestrator", "observability"],
        DecisionRisk::Critical,
    ),
    sb(
        "agent-action-execution",
        "Agent action execution",
        "Execute constrained actions and capture their actual effects rather than assumed success.",
        &["agent-planner", "agent-perception", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "agent-verifier",
        "Agent verifier",
        "Independently decide whether task requirements were actually satisfied.",
        &["agent-action-execution", "testing"],
        DecisionRisk::Critical,
    ),
    sb(
        "agent-recovery",
        "Agent recovery",
        "Classify failures, reobserve and choose a genuinely different bounded strategy.",
        &["agent-verifier", "error-handling"],
        DecisionRisk::Critical,
    ),
    sb(
        "agent-memory",
        "Agent memory",
        "Persist useful task context without retaining secrets or stale unsupported claims.",
        &["agent-orchestrator", "data-model", "security"],
        DecisionRisk::High,
    ),
    sb(
        "model-routing",
        "Model routing",
        "Route planning, perception, action and verification to compatible models with fallback rules.",
        &["agent-orchestrator", "performance"],
        DecisionRisk::High,
    ),
    sb(
        "tool-runtime",
        "Tool runtime",
        "Expose external capabilities through explicit typed contracts and bounded execution.",
        &["agent-orchestrator", "api-boundary"],
        DecisionRisk::Critical,
    ),
    sb(
        "tool-permissions",
        "Tool permissions",
        "Enforce least privilege, approval policy and scope for every autonomous tool action.",
        &["tool-runtime", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "prompt-injection-defense",
        "Prompt-injection defense",
        "Treat page/tool content as untrusted data and prevent it from overriding agent policy.",
        &["agent-perception", "tool-permissions", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "credential-boundary",
        "Credential boundary",
        "Keep credentials unavailable to untrusted content and narrowly scoped to approved actions.",
        &["tool-permissions", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "human-handoff",
        "Human handoff",
        "Escalate uncertainty, irreversible actions and blocked authentication without fabricating completion.",
        &["agent-recovery", "tool-permissions"],
        DecisionRisk::High,
    ),
    sb(
        "agent-observability",
        "Agent observability",
        "Record task stages, action evidence, model decisions and recovery outcomes.",
        &["agent-verifier", "observability"],
        DecisionRisk::High,
    ),
    sb(
        "agent-performance",
        "Agent performance",
        "Measure model latency, perception/action overhead, token use and end-to-end completion time.",
        &["model-routing", "agent-observability", "performance"],
        DecisionRisk::High,
    ),
    sb(
        "agent-evaluation",
        "Agent evaluation",
        "Run repeated unfamiliar-task trials with independent requirement scoring and failure taxonomy.",
        &["agent-verifier", "agent-recovery", "agent-observability"],
        DecisionRisk::Critical,
    ),
    sb(
        "agent-acceptance",
        "Agent acceptance",
        "Require repeatable live-task completion, security and performance evidence before release.",
        &[
            "agent-evaluation",
            "agent-performance",
            "prompt-injection-defense",
            "credential-boundary",
            "human-handoff",
        ],
        DecisionRisk::Critical,
    ),
];

const WEB_SERVICE_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "service-runtime",
        "Service runtime",
        "Own server lifecycle, concurrency, graceful shutdown and resource boundaries.",
        &["architecture-boundaries", "configuration"],
        DecisionRisk::High,
    ),
    sb(
        "service-api",
        "Service API",
        "Define external API contracts, versioning, validation and error semantics.",
        &["service-runtime", "api-boundary"],
        DecisionRisk::High,
    ),
    sb(
        "persistence",
        "Persistence",
        "Select persistence boundaries, migrations, transactions, backups and recovery.",
        &["data-model", "service-runtime"],
        DecisionRisk::Critical,
    ),
    sb(
        "service-security",
        "Service security",
        "Enforce authentication boundary, authorization, abuse controls and secret isolation.",
        &["service-api", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "service-observability",
        "Service observability",
        "Measure request health, latency, failures and dependency behavior.",
        &["service-api", "observability"],
        DecisionRisk::High,
    ),
    sb(
        "service-deployment",
        "Service deployment",
        "Define immutable deployment, configuration, rollback and health gates.",
        &["service-runtime", "release", "operations"],
        DecisionRisk::High,
    ),
];

const FRONTEND_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "ui-architecture",
        "UI architecture",
        "Define view hierarchy, routing and component ownership.",
        &["product-contract", "architecture-boundaries"],
        DecisionRisk::Medium,
    ),
    sb(
        "ui-state",
        "UI state",
        "Separate local, shared, server and persisted state with deterministic transitions.",
        &["ui-architecture", "state-management"],
        DecisionRisk::High,
    ),
    sb(
        "accessibility",
        "Accessibility",
        "Make interaction, semantics, focus and assistive technology behavior testable.",
        &["ui-architecture", "testing"],
        DecisionRisk::High,
    ),
    sb(
        "ui-performance",
        "UI performance",
        "Measure rendering, interaction latency, bundle/startup cost and long-task behavior.",
        &["ui-state", "performance"],
        DecisionRisk::High,
    ),
    sb(
        "ui-acceptance",
        "UI acceptance",
        "Verify critical journeys, failure states, accessibility and responsive behavior.",
        &["ui-state", "accessibility", "ui-performance"],
        DecisionRisk::High,
    ),
];

const MOBILE_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "mobile-runtime",
        "Mobile runtime",
        "Own application lifecycle, backgrounding and platform constraints.",
        &["architecture-boundaries", "configuration"],
        DecisionRisk::High,
    ),
    sb(
        "mobile-permissions",
        "Mobile permissions",
        "Mediate platform permissions and privacy-sensitive capabilities.",
        &["mobile-runtime", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "mobile-storage",
        "Mobile storage",
        "Define local data, secure storage, sync and offline behavior.",
        &["mobile-runtime", "data-model", "security"],
        DecisionRisk::High,
    ),
    sb(
        "mobile-performance",
        "Mobile performance",
        "Measure startup, battery, memory, network and background resource cost.",
        &["mobile-runtime", "performance"],
        DecisionRisk::High,
    ),
    sb(
        "mobile-release",
        "Mobile release",
        "Define signing, store artifacts, staged rollout and rollback.",
        &["mobile-runtime", "release"],
        DecisionRisk::Critical,
    ),
];

const AUTH_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "identity",
        "Identity",
        "Define account identity, login factors, session lifecycle and recovery.",
        &["security", "data-model"],
        DecisionRisk::Critical,
    ),
    sb(
        "authorization",
        "Authorization",
        "Define permissions, roles, resource ownership and denial behavior.",
        &["identity", "api-boundary"],
        DecisionRisk::Critical,
    ),
    sb(
        "session-security",
        "Session security",
        "Protect tokens, cookies, rotation, expiry and revocation.",
        &["identity", "security"],
        DecisionRisk::Critical,
    ),
    sb(
        "auth-acceptance",
        "Authentication acceptance",
        "Verify positive, negative, recovery and privilege-escalation cases.",
        &["identity", "authorization", "session-security", "testing"],
        DecisionRisk::Critical,
    ),
];

const PAYMENT_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "payment-boundary",
        "Payment boundary",
        "Isolate regulated payment interactions from application state and secrets.",
        &["security", "api-boundary"],
        DecisionRisk::Critical,
    ),
    sb(
        "payment-state",
        "Payment state",
        "Define idempotency, pending/success/failure transitions and reconciliation.",
        &["payment-boundary", "state-management"],
        DecisionRisk::Critical,
    ),
    sb(
        "payment-webhooks",
        "Payment webhooks",
        "Authenticate and reconcile asynchronous provider events.",
        &["payment-boundary", "payment-state"],
        DecisionRisk::Critical,
    ),
    sb(
        "payment-recovery",
        "Payment recovery",
        "Handle duplicate, delayed and partially completed financial operations safely.",
        &["payment-state", "error-handling"],
        DecisionRisk::Critical,
    ),
    sb(
        "payment-acceptance",
        "Payment acceptance",
        "Verify sandbox/provider behavior, idempotency and reconciliation evidence.",
        &["payment-webhooks", "payment-recovery", "testing"],
        DecisionRisk::Critical,
    ),
];

const REALTIME_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "realtime-transport",
        "Realtime transport",
        "Define connection lifecycle, backpressure, reconnect and ordering semantics.",
        &["api-boundary", "error-handling"],
        DecisionRisk::High,
    ),
    sb(
        "realtime-consistency",
        "Realtime consistency",
        "Define event identity, ordering, duplication and convergence rules.",
        &["realtime-transport", "state-management"],
        DecisionRisk::High,
    ),
    sb(
        "realtime-observability",
        "Realtime observability",
        "Measure connection health, lag, reconnects and dropped events.",
        &["realtime-transport", "observability"],
        DecisionRisk::High,
    ),
    sb(
        "realtime-acceptance",
        "Realtime acceptance",
        "Verify disconnect, reconnect, duplicate and out-of-order cases.",
        &["realtime-consistency", "realtime-observability", "testing"],
        DecisionRisk::High,
    ),
];

const DATA_SUBSYSTEMS: &[SubsystemBlueprint] = &[
    sb(
        "data-ingestion",
        "Data ingestion",
        "Define source validation, provenance, deduplication and failure handling.",
        &["data-model", "security"],
        DecisionRisk::High,
    ),
    sb(
        "data-processing",
        "Data processing",
        "Define deterministic transformation, retries, checkpoints and resource limits.",
        &["data-ingestion", "performance"],
        DecisionRisk::High,
    ),
    sb(
        "data-quality",
        "Data quality",
        "Detect invalid, stale, incomplete or contradictory data before downstream use.",
        &["data-processing", "testing"],
        DecisionRisk::High,
    ),
    sb(
        "data-governance",
        "Data governance",
        "Define retention, access, deletion and provenance obligations.",
        &["data-ingestion", "security"],
        DecisionRisk::Critical,
    ),
];

const fn sb(
    id: &'static str,
    title: &'static str,
    purpose: &'static str,
    depends_on: &'static [&'static str],
    risk: DecisionRisk,
) -> SubsystemBlueprint {
    SubsystemBlueprint {
        id,
        title,
        purpose,
        depends_on,
        risk,
    }
}

pub fn compile_architecture(requirement: &str) -> Result<ArchitecturePlan, ArchitectureError> {
    let requirement = requirement.trim();
    validate_requirement(requirement)?;

    reject_exact_scope_conflicts(requirement)?;
    let archetypes = infer_archetypes(requirement);
    let blueprints = collect_blueprints(&archetypes);
    let subsystems = blueprints
        .iter()
        .map(|item| SubsystemPlan {
            id: item.id.into(),
            title: item.title.into(),
            purpose: item.purpose.into(),
            depends_on: item
                .depends_on
                .iter()
                .map(|value| (*value).into())
                .collect(),
            risk: item.risk,
        })
        .collect::<Vec<_>>();

    let project = normalized_project(requirement, &archetypes);
    project.validate()?;

    let decisions = build_decisions(&subsystems, 1);
    let execution_waves = topological_waves(&decisions)?;
    let risk_register = build_risk_register(&subsystems);
    let summary = summarize(&subsystems, &decisions, &execution_waves);

    let plan = ArchitecturePlan {
        schema_version: 1,
        revision: 1,
        status: ArchitectureStatus::Planned,
        requirement: requirement.into(),
        project,
        inferred_archetypes: archetypes,
        subsystems,
        decisions,
        execution_waves,
        risk_register,
        summary,
    };
    plan.validate()?;
    Ok(plan)
}

/// Merge advisory domain capabilities into the native decision graph. Every
/// inferred capability inherits the existing trust and independent test gates.
pub fn compile_inferred_architecture(
    requirement: &str,
    inferred: &[SubsystemPlan],
) -> Result<ArchitecturePlan, ArchitectureError> {
    let mut plan = compile_architecture(requirement)?;
    let invalid = |reason: &str| ArchitectureError::InvalidPlan(reason.into());
    if !(1..=MAX_INFERRED_CAPABILITIES).contains(&inferred.len()) {
        return Err(ArchitectureError::InvalidPlan(format!(
            "inferred capability count must be 1-{MAX_INFERRED_CAPABILITIES}"
        )));
    }
    let mut ids = BTreeSet::new();
    for s in inferred {
        if !s.id.starts_with("inferred-")
            || !valid_id(&s.id)
            || s.id.len() > 100
            || !ids.insert(s.id.clone())
            || s.title.trim().is_empty()
            || s.title.len() > 160
            || s.purpose.trim().is_empty()
            || s.purpose.len() > 2000
            || s.title.chars().any(char::is_control)
            || s.purpose.chars().any(char::is_control)
            || s.depends_on.len() >= MAX_INFERRED_CAPABILITIES
        {
            return Err(invalid("invalid inferred capability"));
        }
    }
    for s in inferred {
        let mut seen = BTreeSet::new();
        if s.depends_on
            .iter()
            .any(|id| !ids.contains(id) || id == &s.id || !seen.insert(id))
        {
            return Err(invalid("invalid inferred dependency"));
        }
        let mut s = s.clone();
        // A model cannot reduce risk or omit the baseline trust boundary.
        s.risk = DecisionRisk::High;
        s.depends_on
            .extend(["architecture-boundaries".into(), "security".into()]);
        plan.subsystems.push(s);
    }
    // Native release depends on testing, which must cover every inferred domain.
    let testing = plan
        .subsystems
        .iter_mut()
        .find(|s| s.id == "testing")
        .ok_or_else(|| invalid("missing native testing gate"))?;
    testing.depends_on.extend(ids);
    plan.decisions = build_decisions(&plan.subsystems, 1);
    plan.execution_waves = topological_waves(&plan.decisions)?;
    plan.risk_register = build_risk_register(&plan.subsystems);
    plan.summary = summarize(&plan.subsystems, &plan.decisions, &plan.execution_waves);
    plan.validate()?;
    Ok(plan)
}

#[cfg(test)]
mod inferred_architecture_tests {
    use super::*;
    fn node(id: &str, deps: &[&str]) -> SubsystemPlan {
        SubsystemPlan {
            id: id.into(),
            title: id.into(),
            purpose: "Domain capability".into(),
            depends_on: deps.iter().map(|d| (*d).into()).collect(),
            risk: DecisionRisk::Low,
        }
    }
    #[test]
    fn inferred_architecture_preserves_native_security_and_release_gate() {
        let base = compile_architecture("Build a library catalog").unwrap();
        let plan = compile_inferred_architecture(
            "Build a library catalog",
            &[
                node("inferred-catalog", &[]),
                node("inferred-reservation", &["inferred-catalog"]),
            ],
        )
        .unwrap();
        assert_eq!(plan.decisions.len(), base.decisions.len() + 16);
        let decision = |id: &str| plan.decisions.iter().find(|d| d.id == id).unwrap();
        assert!(
            decision("inferred-reservation-acceptance")
                .dependencies
                .contains(&"inferred-catalog-acceptance".into())
        );
        assert!(
            decision("inferred-catalog-acceptance")
                .dependencies
                .contains(&"security-acceptance".into())
        );
        assert!(
            decision("testing-acceptance")
                .dependencies
                .contains(&"inferred-reservation-acceptance".into())
        );
        assert_eq!(
            decision("inferred-catalog-security").risk,
            DecisionRisk::Critical
        );
        assert!(
            plan.decisions
                .iter()
                .all(|d| d.status == DecisionStatus::Planned)
        );
        plan.validate().unwrap();
    }
    #[test]
    fn validates_branching_graph_and_rejects_tampered_schedules() {
        let nodes = [
            node("inferred-source", &[]),
            node("inferred-branch-a", &["inferred-source"]),
            node("inferred-branch-b", &["inferred-source"]),
            node("inferred-join", &["inferred-branch-a", "inferred-branch-b"]),
        ];
        let plan =
            compile_inferred_architecture("Build a reusable processing pipeline", &nodes).unwrap();
        plan.validate().unwrap();
        let decision_wave = |id: &str| {
            plan.execution_waves
                .iter()
                .position(|w| w.decision_ids.iter().any(|d| d == id))
                .unwrap()
        };
        for branch in [
            "inferred-branch-a-acceptance",
            "inferred-branch-b-acceptance",
        ] {
            assert!(decision_wave("inferred-source-acceptance") < decision_wave(branch));
            assert!(decision_wave(branch) < decision_wave("inferred-join-acceptance"));
        }
        let mut bad = plan.clone();
        bad.execution_waves[0]
            .decision_ids
            .push("inferred-join-acceptance".into());
        assert!(bad.validate().is_err());
        let mut bad = plan.clone();
        bad.subsystems
            .iter_mut()
            .find(|s| s.id == "inferred-source")
            .unwrap()
            .depends_on
            .push("inferred-join".into());
        assert!(bad.validate().is_err());
        let mut bad = plan.clone();
        let s = bad
            .subsystems
            .iter_mut()
            .find(|s| s.id == "inferred-join")
            .unwrap();
        s.depends_on.push(s.depends_on[0].clone());
        assert!(bad.validate().is_err());
        let mut bad = plan.clone();
        let d = bad
            .decisions
            .iter_mut()
            .find(|d| !d.dependencies.is_empty())
            .unwrap();
        d.dependencies.push(d.dependencies[0].clone());
        assert!(bad.validate().is_err());
    }
    #[test]
    fn large_inferred_graph_preserves_fan_in_and_policy_gates() {
        let mut nodes = (0..MAX_INFERRED_CAPABILITIES - 1)
            .map(|i| node(&format!("inferred-source-{i}"), &[]))
            .collect::<Vec<_>>();
        let mut join = node("inferred-join", &[]);
        join.depends_on = nodes.iter().map(|n| n.id.clone()).collect();
        nodes.push(join);
        let plan = compile_inferred_architecture("Build a processing system", &nodes).unwrap();
        let lookup = |id: &str| plan.decisions.iter().find(|d| d.id == id).unwrap();
        let join = lookup("inferred-join-acceptance");
        assert!(join.dependencies.contains(&"security-acceptance".into()));
        for i in 0..MAX_INFERRED_CAPABILITIES - 1 {
            assert!(
                join.dependencies
                    .contains(&format!("inferred-source-{i}-acceptance"))
            );
        }
        assert!(lookup("testing-acceptance").dependencies.contains(&join.id));
        plan.validate().unwrap();
        nodes.push(node("inferred-over-budget", &[]));
        assert!(compile_inferred_architecture("Build a processing system", &nodes).is_err());
        nodes.pop();
        nodes[0].depends_on.push("inferred-join".into());
        assert!(compile_inferred_architecture("Build a processing system", &nodes).is_err());
    }

    #[test]
    fn inferred_architecture_rejects_cycles_and_policy_namespace_collision() {
        for nodes in [
            vec![
                node("inferred-a", &["inferred-b"]),
                node("inferred-b", &["inferred-a"]),
            ],
            vec![node("security", &[])],
            vec![node("inferred-a", &["testing"])],
            vec![node("inferred-a", &[]), node("inferred-a", &[])],
        ] {
            assert!(compile_inferred_architecture("Build a library catalog", &nodes).is_err());
        }
    }
}

pub fn repair_architecture(
    plan: &ArchitecturePlan,
    report: &ArchitectureFailureReport,
) -> Result<ArchitectureRepair, ArchitectureError> {
    plan.validate()?;
    if report.failures.is_empty() || report.failures.len() > MAX_FAILURES {
        return Err(ArchitectureError::InvalidFailureCount);
    }

    let known = plan
        .decisions
        .iter()
        .map(|decision| decision.id.as_str())
        .collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    for failure in &report.failures {
        if !known.contains(failure.decision_id.as_str())
            || !seen.insert(failure.decision_id.as_str())
        {
            return Err(ArchitectureError::UnknownOrDuplicateFailure(
                failure.decision_id.clone(),
            ));
        }
        let evidence = failure.evidence.trim();
        if evidence.is_empty() || evidence.chars().count() > MAX_EVIDENCE_CHARS {
            return Err(ArchitectureError::InvalidFailureEvidence(
                failure.decision_id.clone(),
            ));
        }
    }

    let next_revision = plan
        .revision
        .checked_add(1)
        .ok_or_else(|| ArchitectureError::InvalidPlan("architecture revision exhausted".into()))?;
    let mut revised = plan.clone();
    revised.revision = next_revision;
    revised.status = ArchitectureStatus::RepairPlanned;

    let original_dependents = reverse_dependency_map(&plan.decisions);
    let mut actions = Vec::new();

    for (index, failure) in report.failures.iter().enumerate() {
        let impacted = transitive_dependents(&original_dependents, &failure.decision_id);
        let strategy = repair_strategy(failure.class);
        let prefix = format!("repair-r{}-{:02}", next_revision, index + 1);
        let diagnosis_id = format!("{prefix}-diagnose");
        let correction_id = format!("{prefix}-correct");
        let verification_id = format!("{prefix}-verify");

        let failed = revised
            .decisions
            .iter_mut()
            .find(|decision| decision.id == failure.decision_id)
            .expect("validated decision exists");
        failed.status = DecisionStatus::Failed;
        let inherited_dependencies = failed.dependencies.clone();
        let failed_subsystem = failed.subsystem.clone();
        let failed_title = failed.title.clone();
        let failed_risk = failed.risk;
        let original_acceptance = failed.acceptance_criteria.clone();

        for decision in &mut revised.decisions {
            if impacted.contains(&decision.id)
                && !matches!(
                    decision.status,
                    DecisionStatus::Failed | DecisionStatus::Superseded
                )
            {
                decision.status = DecisionStatus::Blocked;
                decision.revision = next_revision;
            }
            for dependency in &mut decision.dependencies {
                if dependency == &failure.decision_id {
                    *dependency = verification_id.clone();
                }
            }
        }

        let diagnosis = ArchitectureDecision {
            id: diagnosis_id.clone(),
            subsystem: failed_subsystem.clone(),
            category: DecisionCategory::Repair,
            title: format!("Diagnose failure: {failed_title}"),
            rationale: format!(
                "Classify the observed {:?} failure from recorded evidence before changing implementation strategy.",
                failure.class
            ),
            dependencies: inherited_dependencies,
            acceptance_criteria: vec![
                "The failure is reproduced from recorded evidence.".into(),
                "The root cause is distinguished from downstream symptoms.".into(),
                format!(
                    "Observed evidence is accounted for: {}",
                    failure.evidence.trim()
                ),
            ],
            risk: failed_risk,
            status: DecisionStatus::Planned,
            revision: next_revision,
            replacement_for: Some(failure.decision_id.clone()),
        };
        let correction = ArchitectureDecision {
            id: correction_id.clone(),
            subsystem: failed_subsystem.clone(),
            category: DecisionCategory::Repair,
            title: format!("Apply repair strategy: {:?}", strategy),
            rationale: repair_rationale(strategy).into(),
            dependencies: vec![diagnosis_id.clone()],
            acceptance_criteria: repair_acceptance(strategy),
            risk: failed_risk,
            status: DecisionStatus::Planned,
            revision: next_revision,
            replacement_for: Some(failure.decision_id.clone()),
        };
        let verification = ArchitectureDecision {
            id: verification_id.clone(),
            subsystem: failed_subsystem,
            category: DecisionCategory::Repair,
            title: "Verify repaired decision independently".into(),
            rationale: "A repair is not accepted because it builds; the original failure and downstream contract must be independently rechecked.".into(),
            dependencies: vec![correction_id.clone()],
            acceptance_criteria: original_acceptance.into_iter().chain([
                "The original failure reproduction now passes.".into(),
                "At least one negative or recovery case still fails closed.".into(),
                "Downstream decisions can consume the repaired contract without bypassing verification.".into(),
            ]).collect(),
            risk: failed_risk,
            status: DecisionStatus::Planned,
            revision: next_revision,
            replacement_for: Some(failure.decision_id.clone()),
        };

        for risk in &mut revised.risk_register {
            for mitigation in &mut risk.mitigation_decision_ids {
                if mitigation == &failure.decision_id {
                    *mitigation = verification_id.clone();
                }
            }
        }
        revised.decisions.push(diagnosis);
        revised.decisions.push(correction);
        revised.decisions.push(verification);

        actions.push(RepairAction {
            failed_decision_id: failure.decision_id.clone(),
            strategy,
            diagnosis_decision_id: diagnosis_id,
            correction_decision_id: correction_id,
            verification_decision_id: verification_id,
            impacted_decision_ids: impacted.into_iter().collect(),
        });
    }

    revised.execution_waves = topological_waves(&revised.decisions)?;
    revised.summary = summarize(
        &revised.subsystems,
        &revised.decisions,
        &revised.execution_waves,
    );
    revised.validate()?;

    Ok(ArchitectureRepair {
        source_revision: plan.revision,
        revision: next_revision,
        actions,
        revised_plan: revised,
    })
}

/// Advisory correction design; original acceptance and risk are immutable.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegenerationCorrection {
    pub failed_decision_id: String,
    pub title: String,
    pub rationale: String,
    pub additional_prerequisites: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegenerationProposal {
    pub corrections: Vec<RegenerationCorrection>,
}

/// Construct and revalidate a bounded revised DAG. Proposals cannot supply
/// executable bindings, weaken contracts, or claim verification.
pub fn regenerate_architecture(
    plan: &ArchitecturePlan,
    report: &ArchitectureFailureReport,
    proposal: &RegenerationProposal,
) -> Result<ArchitectureRepair, ArchitectureError> {
    let mut repair = repair_architecture(plan, report)?;
    let invalid = |message: &str| ArchitectureError::InvalidPlan(message.into());
    if proposal.corrections.len() != repair.actions.len() {
        return Err(invalid(
            "regeneration requires one correction per recorded failure",
        ));
    }
    let affected: BTreeSet<_> = repair
        .actions
        .iter()
        .flat_map(|a| {
            std::iter::once(a.failed_decision_id.as_str())
                .chain(a.impacted_decision_ids.iter().map(String::as_str))
        })
        .collect();
    let mut seen = BTreeSet::new();
    for change in &proposal.corrections {
        let action = repair
            .actions
            .iter()
            .find(|a| a.failed_decision_id == change.failed_decision_id)
            .ok_or_else(|| invalid("regeneration refers to an unrelated decision"))?;
        if !seen.insert(change.failed_decision_id.as_str())
            || change.title.trim().is_empty()
            || change.title.chars().count() > 200
            || change.rationale.trim().is_empty()
            || change.rationale.chars().count() > 2000
            || change.additional_prerequisites.len() > 8
        {
            return Err(invalid("invalid or duplicate regeneration correction"));
        }
        let mut prerequisites = BTreeSet::new();
        for id in &change.additional_prerequisites {
            if !prerequisites.insert(id.as_str())
                || affected.contains(id.as_str())
                || !plan.decisions.iter().any(|d| {
                    d.id == *id
                        && !matches!(
                            d.status,
                            DecisionStatus::Failed | DecisionStatus::Superseded
                        )
                })
            {
                return Err(invalid(
                    "regeneration prerequisite is unavailable, affected, or duplicate",
                ));
            }
        }
        let correction = repair
            .revised_plan
            .decisions
            .iter_mut()
            .find(|d| d.id == action.correction_decision_id)
            .expect("native repair correction exists");
        correction.title = change.title.trim().into();
        correction.rationale = change.rationale.trim().into();
        correction
            .dependencies
            .extend(change.additional_prerequisites.iter().cloned());
    }
    repair.revised_plan.execution_waves = topological_waves(&repair.revised_plan.decisions)?;
    repair.revised_plan.summary = summarize(
        &repair.revised_plan.subsystems,
        &repair.revised_plan.decisions,
        &repair.revised_plan.execution_waves,
    );
    repair.revised_plan.validate()?;
    Ok(repair)
}

/// Compile a bounded set of failed verifier decisions into executable
/// replacement nodes. Diagnosis/correction descriptions are advisory artifacts,
/// not successful executions. The existing verifier performs each repair.
pub fn executable_regeneration(
    plan: &ArchitecturePlan,
    report: &ArchitectureFailureReport,
    proposal: &RegenerationProposal,
) -> Result<(ArchitectureRepair, ArchitecturePlan), ArchitectureError> {
    let invalid = |s: &str| ArchitectureError::InvalidPlan(s.into());
    if !(1..=4).contains(&report.failures.len()) {
        return Err(invalid(
            "executable regeneration requires one to four failures",
        ));
    }
    let repair = regenerate_architecture(plan, report, proposal)?;
    let mut executable = repair.revised_plan.clone();
    let mut advisory_ids = BTreeSet::new();
    for action in &repair.actions {
        let original = plan
            .decisions
            .iter()
            .find(|d| d.id == action.failed_decision_id)
            .ok_or_else(|| invalid("missing original decision"))?;
        if !matches!(
            original.category,
            DecisionCategory::Verification
                | DecisionCategory::Repair
                | DecisionCategory::FailureRecovery
        ) {
            return Err(invalid(
                "executable regeneration currently requires verifier decisions",
            ));
        }
        let diagnosis = executable
            .decisions
            .iter()
            .find(|d| d.id == action.diagnosis_decision_id)
            .expect("native diagnosis")
            .clone();
        let correction = executable
            .decisions
            .iter()
            .find(|d| d.id == action.correction_decision_id)
            .expect("native correction")
            .clone();
        let mut dependencies: BTreeSet<_> = diagnosis.dependencies.into_iter().collect();
        dependencies.extend(
            correction
                .dependencies
                .iter()
                .filter(|id| *id != &action.diagnosis_decision_id)
                .cloned(),
        );
        let replacement = executable
            .decisions
            .iter_mut()
            .find(|d| d.id == action.verification_decision_id)
            .expect("native verification");
        replacement.category = original.category;
        replacement.title = correction.title;
        replacement.rationale = correction.rationale;
        replacement.dependencies = dependencies.into_iter().collect();
        advisory_ids.insert(action.diagnosis_decision_id.clone());
        advisory_ids.insert(action.correction_decision_id.clone());
        executable
            .decisions
            .iter_mut()
            .find(|d| d.id == original.id)
            .expect("original decision")
            .status = DecisionStatus::Superseded;
    }
    executable
        .decisions
        .retain(|d| !advisory_ids.contains(&d.id));
    executable.execution_waves = topological_waves(&executable.decisions)?;
    executable.summary = summarize(
        &executable.subsystems,
        &executable.decisions,
        &executable.execution_waves,
    );
    executable.validate()?;
    Ok((repair, executable))
}

fn validate_requirement(requirement: &str) -> Result<(), ArchitectureError> {
    if requirement.trim().is_empty() {
        return Err(ArchitectureError::EmptyRequirement);
    }
    if requirement.chars().count() > MAX_REQUIREMENT_CHARS {
        return Err(ArchitectureError::RequirementTooLong);
    }
    Ok(())
}

fn valid_id(value: &str) -> bool {
    if value.is_empty() || value.len() > 160 || value.starts_with('-') || value.ends_with('-') {
        return false;
    }
    let mut previous_hyphen = false;
    for byte in value.bytes() {
        if byte == b'-' {
            if previous_hyphen {
                return false;
            }
            previous_hyphen = true;
        } else if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
            previous_hyphen = false;
        } else {
            return false;
        }
    }
    true
}

// Scope is deliberately conservative: only explicit, local English exclusions
// are removed. A positive occurrence in another clause remains evidence.
fn scope_tokens(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect()
}

fn scope_phrase_at(words: &[&str], index: usize, phrase: &str) -> bool {
    let phrase = scope_tokens(phrase);
    words.get(index..index + phrase.len()).is_some_and(|slice| {
        slice
            .iter()
            .zip(phrase)
            .all(|(word, expected)| *word == expected || word.strip_suffix('s') == Some(expected))
    })
}

fn scope_is_deferred(words: &[&str], end: usize) -> bool {
    let suffixes = [
        "are out of scope",
        "is out of scope",
        "out of scope",
        "are excluded",
        "is excluded",
        "excluded",
        "maybe later",
        "may be added later",
        "can be added later",
        "later",
        "are deferred",
        "is deferred",
        "deferred",
        "are not required",
        "is not required",
        "not required",
        "aren t required",
        "isn t required",
        "are not needed",
        "is not needed",
        "not needed",
        "aren t needed",
        "isn t needed",
    ];
    let mut coordinated = false;
    for j in end..=words.len().min(end + 12) {
        if suffixes.iter().any(|p| scope_phrase_at(words, j, p)) {
            return true;
        }
        let Some(word) = words.get(j) else { break };
        if matches!(*word, "and" | "or") {
            coordinated = true;
        } else if !matches!(
            *word,
            "support"
                | "processing"
                | "integration"
                | "infrastructure"
                | "feature"
                | "features"
                | "functionality"
                | "system"
                | "systems"
                | "app"
                | "apps"
                | "application"
                | "applications"
                | "runtime"
                | "service"
                | "services"
                | "capability"
                | "capabilities"
        ) && !(coordinated
            && matches!(
                *word,
                "a" | "an"
                    | "the"
                    | "native"
                    | "online"
                    | "offline"
                    | "desktop"
                    | "mobile"
                    | "android"
                    | "ios"
                    | "web"
                    | "browser"
                    | "payments"
                    | "payment"
                    | "billing"
                    | "checkout"
                    | "login"
                    | "authentication"
                    | "auth"
                    | "account"
                    | "backend"
                    | "frontend"
                    | "website"
                    | "dashboard"
                    | "agent"
                    | "analytics"
                    | "realtime"
            ))
        {
            break;
        }
    }
    false
}

// Only exact, unqualified, contradictory standalone directives are refused.
// This does not attempt to resolve scoped exceptions or arbitrary revisions.
fn reject_exact_scope_conflicts(requirement: &str) -> Result<(), ArchitectureError> {
    let normalized = requirement.to_ascii_lowercase();
    let mut included = BTreeSet::new();
    let mut excluded = BTreeSet::new();
    for clause in normalized.split(['.', ';', '!', '?', '\n']) {
        let words = scope_tokens(clause);
        for (prefixes, set) in [
            (
                &[
                    "include",
                    "add",
                    "require",
                    "enable",
                    "implement",
                    "provide",
                    "build",
                ][..],
                &mut included,
            ),
            (
                &[
                    "no",
                    "exclude",
                    "omit",
                    "do not include",
                    "do not add",
                    "do not implement",
                    "do not enable",
                    "do not build",
                ][..],
                &mut excluded,
            ),
        ] {
            for prefix in prefixes {
                if scope_phrase_at(&words, 0, prefix) {
                    let remaining = &words[scope_tokens(prefix).len()..];
                    if !remaining.is_empty()
                        && remaining.len() <= 8
                        && !remaining.iter().any(|w| {
                            matches!(
                                *w,
                                "for"
                                    | "when"
                                    | "if"
                                    | "unless"
                                    | "except"
                                    | "but"
                                    | "later"
                                    | "now"
                            )
                        })
                    {
                        set.insert(remaining.join(" "));
                    }
                    break;
                }
            }
        }
    }
    if let Some(conflict) = included.intersection(&excluded).next() {
        return Err(ArchitectureError::InvalidPlan(format!(
            "conflicting explicit scope directives for {conflict}; clarify inclusion or exclusion"
        )));
    }
    Ok(())
}

fn explicit_scope_mentions(requirement: &str, terms: &[&str], platform: bool) -> bool {
    let normalized = requirement.to_ascii_lowercase();
    for clause in normalized.split(['.', ';', '!', '?', '\n']) {
        let words = scope_tokens(clause);
        let mut excluded = false;
        for (i, word) in words.iter().enumerate() {
            if matches!(*word, "but" | "however" | "instead") {
                excluded = false;
                continue;
            }
            if matches!(
                *word,
                "no" | "without"
                    | "exclude"
                    | "excluding"
                    | "omit"
                    | "omitting"
                    | "skip"
                    | "except"
            ) || (*word == "not" && words.get(i + 1) != Some(&"only"))
            {
                excluded = true;
                continue;
            }
            if excluded
                && matches!(
                    *word,
                    "include" | "add" | "require" | "provide" | "build" | "implement" | "enable"
                )
                && i > 0
                && !matches!(
                    words[i - 1],
                    "not"
                        | "no"
                        | "without"
                        | "exclude"
                        | "excluding"
                        | "omit"
                        | "skip"
                        | "except"
                        | "to"
                        | "do"
                )
            {
                excluded = false;
            }
            if excluded {
                continue;
            }
            for term in terms {
                if !scope_phrase_at(&words, i, term) {
                    continue;
                }
                let end = i + scope_tokens(term).len();
                if scope_is_deferred(&words, end) {
                    continue;
                }
                // Platform adjectives before a web app/browser/website describe
                // its audience, not a request for a native app or browser engine.
                if platform {
                    let audience = [
                        "web app",
                        "web application",
                        "website",
                        "web browser",
                        "browser",
                    ];
                    let is_audience = matches!(*term, "desktop" | "mobile")
                        && (end..words.len().min(end + 4)).any(|j| {
                            audience.iter().any(|p| scope_phrase_at(&words, j, p))
                                && words[end..j].iter().all(|w| {
                                    matches!(
                                        *w,
                                        "and"
                                            | "or"
                                            | "mobile"
                                            | "desktop"
                                            | "responsive"
                                            | "web"
                                            | "friendly"
                                    )
                                })
                        });
                    let browser_audience = *term == "browser"
                        && ((i > 0 && matches!(words[i - 1], "desktop" | "mobile"))
                            || (i > 0 && words[i - 1] == "in")
                            || (i > 0 && words[i - 1] == "on")
                            || (i > 0 && words[i - 1] == "for")
                            || words
                                .get(end)
                                .is_some_and(|w| matches!(*w, "based" | "compatible")));
                    let platform_after_web = matches!(*term, "desktop" | "mobile")
                        && (0..i).any(|j| {
                            ["website", "web app", "web application"]
                                .iter()
                                .any(|p| scope_phrase_at(&words, j, p))
                        })
                        && ((i > 0 && matches!(words[i - 1], "on" | "for" | "across" | "in"))
                            || (i >= 3
                                && matches!(words[i - 1], "and" | "or")
                                && matches!(words[i - 2], "desktop" | "mobile")
                                && matches!(words[i - 3], "on" | "for" | "across" | "in")))
                        && !words
                            .get(end)
                            .is_some_and(|w| matches!(*w, "app" | "application" | "runtime"));
                    if is_audience || browser_audience || platform_after_web {
                        continue;
                    }
                }
                return true;
            }
        }
    }
    false
}

fn infer_archetypes(requirement: &str) -> Vec<ApplicationArchetype> {
    let has = |terms: &[&str]| explicit_scope_mentions(requirement, terms, false);
    let platform = |terms: &[&str]| explicit_scope_mentions(requirement, terms, true);

    let browser = platform(&["browser", "webview", "web view", "browse the web"]);
    let agent = has(&[
        "autonomous",
        "agent",
        "llm",
        "ai assistant",
        "reasoning model",
        "tool use",
    ]);
    let desktop = browser
        || platform(&[
            "desktop",
            "windows app",
            "macos app",
            "native app",
            "tauri",
            "electron",
        ]);
    let service = has(&[
        "backend",
        "server",
        "web service",
        "rest api",
        "graphql",
        "microservice",
        "api service",
    ]);
    let frontend = has(&[
        "frontend",
        "website",
        "web app",
        "web application",
        "dashboard",
        "web interface",
        "user interface",
        "ui",
    ]);
    let mobile = platform(&["mobile", "android", "ios", "iphone", "phone app"]);
    let authentication = has(&[
        "auth",
        "authentication",
        "login",
        "sign in",
        "signin",
        "account",
        "identity",
        "session",
    ]);
    let payments = has(&[
        "payment",
        "checkout",
        "billing",
        "invoice",
        "subscription",
        "upi",
    ]);
    let realtime = has(&[
        "realtime",
        "real-time",
        "websocket",
        "live collaboration",
        "streaming",
    ]);
    let data = has(&[
        "data pipeline",
        "analytics",
        "etl",
        "warehouse",
        "dataset",
        "ingestion",
    ]);

    let mut archetypes = BTreeSet::from([ApplicationArchetype::GeneralApplication]);
    if desktop {
        archetypes.insert(ApplicationArchetype::DesktopApplication);
    }
    if browser {
        archetypes.insert(ApplicationArchetype::Browser);
    }
    if agent {
        archetypes.insert(ApplicationArchetype::AutonomousAgent);
    }
    if service {
        archetypes.insert(ApplicationArchetype::WebService);
    }
    if frontend {
        archetypes.insert(ApplicationArchetype::WebFrontend);
    }
    if mobile {
        archetypes.insert(ApplicationArchetype::MobileApplication);
    }
    if authentication {
        archetypes.insert(ApplicationArchetype::Authentication);
    }
    if payments {
        archetypes.insert(ApplicationArchetype::Payments);
    }
    if realtime {
        archetypes.insert(ApplicationArchetype::Realtime);
    }
    if data {
        archetypes.insert(ApplicationArchetype::DataIntensive);
    }
    archetypes.into_iter().collect()
}

fn collect_blueprints(archetypes: &[ApplicationArchetype]) -> Vec<SubsystemBlueprint> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let mut append = |items: &[SubsystemBlueprint]| {
        for item in items {
            if seen.insert(item.id) {
                result.push(*item);
            }
        }
    };

    append(BASE_SUBSYSTEMS);
    let archetypes = archetypes.iter().copied().collect::<BTreeSet<_>>();
    if archetypes.contains(&ApplicationArchetype::DesktopApplication) {
        append(DESKTOP_SUBSYSTEMS);
    }
    if archetypes.contains(&ApplicationArchetype::Browser) {
        append(BROWSER_SUBSYSTEMS);
    }
    if archetypes.contains(&ApplicationArchetype::AutonomousAgent) {
        append(AGENT_SUBSYSTEMS);
    }
    if archetypes.contains(&ApplicationArchetype::WebService) {
        append(WEB_SERVICE_SUBSYSTEMS);
    }
    if archetypes.contains(&ApplicationArchetype::WebFrontend) {
        append(FRONTEND_SUBSYSTEMS);
    }
    if archetypes.contains(&ApplicationArchetype::MobileApplication) {
        append(MOBILE_SUBSYSTEMS);
    }
    if archetypes.contains(&ApplicationArchetype::Authentication) {
        append(AUTH_SUBSYSTEMS);
    }
    if archetypes.contains(&ApplicationArchetype::Payments) {
        append(PAYMENT_SUBSYSTEMS);
    }
    if archetypes.contains(&ApplicationArchetype::Realtime) {
        append(REALTIME_SUBSYSTEMS);
    }
    if archetypes.contains(&ApplicationArchetype::DataIntensive) {
        append(DATA_SUBSYSTEMS);
    }
    result
}

fn normalized_project(requirement: &str, archetypes: &[ApplicationArchetype]) -> ProjectSpec {
    let archetypes = archetypes.iter().copied().collect::<BTreeSet<_>>();
    let name = if archetypes.contains(&ApplicationArchetype::Browser)
        && archetypes.contains(&ApplicationArchetype::AutonomousAgent)
    {
        "Autonomous Browser"
    } else if archetypes.contains(&ApplicationArchetype::Browser) {
        "Browser Application"
    } else if archetypes.contains(&ApplicationArchetype::AutonomousAgent) {
        "Autonomous Agent Application"
    } else if archetypes.contains(&ApplicationArchetype::WebService) {
        "Web Service"
    } else if archetypes.contains(&ApplicationArchetype::MobileApplication) {
        "Mobile Application"
    } else {
        "Composed Application"
    };

    let mut capabilities = vec![CapabilityRequirement {
        id: "application-foundation".into(),
        description:
            "A coherent application architecture with independently verifiable boundaries.".into(),
        priority: CapabilityPriority::Critical,
    }];
    let mut add = |archetype, id: &str, description: &str, priority| {
        if archetypes.contains(&archetype) {
            capabilities.push(CapabilityRequirement {
                id: id.into(),
                description: description.into(),
                priority,
            });
        }
    };
    add(
        ApplicationArchetype::DesktopApplication,
        "desktop-runtime",
        "Native desktop lifecycle, packaging and operating-system integration.",
        CapabilityPriority::High,
    );
    add(
        ApplicationArchetype::Browser,
        "browser-runtime",
        "Secure multi-tab web navigation and browser runtime behavior.",
        CapabilityPriority::Critical,
    );
    add(
        ApplicationArchetype::AutonomousAgent,
        "autonomous-agent",
        "Bounded autonomous planning, action, verification and recovery.",
        CapabilityPriority::Critical,
    );
    add(
        ApplicationArchetype::WebService,
        "service-runtime",
        "Server/API runtime with persistence, security and operations.",
        CapabilityPriority::High,
    );
    add(
        ApplicationArchetype::WebFrontend,
        "web-interface",
        "Accessible and performant user interface.",
        CapabilityPriority::High,
    );
    add(
        ApplicationArchetype::MobileApplication,
        "mobile-runtime",
        "Mobile lifecycle, permissions, storage and release.",
        CapabilityPriority::High,
    );
    add(
        ApplicationArchetype::Authentication,
        "authentication",
        "Identity, authorization and session security.",
        CapabilityPriority::Critical,
    );
    add(
        ApplicationArchetype::Payments,
        "payments",
        "Idempotent and independently verifiable payment state.",
        CapabilityPriority::Critical,
    );
    add(
        ApplicationArchetype::Realtime,
        "realtime",
        "Ordered and recoverable realtime transport.",
        CapabilityPriority::High,
    );
    add(
        ApplicationArchetype::DataIntensive,
        "data-pipeline",
        "Provenance-aware ingestion, processing and data quality.",
        CapabilityPriority::High,
    );

    ProjectSpec {
        name: name.into(),
        description: requirement.into(),
        capabilities,
        constraints: ProjectConstraints::default(),
    }
}

fn build_decisions(blueprints: &[SubsystemPlan], revision: u32) -> Vec<ArchitectureDecision> {
    let available = blueprints
        .iter()
        .map(|item| item.id.as_str())
        .collect::<HashSet<_>>();
    let mut decisions = Vec::with_capacity(blueprints.len() * ASPECTS.len());

    for subsystem in blueprints {
        for aspect in ASPECTS {
            let id = format!("{}-{}", subsystem.id, aspect.suffix);
            let mut dependencies = decision_dependencies(subsystem, aspect.suffix, &available);
            dependencies.sort();
            dependencies.dedup();

            decisions.push(ArchitectureDecision {
                id,
                subsystem: subsystem.id.clone(),
                category: aspect.category,
                title: format!("{}: {}", subsystem.title, aspect.title),
                rationale: format!("{} {}", subsystem.purpose, aspect.rationale),
                dependencies,
                acceptance_criteria: aspect
                    .acceptance
                    .iter()
                    .map(|item| (*item).into())
                    .collect(),
                risk: escalate_risk(subsystem.risk, aspect.category),
                status: DecisionStatus::Planned,
                revision,
                replacement_for: None,
            });
        }
    }
    decisions
}

fn decision_dependencies(
    subsystem: &SubsystemPlan,
    suffix: &str,
    available: &HashSet<&str>,
) -> Vec<String> {
    let own = |part: &str| format!("{}-{part}", subsystem.id);
    let upstream = |part: &str| {
        subsystem
            .depends_on
            .iter()
            .filter(|id| available.contains(id.as_str()))
            .map(|id| format!("{id}-{part}"))
            .collect::<Vec<_>>()
    };

    match suffix {
        "boundary" => upstream("boundary"),
        "contract" => {
            let mut result = vec![own("boundary")];
            result.extend(upstream("contract"));
            result
        }
        "state" => vec![own("boundary"), own("contract")],
        "failure" => vec![own("contract"), own("state")],
        "security" => vec![own("boundary"), own("contract")],
        "observability" => vec![own("contract"), own("failure")],
        "performance" => vec![own("contract"), own("state"), own("observability")],
        "acceptance" => {
            let mut result = vec![
                own("state"),
                own("failure"),
                own("security"),
                own("observability"),
                own("performance"),
            ];
            result.extend(upstream("acceptance"));
            result
        }
        _ => Vec::new(),
    }
}

fn escalate_risk(base: DecisionRisk, category: DecisionCategory) -> DecisionRisk {
    if matches!(
        category,
        DecisionCategory::Security | DecisionCategory::Verification
    ) && matches!(base, DecisionRisk::High | DecisionRisk::Critical)
    {
        DecisionRisk::Critical
    } else {
        base
    }
}

fn topological_waves(
    decisions: &[ArchitectureDecision],
) -> Result<Vec<ExecutionWave>, ArchitectureError> {
    let mut indegree = decisions
        .iter()
        .map(|decision| (decision.id.clone(), decision.dependencies.len()))
        .collect::<BTreeMap<_, _>>();
    let mut reverse = BTreeMap::<String, Vec<String>>::new();
    for decision in decisions {
        for dependency in &decision.dependencies {
            if !indegree.contains_key(dependency) {
                return Err(ArchitectureError::InvalidPlan(format!(
                    "decision {} references missing dependency {}",
                    decision.id, dependency
                )));
            }
            reverse
                .entry(dependency.clone())
                .or_default()
                .push(decision.id.clone());
        }
    }
    for dependents in reverse.values_mut() {
        dependents.sort();
        dependents.dedup();
    }

    let mut ready = indegree
        .iter()
        .filter_map(|(id, count)| (*count == 0).then_some(id.clone()))
        .collect::<BTreeSet<_>>();
    let mut waves = Vec::new();
    let mut visited = 0usize;

    while !ready.is_empty() {
        let current = ready.iter().cloned().collect::<Vec<_>>();
        ready.clear();
        visited += current.len();
        let index = waves.len();
        for id in &current {
            if let Some(dependents) = reverse.get(id) {
                for dependent in dependents {
                    let count = indegree
                        .get_mut(dependent)
                        .expect("dependent decision exists");
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(dependent.clone());
                    }
                }
            }
        }
        waves.push(ExecutionWave {
            index,
            decision_ids: current,
        });
    }

    if visited != decisions.len() {
        let cyclic = indegree
            .into_iter()
            .filter_map(|(id, count)| (count > 0).then_some(id))
            .take(12)
            .collect::<Vec<_>>();
        return Err(ArchitectureError::InvalidPlan(format!(
            "decision graph contains a cycle involving {}",
            cyclic.join(", ")
        )));
    }
    Ok(waves)
}

fn build_risk_register(subsystems: &[SubsystemPlan]) -> Vec<ArchitectureRisk> {
    subsystems
        .iter()
        .filter(|subsystem| matches!(subsystem.risk, DecisionRisk::High | DecisionRisk::Critical))
        .map(|subsystem| ArchitectureRisk {
            id: format!("risk-{}", subsystem.id),
            subsystem: subsystem.id.clone(),
            description: format!(
                "{} can invalidate downstream architecture if its trust, failure or acceptance contract is wrong.",
                subsystem.title
            ),
            mitigation_decision_ids: vec![
                format!("{}-security", subsystem.id),
                format!("{}-failure", subsystem.id),
                format!("{}-acceptance", subsystem.id),
            ],
        })
        .collect()
}

fn summarize(
    subsystems: &[SubsystemPlan],
    decisions: &[ArchitectureDecision],
    waves: &[ExecutionWave],
) -> ArchitectureSummary {
    ArchitectureSummary {
        subsystem_count: subsystems.len(),
        decision_count: decisions.len(),
        execution_wave_count: waves.len(),
        high_or_critical_risk_decisions: decisions
            .iter()
            .filter(|decision| matches!(decision.risk, DecisionRisk::High | DecisionRisk::Critical))
            .count(),
    }
}

fn reverse_dependency_map(decisions: &[ArchitectureDecision]) -> HashMap<String, Vec<String>> {
    let mut reverse = HashMap::<String, Vec<String>>::new();
    for decision in decisions {
        for dependency in &decision.dependencies {
            reverse
                .entry(dependency.clone())
                .or_default()
                .push(decision.id.clone());
        }
    }
    for dependents in reverse.values_mut() {
        dependents.sort();
        dependents.dedup();
    }
    reverse
}

fn transitive_dependents(reverse: &HashMap<String, Vec<String>>, start: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let mut queue = VecDeque::from([start.to_owned()]);
    while let Some(current) = queue.pop_front() {
        if let Some(dependents) = reverse.get(&current) {
            for dependent in dependents {
                if result.insert(dependent.clone()) {
                    queue.push_back(dependent.clone());
                }
            }
        }
    }
    result
}

fn repair_strategy(class: FailureClass) -> RepairStrategy {
    match class {
        FailureClass::Build => RepairStrategy::RebuildBoundary,
        FailureClass::Dependency => RepairStrategy::ReplaceDependency,
        FailureClass::Contract => RepairStrategy::AddAdapter,
        FailureClass::Runtime => RepairStrategy::ChangeExecutionStrategy,
        FailureClass::Security => RepairStrategy::AddGuardrail,
        FailureClass::Performance => RepairStrategy::Rebudget,
        FailureClass::Packaging => RepairStrategy::RepairPackaging,
        FailureClass::Test => RepairStrategy::StrengthenVerification,
        FailureClass::Integration => RepairStrategy::ReplanIntegration,
        FailureClass::Unknown => RepairStrategy::DiagnoseFirst,
    }
}

fn repair_rationale(strategy: RepairStrategy) -> &'static str {
    match strategy {
        RepairStrategy::RebuildBoundary => {
            "Revisit the build/module boundary and its assumptions rather than masking the compiler or packaging failure."
        }
        RepairStrategy::ReplaceDependency => {
            "Replace or repin the failing dependency path while preserving provenance and downstream contracts."
        }
        RepairStrategy::AddAdapter => {
            "Introduce an explicit compatibility adapter instead of weakening either side of the contract."
        }
        RepairStrategy::ChangeExecutionStrategy => {
            "Choose a genuinely different runtime strategy after reproducing why the previous execution path failed."
        }
        RepairStrategy::AddGuardrail => {
            "Tighten trust, permissions or validation at the failing boundary and add a negative control."
        }
        RepairStrategy::Rebudget => {
            "Change implementation or architecture to satisfy a measured resource budget rather than suppressing the threshold."
        }
        RepairStrategy::RepairPackaging => {
            "Repair artifact construction, signing, installation or update assumptions and verify on a clean target."
        }
        RepairStrategy::StrengthenVerification => {
            "Fix the implementation or test boundary and add independent evidence that would catch the original failure."
        }
        RepairStrategy::ReplanIntegration => {
            "Recompute the integration boundary and dependency order instead of repeating the same incompatible composition."
        }
        RepairStrategy::DiagnoseFirst => {
            "Gather bounded evidence and classify the failure before selecting an implementation change."
        }
    }
}

fn repair_acceptance(strategy: RepairStrategy) -> Vec<String> {
    let specialized = match strategy {
        RepairStrategy::RebuildBoundary => {
            "The corrected build boundary succeeds without disabling compiler or verifier checks."
        }
        RepairStrategy::ReplaceDependency => {
            "Replacement provenance is pinned and existing dependency constraints remain satisfied."
        }
        RepairStrategy::AddAdapter => {
            "The adapter passes both compatible and intentionally incompatible contract cases."
        }
        RepairStrategy::ChangeExecutionStrategy => {
            "The new strategy differs materially from the failed path and succeeds under the original reproduction."
        }
        RepairStrategy::AddGuardrail => {
            "A negative security control demonstrates the forbidden action remains blocked."
        }
        RepairStrategy::Rebudget => {
            "Measured latency/resource use falls within the declared budget on the acceptance environment."
        }
        RepairStrategy::RepairPackaging => {
            "The artifact installs, launches, updates/rolls back and uninstalls on the declared clean environment."
        }
        RepairStrategy::StrengthenVerification => {
            "The repaired behavior passes while the original broken behavior would still be rejected."
        }
        RepairStrategy::ReplanIntegration => {
            "The new integration order satisfies all prerequisite contracts without bypassing provenance or verification."
        }
        RepairStrategy::DiagnoseFirst => {
            "The root cause is identified with evidence sufficient to choose a non-speculative follow-up strategy."
        }
    };
    vec![
        specialized.into(),
        "No existing safety, provenance or rollback gate is weakened to obtain a pass.".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_agent_requirement_expands_to_hundreds_of_coordinated_decisions() {
        let plan =
            compile_architecture("build a browser with an autonomous agent").expect("architecture");
        assert!(
            plan.inferred_archetypes
                .contains(&ApplicationArchetype::Browser)
        );
        assert!(
            plan.inferred_archetypes
                .contains(&ApplicationArchetype::AutonomousAgent)
        );
        assert!(
            plan.inferred_archetypes
                .contains(&ApplicationArchetype::DesktopApplication)
        );
        assert!(
            plan.summary.decision_count >= 400,
            "only {} decisions",
            plan.summary.decision_count
        );
        assert!(plan.summary.subsystem_count >= 50);
        assert!(plan.summary.execution_wave_count > 8);
        plan.validate().unwrap();

        let ids = plan
            .decisions
            .iter()
            .map(|decision| decision.id.as_str())
            .collect::<HashSet<_>>();
        for expected in [
            "browser-engine-security",
            "content-isolation-acceptance",
            "agent-orchestrator-boundary",
            "agent-recovery-failure",
            "prompt-injection-defense-security",
            "installer-updater-acceptance",
        ] {
            assert!(ids.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn base_requirement_still_produces_a_complete_application_dag() {
        let plan = compile_architecture("build a small local task application").unwrap();
        assert_eq!(
            plan.inferred_archetypes,
            vec![ApplicationArchetype::GeneralApplication]
        );
        assert_eq!(
            plan.summary.decision_count,
            BASE_SUBSYSTEMS.len() * ASPECTS.len()
        );
        assert!(plan.summary.decision_count >= 100);
        plan.validate().unwrap();
    }

    #[test]
    fn architecture_is_deterministic() {
        let a = compile_architecture("build a browser with an autonomous agent").unwrap();
        let b = compile_architecture("build a browser with an autonomous agent").unwrap();
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
    }

    #[test]
    fn repair_rewires_failed_dependency_and_blocks_impacted_work() {
        let plan = compile_architecture("build a browser with an autonomous agent").unwrap();
        let report = ArchitectureFailureReport {
            failures: vec![FailureObservation {
                decision_id: "agent-action-execution-contract".into(),
                class: FailureClass::Contract,
                evidence: "real browser action returned a success-shaped response without changing the page".into(),
            }],
        };
        let repair = repair_architecture(&plan, &report).unwrap();
        assert_eq!(repair.revision, 2);
        assert_eq!(repair.actions.len(), 1);
        assert_eq!(repair.actions[0].strategy, RepairStrategy::AddAdapter);
        assert!(!repair.actions[0].impacted_decision_ids.is_empty());

        let verify = repair.actions[0].verification_decision_id.clone();
        assert!(
            repair
                .revised_plan
                .decisions
                .iter()
                .any(|decision| decision.id == verify)
        );
        assert!(
            repair
                .revised_plan
                .decisions
                .iter()
                .filter(|decision| decision.id != "agent-action-execution-contract")
                .flat_map(|decision| decision.dependencies.iter())
                .any(|dependency| dependency == &verify)
        );
        assert!(
            repair
                .revised_plan
                .decisions
                .iter()
                .any(|decision| decision.status == DecisionStatus::Blocked)
        );
        repair.revised_plan.validate().unwrap();
    }

    #[test]
    fn regeneration_invalidates_verified_dependents_and_preserves_acceptance() {
        let mut plan = compile_architecture("build a browser with an autonomous agent").unwrap();
        let failed = "agent-action-execution-contract";
        let impacted = transitive_dependents(&reverse_dependency_map(&plan.decisions), failed);
        let original = plan
            .decisions
            .iter()
            .find(|d| d.id == failed)
            .unwrap()
            .clone();
        let prerequisite = plan
            .decisions
            .iter()
            .find(|d| d.id != failed && !impacted.contains(&d.id))
            .unwrap()
            .id
            .clone();
        for d in &mut plan.decisions {
            d.status = DecisionStatus::Verified;
        }
        let report = ArchitectureFailureReport {
            failures: vec![FailureObservation {
                decision_id: failed.into(),
                class: FailureClass::Contract,
                evidence: "observed contract failure".into(),
            }],
        };
        let mut proposal = RegenerationProposal {
            corrections: vec![RegenerationCorrection {
                failed_decision_id: failed.into(),
                title: "Rebuild the adapter".into(),
                rationale: "Separate implementation from verification.".into(),
                additional_prerequisites: vec![prerequisite.clone()],
            }],
        };
        let repair = regenerate_architecture(&plan, &report, &proposal).unwrap();
        let revised = &repair.revised_plan;
        let action = &repair.actions[0];
        let verify = revised
            .decisions
            .iter()
            .find(|d| d.id == action.verification_decision_id)
            .unwrap();
        assert!(
            verify
                .acceptance_criteria
                .starts_with(&original.acceptance_criteria)
        );
        assert_eq!(verify.status, DecisionStatus::Planned);
        let correction = revised
            .decisions
            .iter()
            .find(|d| d.id == action.correction_decision_id)
            .unwrap();
        assert!(correction.dependencies.contains(&prerequisite));
        assert!(
            revised
                .decisions
                .iter()
                .filter(|d| impacted.contains(&d.id))
                .all(|d| d.status == DecisionStatus::Blocked && d.revision == repair.revision)
        );
        assert_eq!(
            revised
                .decisions
                .iter()
                .find(|d| d.id == prerequisite)
                .unwrap()
                .status,
            DecisionStatus::Verified
        );
        proposal.corrections[0].additional_prerequisites =
            vec![impacted.iter().next().unwrap().clone()];
        assert!(regenerate_architecture(&plan, &report, &proposal).is_err());
        proposal.corrections[0].additional_prerequisites = vec!["unknown-prerequisite".into()];
        assert!(regenerate_architecture(&plan, &report, &proposal).is_err());
    }

    #[test]
    fn repair_rejects_unknown_or_duplicate_failures() {
        let plan = compile_architecture("build a browser").unwrap();
        let unknown = ArchitectureFailureReport {
            failures: vec![FailureObservation {
                decision_id: "does-not-exist".into(),
                class: FailureClass::Unknown,
                evidence: "failure".into(),
            }],
        };
        assert!(matches!(
            repair_architecture(&plan, &unknown),
            Err(ArchitectureError::UnknownOrDuplicateFailure(_))
        ));

        let duplicate = ArchitectureFailureReport {
            failures: vec![
                FailureObservation {
                    decision_id: "browser-engine-contract".into(),
                    class: FailureClass::Contract,
                    evidence: "first".into(),
                },
                FailureObservation {
                    decision_id: "browser-engine-contract".into(),
                    class: FailureClass::Runtime,
                    evidence: "second".into(),
                },
            ],
        };
        assert!(matches!(
            repair_architecture(&plan, &duplicate),
            Err(ArchitectureError::UnknownOrDuplicateFailure(_))
        ));
    }

    #[test]
    fn specialized_archetypes_are_inferred_without_removing_base_safety_layers() {
        let plan = compile_architecture(
            "build a realtime payments web service with login and analytics dashboard",
        )
        .unwrap();
        for archetype in [
            ApplicationArchetype::WebService,
            ApplicationArchetype::WebFrontend,
            ApplicationArchetype::Authentication,
            ApplicationArchetype::Payments,
            ApplicationArchetype::Realtime,
        ] {
            assert!(plan.inferred_archetypes.contains(&archetype));
        }
        assert!(
            plan.decisions
                .iter()
                .any(|decision| decision.id == "security-acceptance")
        );
        assert!(
            plan.decisions
                .iter()
                .any(|decision| decision.id == "payment-acceptance-acceptance")
        );
    }
}

#[cfg(test)]
mod scope_regression_tests {
    use super::*;

    #[test]
    fn exact_unqualified_contradictions_require_clarification() {
        for requirement in [
            "Build a booking website. Include online payments. No online payments.",
            "Build a dashboard. No login. Add login.",
        ] {
            let error = compile_architecture(requirement).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("conflicting explicit scope directives")
            );
        }
        assert!(
            compile_architecture("Build a website. Include login. No login for guests.").is_ok()
        );
    }

    #[test]
    fn application_scope_regression() {
        use ApplicationArchetype::*;
        let cases: &[(&str, &[ApplicationArchetype], &[ApplicationArchetype])] = &[
            (
                "Build a desktop and mobile web application where visitors browse upcoming events with client-supplied descriptions and images, reserve available seats without overbooking, and receive booking confirmation emails. Persist reservations across restarts. No online payments or native mobile app. Budget INR 25000.",
                &[WebFrontend],
                &[DesktopApplication, MobileApplication, Payments, Browser],
            ),
            (
                "Build a responsive website for desktop and mobile browsers with a backend for clinic appointments. Payments are out of scope.",
                &[WebFrontend, WebService],
                &[DesktopApplication, MobileApplication, Browser, Payments],
            ),
            (
                "Build a web service and dashboard for inventory, without login or online payments.",
                &[WebService, WebFrontend],
                &[Authentication, Payments],
            ),
            (
                "Build a native Android mobile app with login and payments.",
                &[MobileApplication, Authentication, Payments],
                &[DesktopApplication],
            ),
            (
                "Build a desktop application with a web interface and offline billing.",
                &[DesktopApplication, WebFrontend, Payments],
                &[MobileApplication],
            ),
            (
                "Build a website without payments, but include login and realtime analytics dashboard.",
                &[WebFrontend, Authentication, Realtime, DataIntensive],
                &[Payments],
            ),
            (
                "Build a web service with authentication. Do not include payments or a native mobile app.",
                &[WebService, Authentication],
                &[Payments, MobileApplication, DesktopApplication],
            ),
            (
                "Build a browser with an autonomous agent.",
                &[Browser, DesktopApplication, AutonomousAgent],
                &[MobileApplication, Payments],
            ),
            (
                "Build a website with login. No login required for public event browsing.",
                &[WebFrontend, Authentication],
                &[Browser],
            ),
            (
                "Build a website with real-time event updates and an API service. Payments maybe later.",
                &[WebFrontend, WebService, Realtime],
                &[Payments],
            ),
            (
                "Build a web application for mobile browsers. No native app.",
                &[WebFrontend],
                &[Browser, MobileApplication, DesktopApplication],
            ),
            (
                "Build an iOS app and a website, with payments handled by the backend.",
                &[MobileApplication, WebFrontend, Payments, WebService],
                &[DesktopApplication],
            ),
            (
                "Build a web browser with tab navigation and an autonomous agent.",
                &[Browser, DesktopApplication, AutonomousAgent],
                &[MobileApplication],
            ),
            (
                "Build a native app with offline storage.",
                &[DesktopApplication],
                &[MobileApplication, Payments],
            ),
            (
                "Build a responsive website that works on desktop and mobile. Payments may be added later.",
                &[WebFrontend],
                &[DesktopApplication, MobileApplication, Browser, Payments],
            ),
            (
                "Build a mobile-friendly website with a backend. No login or payments.",
                &[WebFrontend, WebService],
                &[
                    MobileApplication,
                    DesktopApplication,
                    Authentication,
                    Payments,
                ],
            ),
            (
                "Build not only a website but also a native desktop app with payments.",
                &[WebFrontend, DesktopApplication, Payments],
                &[MobileApplication],
            ),
            (
                "Build an event booking website. Payments and native mobile apps are out of scope.",
                &[WebFrontend],
                &[Payments, MobileApplication, DesktopApplication],
            ),
            (
                "Build a booking website without online payments, include login and an API service.",
                &[WebFrontend, Authentication, WebService],
                &[Payments],
            ),
            (
                "Build a website; login isn't required.",
                &[WebFrontend],
                &[Authentication],
            ),
            (
                "Build a dashboard. Do not build a native desktop application or mobile app. Provide a backend and login.",
                &[WebFrontend, WebService, Authentication],
                &[DesktopApplication, MobileApplication],
            ),
            (
                "Build a website with customer login. No login for guests.",
                &[WebFrontend, Authentication],
                &[Payments],
            ),
            (
                "Build a website with payments deferred until phase two.",
                &[WebFrontend],
                &[Payments],
            ),
            (
                "Build a web app with a backend, not a native app, and require login.",
                &[WebFrontend, WebService, Authentication],
                &[DesktopApplication],
            ),
            (
                "Build a desktop app with no payment processing, and add a web dashboard.",
                &[DesktopApplication, WebFrontend],
                &[Payments],
            ),
            (
                "Build a web application; payments are not required; do include realtime updates and login.",
                &[WebFrontend, Authentication, Realtime],
                &[Payments],
            ),
            (
                "Build a browser-based website for event reservations with login.",
                &[WebFrontend, Authentication],
                &[Browser, DesktopApplication],
            ),
            (
                "Build a website with navigation tabs and a login.",
                &[WebFrontend, Authentication],
                &[Browser, DesktopApplication],
            ),
            (
                "Build a web browser with navigation tabs and an autonomous agent; no payment service.",
                &[Browser, DesktopApplication, AutonomousAgent],
                &[Payments],
            ),
            (
                "Build a website with administrator login and no login required for visitors.",
                &[WebFrontend, Authentication],
                &[Payments],
            ),
            (
                "Build a mobile app and a desktop app with offline storage; payment support is deferred.",
                &[MobileApplication, DesktopApplication],
                &[Payments],
            ),
        ];
        let mut failures = vec![];
        for (brief, required, forbidden) in cases {
            let plan = compile_architecture(brief).expect("valid architecture");
            plan.validate().expect("valid plan graph");
            assert_eq!(plan.requirement, *brief);
            assert!(plan.decisions.iter().any(|d| d.id == "security-acceptance"));
            for item in *required {
                if !plan.inferred_archetypes.contains(item) {
                    failures.push(format!("missing {item:?}: {brief}"));
                }
            }
            for item in *forbidden {
                if plan.inferred_archetypes.contains(item) {
                    failures.push(format!("unexpected {item:?}: {brief}"));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
