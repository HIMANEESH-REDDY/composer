//! Host-driven portable DAG scheduling and durable result admission.
//! Does not launch workers or create approvals. One bounded, in-memory run;
//! restarting requires a separately reviewed recovery protocol.
use crate::{
    DurablePortableExecutionLedger, PortableBindingError, PortableExecutionBinding,
    PortableExecutionReceipt,
};
use composer_core::{
    CapabilityContract, CapabilityEdge, CapabilityFanIn, validate_capability_contracts,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use thiserror::Error;

const MAX_STAGES: usize = 32;

/// Every input is supplied by a root frame, a complete single edge, or a
/// complete fan-in. Control-only dependencies still gate readiness.
#[derive(Debug)]
pub enum PortableStageInput {
    Root(Vec<u8>),
    Edge(CapabilityEdge),
    FanIn(CapabilityFanIn),
}
#[derive(Debug)]
pub struct PortableStage {
    pub contract: CapabilityContract,
    pub input: PortableStageInput,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortableStageStatus {
    Waiting,
    Ready,
    Registered,
    Admitted,
    Failed,
    Blocked,
}
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PortableScheduleError {
    #[error("invalid portable dependency graph or input mapping")]
    Plan,
    #[error("unknown portable stage")]
    Unknown,
    #[error("stage is not ready for this transition")]
    State,
    #[error("portable input/output or mapping rejected")]
    Data,
    #[error("durable binding/admission failed: {0}")]
    Binding(#[from] PortableBindingError),
}
enum State {
    Waiting,
    Registered {
        binding: Box<PortableExecutionBinding>,
        input: Vec<u8>,
    },
    Admitted(Vec<u8>),
    Failed,
}
struct Node {
    stage: PortableStage,
    state: State,
}

/// Trusted host drives the transitions; workers never receive the ledger.
/// No retry/reset, arbitrary result injection, remote attestation, or
/// side-effect transaction is provided by this API.
pub struct PortableScheduler {
    nodes: BTreeMap<String, Node>,
    ledger: DurablePortableExecutionLedger,
}
impl PortableScheduler {
    pub fn new(
        stages: Vec<PortableStage>,
        ledger_dir: &Path,
    ) -> Result<Self, PortableScheduleError> {
        use PortableScheduleError as E;
        if stages.is_empty() || stages.len() > MAX_STAGES {
            return Err(E::Plan);
        }
        let contracts: Vec<_> = stages.iter().map(|s| s.contract.clone()).collect();
        validate_capability_contracts(&contracts).map_err(|_| E::Plan)?;
        let by_id: BTreeMap<_, _> = contracts
            .iter()
            .map(|c| (c.capability_id.as_str(), c))
            .collect();
        for stage in &stages {
            let c = &stage.contract;
            match &stage.input {
                PortableStageInput::Root(frame) => {
                    // Explicit root data may accompany control-only dependencies.
                    c.decode_input_frame(frame).map_err(|_| E::Data)?;
                }
                PortableStageInput::Edge(edge) => {
                    let p = by_id
                        .get(edge.producer.capability_id.as_str())
                        .ok_or(E::Plan)?;
                    edge.validate(p, c).map_err(|_| E::Plan)?;
                }
                PortableStageInput::FanIn(fan) => {
                    if fan.producers.len() > MAX_STAGES {
                        return Err(E::Plan);
                    }
                    let producers = fan
                        .producers
                        .iter()
                        .map(|p| {
                            by_id
                                .get(p.producer.capability_id.as_str())
                                .copied()
                                .ok_or(E::Plan)
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    fan.validate(c, &producers).map_err(|_| E::Plan)?;
                }
            }
        }
        let nodes = stages
            .into_iter()
            .map(|stage| {
                (
                    stage.contract.capability_id.clone(),
                    Node {
                        stage,
                        state: State::Waiting,
                    },
                )
            })
            .collect();
        Ok(Self {
            nodes,
            ledger: DurablePortableExecutionLedger::open(ledger_dir)?,
        })
    }

    fn node(&self, id: &str) -> Result<&Node, PortableScheduleError> {
        self.nodes.get(id).ok_or(PortableScheduleError::Unknown)
    }
    pub fn status(&self, id: &str) -> Result<PortableStageStatus, PortableScheduleError> {
        use PortableStageStatus as S;
        let node = self.node(id)?;
        match &node.state {
            State::Registered { .. } => Ok(S::Registered),
            State::Admitted(_) => Ok(S::Admitted),
            State::Failed => Ok(S::Failed),
            State::Waiting => {
                let mut pending = BTreeSet::new();
                let mut todo = vec![id];
                while let Some(current) = todo.pop() {
                    if !pending.insert(current) {
                        continue;
                    }
                    for dep in &self.node(current)?.stage.contract.dependencies {
                        match &self.node(&dep.capability_id)?.state {
                            State::Failed => return Ok(S::Blocked),
                            State::Admitted(_) => {}
                            _ => todo.push(&dep.capability_id),
                        }
                    }
                }
                if node
                    .stage
                    .contract
                    .dependencies
                    .iter()
                    .all(|d| matches!(&self.nodes[&d.capability_id].state, State::Admitted(_)))
                {
                    Ok(S::Ready)
                } else {
                    Ok(S::Waiting)
                }
            }
        }
    }
    pub fn ready(&self) -> Vec<String> {
        self.nodes
            .keys()
            .filter(|id| self.status(id) == Ok(PortableStageStatus::Ready))
            .cloned()
            .collect()
    }
    pub fn admitted_frame(&self, id: &str) -> Result<&[u8], PortableScheduleError> {
        match &self.node(id)?.state {
            State::Admitted(frame) => Ok(frame),
            _ => Err(PortableScheduleError::State),
        }
    }
    /// Derive the exact CV01 input for independent measurement and approval.
    /// Does not consume receipts or register a request.
    pub fn ready_input(&self, id: &str) -> Result<Vec<u8>, PortableScheduleError> {
        use PortableScheduleError as E;
        if self.status(id)? != PortableStageStatus::Ready {
            return Err(E::State);
        }
        let node = self.node(id)?;
        let c = &node.stage.contract;
        let value = match &node.stage.input {
            PortableStageInput::Root(frame) => return Ok(frame.clone()),
            PortableStageInput::Edge(edge) => {
                let p = &self.node(&edge.producer.capability_id)?.stage.contract;
                let output = p
                    .decode_output_frame(self.admitted_frame(&p.capability_id)?)
                    .map_err(|_| E::Data)?;
                edge.transfer(p, c, &output).map_err(|_| E::Data)?
            }
            PortableStageInput::FanIn(fan) => {
                let mut decoded = Vec::with_capacity(fan.producers.len());
                for group in &fan.producers {
                    let p = &self.node(&group.producer.capability_id)?.stage.contract;
                    let output = p
                        .decode_output_frame(self.admitted_frame(&p.capability_id)?)
                        .map_err(|_| E::Data)?;
                    decoded.push((p, output));
                }
                let borrowed = decoded.iter().map(|(p, v)| (*p, v)).collect::<Vec<_>>();
                fan.assemble(c, &borrowed).map_err(|_| E::Data)?
            }
        };
        c.encode_input_frame(&value).map_err(|_| E::Data)
    }
    /// Register only the binding for the derived exact input. Approval must
    /// come from a trusted independent channel, never the worker or model.
    pub fn register_approved(
        &mut self,
        id: &str,
        binding: PortableExecutionBinding,
        trusted_approved_binding_sha256: &str,
    ) -> Result<(), PortableScheduleError> {
        let input = self.ready_input(id)?;
        self.ledger.register_approved(
            binding.clone(),
            &self.node(id)?.stage.contract,
            &input,
            trusted_approved_binding_sha256,
        )?;
        self.nodes.get_mut(id).unwrap().state = State::Registered {
            binding: Box::new(binding),
            input,
        };
        Ok(())
    }
    /// Trusted host only: caller must measure and independently verify actual
    /// output and evidence. Record then durably consume before making output
    /// available to dependents. Any admission failure is terminal for this run.
    pub fn admit_host_verified(
        &mut self,
        id: &str,
        observed: &PortableExecutionBinding,
        output: &[u8],
        evidence: &[u8],
    ) -> Result<PortableExecutionReceipt, PortableScheduleError> {
        use PortableScheduleError as E;
        let node = self.node(id)?;
        let State::Registered { binding, input } = &node.state else {
            return Err(E::State);
        };
        let c = &node.stage.contract;
        let result = (|| {
            if binding.as_ref() != observed {
                return Err(E::Binding(PortableBindingError::Observation));
            }
            let receipt = self
                .ledger
                .record_host_verified_result(observed, c, input, output, evidence)?;
            self.ledger
                .accept_once(&receipt, c, input, output, evidence)?;
            Ok(receipt)
        })();
        self.nodes.get_mut(id).unwrap().state = if result.is_ok() {
            State::Admitted(output.to_vec())
        } else {
            State::Failed
        };
        result
    }
    /// A host-observed execution or verification failure blocks dependents.
    /// Existing durable records are retained; no automatic retry is granted.
    pub fn fail(&mut self, id: &str) -> Result<(), PortableScheduleError> {
        use PortableScheduleError as E;
        let node = self.nodes.get_mut(id).ok_or(E::Unknown)?;
        if !matches!(node.state, State::Waiting | State::Registered { .. }) {
            return Err(E::State);
        }
        node.state = State::Failed;
        Ok(())
    }
}

/// Trusted host adapter, not an untrusted worker interface. Implementors
/// must enforce reviewed isolation, time and output limits, and measure
/// the actual staged artifacts. This trait does not provide a sandbox.
pub trait PortableWorkerAdapter {
    fn measure(
        &mut self,
        input: &[u8],
    ) -> Result<crate::PortableImplementationIdentity, PortableAdapterFailure>;
    fn execute(&mut self, input: &[u8]) -> Result<Vec<u8>, PortableAdapterFailure>;
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum PortableAdapterFailure {
    #[error("artifact measurement failed")]
    Measurement,
    #[error("isolated worker execution failed")]
    Execution,
    #[error("worker exceeded reviewed resource bounds")]
    Resource,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PortableDriveError {
    #[error("portable scheduler rejected transition: {0}")]
    Schedule(#[from] PortableScheduleError),
    #[error("independent case approval does not match exact binding and expected output")]
    CaseApproval,
    #[error("approved output frame rejected")]
    ExpectedFrame,
    #[error("measured implementation differs from approved binding")]
    MeasurementMismatch,
    #[error("worker output does not match reviewed case")]
    Behavior,
    #[error("trusted adapter failed: {0}")]
    Adapter(#[from] PortableAdapterFailure),
}

fn frame_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// Domain-separated digest of a specific execution binding and exact expected
/// CV01 output. The digest is submitted to the independent review channel;
/// computing it does not authorize either the case or the implementation.
pub fn portable_case_sha256(
    binding: &PortableExecutionBinding,
    expected_output: &[u8],
) -> Result<String, PortableDriveError> {
    use sha2::{Digest, Sha256};
    if expected_output.len() > composer_core::MAX_CAPABILITY_FRAME_BYTES {
        return Err(PortableDriveError::ExpectedFrame);
    }
    let approved = binding
        .binding_sha256()
        .map_err(PortableScheduleError::from)?;
    let mut hash = Sha256::new();
    hash.update(b"composer-portable-exact-case-v1\0");
    hash.update(approved.as_bytes());
    hash.update(frame_sha256(expected_output).as_bytes());
    Ok(format!("{:x}", hash.finalize()))
}

impl PortableScheduler {
    /// Trusted host dispatch for reviewed Docker workers. Refuses incompatible
    /// contract policies before measurement, registration or container creation.
    /// Approvals remain independent; this method cannot issue or replace them.
    pub fn drive_isolated_case(
        &mut self,
        id: &str,
        binding: PortableExecutionBinding,
        trusted_approved_binding_sha256: &str,
        expected_output: &[u8],
        trusted_approved_case_sha256: &str,
        adapter: &mut crate::IsolatedWorkerAdapter,
    ) -> Result<PortableExecutionReceipt, PortableDriveError> {
        adapter.check_contract(&self.node(id)?.stage.contract.runtime, expected_output)?;
        self.drive_approved_case(
            id,
            binding,
            trusted_approved_binding_sha256,
            expected_output,
            trusted_approved_case_sha256,
            adapter,
        )
    }

    /// Drive one dependency-ready stage against an independently approved exact
    /// input/output case. No arbitrary commands, generated approvals, automatic
    /// retries or runtime attestation. The trusted adapter is responsible for
    /// bounding execution and for measuring the reviewed runtime configuration.
    /// Pre-registration refusal leaves the stage ready; post-registration
    /// failure is terminal. Receipt consumption precedes downstream readiness.
    pub fn drive_approved_case(
        &mut self,
        id: &str,
        binding: PortableExecutionBinding,
        trusted_approved_binding_sha256: &str,
        expected_output: &[u8],
        trusted_approved_case_sha256: &str,
        adapter: &mut impl PortableWorkerAdapter,
    ) -> Result<PortableExecutionReceipt, PortableDriveError> {
        use PortableDriveError as E;
        let input = self.ready_input(id)?;
        let c = &self.node(id)?.stage.contract;
        c.decode_output_frame(expected_output)
            .map_err(|_| E::ExpectedFrame)?;
        if binding
            .binding_sha256()
            .map_err(PortableScheduleError::from)?
            != trusted_approved_binding_sha256
        {
            return Err(E::Schedule(PortableScheduleError::Binding(
                PortableBindingError::Approval,
            )));
        }
        let case = portable_case_sha256(&binding, expected_output)?;
        if case != trusted_approved_case_sha256 {
            return Err(E::CaseApproval);
        }
        // Validate exact stage/input through the binding before invoking the
        // trusted measurement adapter. Registration repeats the validation.
        binding
            .validate(c, &input)
            .map_err(PortableScheduleError::from)?;
        if adapter.measure(&input)? != binding.implementation {
            return Err(E::MeasurementMismatch);
        }
        self.register_approved(id, binding.clone(), trusted_approved_binding_sha256)?;
        let result = (|| {
            let actual = adapter.execute(&input)?;
            if actual.len() > composer_core::MAX_CAPABILITY_FRAME_BYTES {
                return Err(E::Adapter(PortableAdapterFailure::Resource));
            }
            if actual != expected_output {
                return Err(E::Behavior);
            }
            let measured = adapter.measure(&input)?;
            if measured != binding.implementation {
                return Err(E::MeasurementMismatch);
            }
            let evidence = serde_json::to_vec(&serde_json::json!({
                "schema_version":1,
                "verification":"independently_approved_exact_cv01_case",
                "binding_sha256":trusted_approved_binding_sha256,
                "case_sha256":case,
                "input_sha256":frame_sha256(&input),
                "actual_output_sha256":frame_sha256(&actual),
                "expected_output_sha256":frame_sha256(expected_output),
                "pre_post_implementation_match":true
            }))
            .map_err(|_| {
                E::Schedule(PortableScheduleError::Binding(
                    PortableBindingError::Evidence,
                ))
            })?;
            Ok(self.admit_host_verified(id, &binding, &actual, &evidence)?)
        })();
        if result.is_err() && self.status(id)? == PortableStageStatus::Registered {
            self.fail(id)?;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PortableImplementationIdentity;
    use ContractValue as V;
    use composer_core::{
        CapabilityDependency, CapabilityFieldMapping, CapabilityProducerMapping, ContractField,
        ContractType, ContractValue, NetworkRequirement, RuntimeRequirements, StorageRequirement,
    };
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };
    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            loop {
                let p = std::env::temp_dir().join(format!(
                    "composer-portable-scheduler-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match fs::create_dir(&p) {
                    Ok(()) => return Self(p),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("{e}"),
                }
            }
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn field(name: &str) -> ContractField {
        ContractField {
            name: name.into(),
            description: "fixture".into(),
            data_type: ContractType::Text,
            unit: None,
        }
    }
    fn dep(c: &CapabilityContract) -> CapabilityDependency {
        CapabilityDependency {
            capability_id: c.capability_id.clone(),
            revision: c.revision,
        }
    }
    fn contract(
        id: &str,
        inputs: &[&str],
        dependencies: Vec<CapabilityDependency>,
    ) -> CapabilityContract {
        CapabilityContract {
            schema_version: 1,
            capability_id: id.into(),
            revision: 1,
            description: "fixture".into(),
            inputs: inputs.iter().map(|n| field(n)).collect(),
            outputs: vec![field("result")],
            dependencies,
            runtime: RuntimeRequirements {
                network: NetworkRequirement::None,
                storage: StorageRequirement::None,
                minimum_memory_bytes: None,
                maximum_duration_ms: None,
            },
        }
    }
    fn record(fields: &[(&str, &str)]) -> V {
        V::Record(
            fields
                .iter()
                .map(|(k, v)| (k.to_string(), V::Text(v.to_string())))
                .collect(),
        )
    }
    fn root(c: CapabilityContract) -> PortableStage {
        let input = c.encode_input_frame(&record(&[("value", "root")])).unwrap();
        PortableStage {
            contract: c,
            input: PortableStageInput::Root(input),
        }
    }
    fn edge(p: &CapabilityContract, c: &CapabilityContract) -> CapabilityEdge {
        CapabilityEdge {
            producer: dep(p),
            consumer: dep(c),
            fields: vec![CapabilityFieldMapping {
                source: "result".into(),
                target: "value".into(),
            }],
        }
    }
    fn graph() -> Vec<PortableStage> {
        let a = contract("first", &["value"], vec![]);
        let b = contract("second", &["value"], vec![dep(&a)]);
        let c = contract("third", &["left", "right"], vec![dep(&a), dep(&b)]);
        let e = edge(&a, &b);
        let f = CapabilityFanIn {
            consumer: dep(&c),
            producers: vec![
                CapabilityProducerMapping {
                    producer: dep(&a),
                    fields: vec![CapabilityFieldMapping {
                        source: "result".into(),
                        target: "left".into(),
                    }],
                },
                CapabilityProducerMapping {
                    producer: dep(&b),
                    fields: vec![CapabilityFieldMapping {
                        source: "result".into(),
                        target: "right".into(),
                    }],
                },
            ],
        };
        vec![
            PortableStage {
                contract: c,
                input: PortableStageInput::FanIn(f),
            },
            root(a),
            PortableStage {
                contract: b,
                input: PortableStageInput::Edge(e),
            },
        ]
    }
    fn binding(s: &PortableScheduler, id: &str, n: u8) -> PortableExecutionBinding {
        PortableExecutionBinding::prepare(
            format!("{n:064x}"),
            &s.node(id).unwrap().stage.contract,
            PortableImplementationIdentity {
                repository_url: "https://example.invalid/fixture".into(),
                commit_sha: "a".repeat(40),
                implementation_sha256: "b".repeat(64),
                runtime_sha256: "c".repeat(64),
                dependencies_sha256: "d".repeat(64),
            },
            "e".repeat(64),
            &s.ready_input(id).unwrap(),
        )
        .unwrap()
    }
    fn admit(s: &mut PortableScheduler, id: &str, n: u8, text: &str) {
        let b = binding(s, id, n);
        let approved = b.binding_sha256().unwrap();
        let out = s
            .node(id)
            .unwrap()
            .stage
            .contract
            .encode_output_frame(&record(&[("result", text)]))
            .unwrap();
        s.register_approved(id, b.clone(), &approved).unwrap();
        s.admit_host_verified(id, &b, &out, b"synthetic host evidence")
            .unwrap();
    }
    #[test]
    fn dependency_order_edge_and_fanin_use_only_admitted_values() {
        let d = Scratch::new();
        let mut s = PortableScheduler::new(graph(), &d.0).unwrap();
        assert_eq!(s.ready(), vec!["first"]);
        assert_eq!(s.ready_input("third"), Err(PortableScheduleError::State));
        admit(&mut s, "first", 1, "A");
        assert_eq!(s.ready(), vec!["second"]);
        let c = &s.node("second").unwrap().stage.contract;
        assert_eq!(
            c.decode_input_frame(&s.ready_input("second").unwrap())
                .unwrap(),
            record(&[("value", "A")])
        );
        admit(&mut s, "second", 2, "B");
        assert_eq!(s.ready(), vec!["third"]);
        let c = &s.node("third").unwrap().stage.contract;
        assert_eq!(
            c.decode_input_frame(&s.ready_input("third").unwrap())
                .unwrap(),
            record(&[("left", "A"), ("right", "B")])
        );
        admit(&mut s, "third", 3, "C");
        assert!(s.ready().is_empty());
        assert_eq!(s.status("third"), Ok(PortableStageStatus::Admitted));
    }
    #[test]
    fn approval_and_exact_derived_input_required() {
        let d = Scratch::new();
        let mut s = PortableScheduler::new(graph(), &d.0).unwrap();
        let b = binding(&s, "first", 1);
        assert_eq!(
            s.register_approved("first", b.clone(), &"0".repeat(64)),
            Err(PortableScheduleError::Binding(
                PortableBindingError::Approval
            ))
        );
        let mut changed = b.clone();
        changed.input_sha256 = "f".repeat(64);
        let approved = changed.binding_sha256().unwrap();
        assert_eq!(
            s.register_approved("first", changed, &approved),
            Err(PortableScheduleError::Binding(PortableBindingError::Frame))
        );
        s.register_approved("first", b.clone(), &b.binding_sha256().unwrap())
            .unwrap();
        assert_eq!(s.ready_input("second"), Err(PortableScheduleError::State));
        assert_eq!(
            s.register_approved("first", b.clone(), &b.binding_sha256().unwrap()),
            Err(PortableScheduleError::State)
        );
        s.fail("first").unwrap();
        assert_eq!(s.status("second"), Ok(PortableStageStatus::Blocked));
        assert_eq!(s.status("third"), Ok(PortableStageStatus::Blocked));
    }
    #[test]
    fn bad_observation_is_terminal_and_never_exposes_output() {
        let d = Scratch::new();
        let mut s = PortableScheduler::new(graph(), &d.0).unwrap();
        let b = binding(&s, "first", 1);
        s.register_approved("first", b.clone(), &b.binding_sha256().unwrap())
            .unwrap();
        let mut changed = b.clone();
        changed.implementation.runtime_sha256 = "f".repeat(64);
        let output = s
            .node("first")
            .unwrap()
            .stage
            .contract
            .encode_output_frame(&record(&[("result", "A")]))
            .unwrap();
        assert_eq!(
            s.admit_host_verified("first", &changed, &output, b"fixture"),
            Err(PortableScheduleError::Binding(
                PortableBindingError::Observation
            ))
        );
        assert_eq!(s.status("first"), Ok(PortableStageStatus::Failed));
        assert_eq!(s.admitted_frame("first"), Err(PortableScheduleError::State));
        assert_eq!(
            s.admit_host_verified("first", &b, &output, b"fixture"),
            Err(PortableScheduleError::State)
        );
        assert!(s.ready().is_empty());
    }
    #[test]
    fn stale_revisions_and_bad_mappings_fail_plan_validation() {
        let d = Scratch::new();
        let mut stages = graph();
        stages[0].contract.dependencies[0].revision += 1;
        assert!(matches!(
            PortableScheduler::new(stages, &d.0),
            Err(PortableScheduleError::Plan)
        ));
        let mut stages = graph();
        let PortableStageInput::Edge(e) = &mut stages[2].input else {
            panic!()
        };
        e.fields[0].source = "missing".into();
        assert!(matches!(
            PortableScheduler::new(stages, &d.0),
            Err(PortableScheduleError::Plan)
        ));
    }
    #[test]
    fn durable_request_reuse_is_rejected_in_fresh_scheduler() {
        let d = Scratch::new();
        let mut s = PortableScheduler::new(graph(), &d.0).unwrap();
        admit(&mut s, "first", 1, "A");
        let mut next = PortableScheduler::new(graph(), &d.0).unwrap();
        let b = binding(&next, "first", 1);
        assert_eq!(
            next.register_approved("first", b.clone(), &b.binding_sha256().unwrap()),
            Err(PortableScheduleError::Binding(
                PortableBindingError::Duplicate
            ))
        );
        assert_eq!(next.status("second"), Ok(PortableStageStatus::Waiting));
    }

    struct Adapter {
        identity: PortableImplementationIdentity,
        output: Vec<u8>,
        measurements: usize,
        runs: usize,
        change_at: Option<usize>,
        execution_failure: bool,
    }
    impl PortableWorkerAdapter for Adapter {
        fn measure(
            &mut self,
            _: &[u8],
        ) -> Result<PortableImplementationIdentity, PortableAdapterFailure> {
            self.measurements += 1;
            let mut identity = self.identity.clone();
            if self.change_at == Some(self.measurements) {
                identity.runtime_sha256 = "f".repeat(64);
            }
            Ok(identity)
        }
        fn execute(&mut self, _: &[u8]) -> Result<Vec<u8>, PortableAdapterFailure> {
            self.runs += 1;
            if self.execution_failure {
                return Err(PortableAdapterFailure::Execution);
            }
            Ok(self.output.clone())
        }
    }
    fn adapter_fixture(s: &PortableScheduler) -> (PortableExecutionBinding, Vec<u8>, Adapter) {
        let b = binding(s, "first", 1);
        let output = s
            .node("first")
            .unwrap()
            .stage
            .contract
            .encode_output_frame(&record(&[("result", "A")]))
            .unwrap();
        let adapter = Adapter {
            identity: b.implementation.clone(),
            output: output.clone(),
            measurements: 0,
            runs: 0,
            change_at: None,
            execution_failure: false,
        };
        (b, output, adapter)
    }
    #[test]
    fn driver_requires_approved_binding_and_exact_case_before_execution() {
        let d = Scratch::new();
        let mut s = PortableScheduler::new(graph(), &d.0).unwrap();
        let (b, output, mut a) = adapter_fixture(&s);
        let approved = b.binding_sha256().unwrap();
        let case = portable_case_sha256(&b, &output).unwrap();
        assert_eq!(
            s.drive_approved_case("first", b.clone(), &"0".repeat(64), &output, &case, &mut a),
            Err(PortableDriveError::Schedule(
                PortableScheduleError::Binding(PortableBindingError::Approval)
            ))
        );
        let other = s
            .node("first")
            .unwrap()
            .stage
            .contract
            .encode_output_frame(&record(&[("result", "WRONG")]))
            .unwrap();
        assert_eq!(
            s.drive_approved_case("first", b.clone(), &approved, &other, &case, &mut a),
            Err(PortableDriveError::CaseApproval)
        );
        assert_eq!((a.measurements, a.runs), (0, 0));
        a.change_at = Some(1);
        assert_eq!(
            s.drive_approved_case("first", b.clone(), &approved, &output, &case, &mut a),
            Err(PortableDriveError::MeasurementMismatch)
        );
        assert_eq!(a.runs, 0);
        assert_eq!(s.status("first"), Ok(PortableStageStatus::Ready));
        a.change_at = None;
        let receipt = s
            .drive_approved_case("first", b.clone(), &approved, &output, &case, &mut a)
            .unwrap();
        assert_eq!(receipt.output_sha256, frame_sha256(&output));
        assert_eq!(a.runs, 1);
        assert_eq!(s.ready(), vec!["second"]);
        assert!(
            s.drive_approved_case("first", b, &approved, &output, &case, &mut a)
                .is_err()
        );
        assert_eq!(a.runs, 1);
    }
    #[test]
    fn driver_fails_closed_after_registration_on_behavior_runtime_or_worker_failure() {
        for mode in ["behavior", "runtime", "worker", "resource"] {
            let d = Scratch::new();
            let mut s = PortableScheduler::new(graph(), &d.0).unwrap();
            let (b, output, mut a) = adapter_fixture(&s);
            let approved = b.binding_sha256().unwrap();
            let case = portable_case_sha256(&b, &output).unwrap();
            let error = match mode {
                "behavior" => {
                    a.output = b"wrong".to_vec();
                    PortableDriveError::Behavior
                }
                "runtime" => {
                    a.change_at = Some(2);
                    PortableDriveError::MeasurementMismatch
                }
                "worker" => {
                    a.execution_failure = true;
                    PortableDriveError::Adapter(PortableAdapterFailure::Execution)
                }
                "resource" => {
                    a.output = vec![0; composer_core::MAX_CAPABILITY_FRAME_BYTES + 1];
                    PortableDriveError::Adapter(PortableAdapterFailure::Resource)
                }
                _ => unreachable!(),
            };
            assert_eq!(
                s.drive_approved_case("first", b.clone(), &approved, &output, &case, &mut a),
                Err(error)
            );
            assert_eq!(s.status("first"), Ok(PortableStageStatus::Failed));
            assert_eq!(s.status("second"), Ok(PortableStageStatus::Blocked));
            assert_eq!(s.status("third"), Ok(PortableStageStatus::Blocked));
            assert!(s.admitted_frame("first").is_err());
            assert!(
                s.drive_approved_case("first", b, &approved, &output, &case, &mut a)
                    .is_err()
            );
            assert_eq!(a.runs, 1);
        }
    }
    #[test]
    fn isolated_dispatch_rejects_incompatible_runtime_before_registration() {
        for mode in 0..5 {
            let d = Scratch::new();
            let mut c = contract("first", &["value"], vec![]);
            match mode {
                0 => c.runtime.network = NetworkRequirement::Required,
                1 => c.runtime.storage = StorageRequirement::Persistent,
                2 => c.runtime.minimum_memory_bytes = Some(512 * 1024 * 1024 + 1),
                3 => c.runtime.maximum_duration_ms = Some(1000),
                _ => {}
            }
            let expected = c
                .encode_output_frame(&record(&[("result", "expected")]))
                .unwrap();
            let wrong = c
                .encode_output_frame(&record(&[("result", "wrong")]))
                .unwrap();
            let mut s = PortableScheduler::new(vec![root(c)], &d.0).unwrap();
            let b = binding(&s, "first", 1);
            let approved = b.binding_sha256().unwrap();
            let case = portable_case_sha256(&b, &expected).unwrap();
            let mut adapter = crate::IsolatedWorkerAdapter::new(
                "https://example.invalid/fixture".into(),
                "a".repeat(40),
                format!("sha256:{}", "c".repeat(64)),
                "python3".into(),
                "main.py".into(),
                b"never executed".to_vec(),
                vec![],
                if mode == 4 { &wrong } else { &expected },
            )
            .unwrap();
            assert_eq!(
                s.drive_isolated_case("first", b, &approved, &expected, &case, &mut adapter),
                Err(PortableDriveError::Adapter(
                    PortableAdapterFailure::Measurement
                ))
            );
            assert_eq!(s.status("first"), Ok(PortableStageStatus::Ready));
        }
    }
}
