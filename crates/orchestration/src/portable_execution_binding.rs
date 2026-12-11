//! Host-held binding and one-time result admission. The trusted caller must
//! independently authorize the binding, measure the actual execution artifacts,
//! and verify behavior before recording an observation. This module does not
//! execute code, generate approvals, authenticate a remote worker, or sign data.
use composer_core::{CapabilityContract, CapabilityDependency, MAX_CAPABILITY_FRAME_BYTES};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use thiserror::Error;

const VERSION: u32 = 1;
const MAX_EVIDENCE: usize = 1024 * 1024;
const MAX_REQUESTS: usize = 1024;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableImplementationIdentity {
    pub repository_url: String,
    pub commit_sha: String,
    pub implementation_sha256: String,
    pub runtime_sha256: String,
    pub dependencies_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableExecutionBinding {
    pub schema_version: u32,
    /// Unique host-generated request identifier; caller must ensure freshness.
    pub request_id: String,
    pub capability: CapabilityDependency,
    pub contract_sha256: String,
    pub implementation: PortableImplementationIdentity,
    /// Existing separately approved packet, not a self-asserted approval flag.
    pub authorization_packet_sha256: String,
    pub input_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableExecutionReceipt {
    pub schema_version: u32,
    pub binding: PortableExecutionBinding,
    pub output_sha256: String,
    pub verification_evidence_sha256: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PortableBindingError {
    #[error("invalid binding declaration")]
    InvalidBinding,
    #[error("contract identity or content mismatch")]
    Contract,
    #[error("input or output frame rejected")]
    Frame,
    #[error("independently approved binding digest required")]
    Approval,
    #[error("request identity already registered")]
    Duplicate,
    #[error("binding ledger capacity exhausted")]
    Capacity,
    #[error("unknown request identity")]
    Unknown,
    #[error("observed execution binding differs from approved binding")]
    Observation,
    #[error("verification evidence rejected")]
    Evidence,
    #[error("result has not been recorded by trusted host")]
    NotRecorded,
    #[error("receipt or result differs from host-held record")]
    Receipt,
    #[error("request result already consumed")]
    Replay,
    #[error("trusted receipt storage unavailable or invalid")]
    Storage,
}

fn contract_digest(c: &CapabilityContract) -> Result<String, PortableBindingError> {
    c.validate().map_err(|_| PortableBindingError::Contract)?;
    // Version 1 uses the exact Rust serde representation of this typed
    // declaration (including field order). Not a cross-language JSON canon.
    let bytes = serde_json::to_vec(c).map_err(|_| PortableBindingError::Contract)?;
    Ok(digest(&bytes))
}

impl PortableExecutionBinding {
    /// Prepare a candidate binding from read-only measurements of frozen local
    /// staging. The returned digest still needs separate approval. The image
    /// identity is observed, not an attestation of a running container.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_from_staged_artifacts(
        request_id: String,
        contract: &CapabilityContract,
        capsule: &std::path::Path,
        dependencies: &std::path::Path,
        contracts: &std::path::Path,
        review: &composer_integration::ProcessAdapterReview,
        authorization_packet_sha256: String,
        input_frame: &[u8],
    ) -> Result<(Self, composer_integration::PortableArtifactMeasurement), PortableBindingError>
    {
        let measured = composer_integration::measure_portable_artifacts(
            capsule,
            dependencies,
            contracts,
            review,
        )
        .map_err(|_| PortableBindingError::Observation)?;
        let runtime_sha256 = measured
            .runtime_image_id
            .strip_prefix("sha256:")
            .ok_or(PortableBindingError::Observation)?
            .to_owned();
        let implementation = PortableImplementationIdentity {
            repository_url: measured.repository_url.clone(),
            commit_sha: measured.commit_sha.clone(),
            implementation_sha256: measured.implementation_sha256.clone(),
            runtime_sha256,
            dependencies_sha256: measured.dependency_staging_sha256.clone(),
        };
        let binding = Self::prepare(
            request_id,
            contract,
            implementation,
            authorization_packet_sha256,
            input_frame,
        )?;
        Ok((binding, measured))
    }

    fn validate_shape(&self) -> Result<(), PortableBindingError> {
        let i = &self.implementation;
        if self.schema_version != VERSION
            || !hex(&self.request_id, 64)
            || self.request_id.bytes().all(|b| b == b'0')
            || self.capability.revision == 0
            || i.repository_url.len() > 512
            || !i.repository_url.starts_with("https://")
            || i.repository_url.len() <= 8
            || i.repository_url
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            || !(hex(&i.commit_sha, 40) || hex(&i.commit_sha, 64))
            || ![
                &self.contract_sha256,
                &i.implementation_sha256,
                &i.runtime_sha256,
                &i.dependencies_sha256,
                &self.authorization_packet_sha256,
                &self.input_sha256,
            ]
            .iter()
            .all(|v| hex(v, 64))
        {
            return Err(PortableBindingError::InvalidBinding);
        }
        Ok(())
    }

    /// Deterministic v1 binding digest to submit to the external review gate.
    /// Computing this digest never grants approval.
    pub fn binding_sha256(&self) -> Result<String, PortableBindingError> {
        self.validate_shape()?;
        let bytes = serde_json::to_vec(self).map_err(|_| PortableBindingError::InvalidBinding)?;
        let mut hasher = Sha256::new();
        hasher.update(b"composer-portable-binding-v1\0");
        hasher.update(bytes);
        Ok(format!("{:x}", hasher.finalize()))
    }

    pub fn prepare(
        request_id: String,
        contract: &CapabilityContract,
        implementation: PortableImplementationIdentity,
        authorization_packet_sha256: String,
        input_frame: &[u8],
    ) -> Result<Self, PortableBindingError> {
        let binding = Self {
            schema_version: VERSION,
            request_id,
            capability: CapabilityDependency {
                capability_id: contract.capability_id.clone(),
                revision: contract.revision,
            },
            contract_sha256: contract_digest(contract)?,
            implementation,
            authorization_packet_sha256,
            input_sha256: digest_checked_frame(input_frame)?,
        };
        binding.validate(contract, input_frame)?;
        Ok(binding)
    }

    pub(crate) fn validate(
        &self,
        contract: &CapabilityContract,
        input: &[u8],
    ) -> Result<(), PortableBindingError> {
        self.validate_shape()?;
        if self.capability.capability_id != contract.capability_id
            || self.capability.revision != contract.revision
            || self.contract_sha256 != contract_digest(contract)?
        {
            return Err(PortableBindingError::Contract);
        }
        if digest_checked_frame(input)? != self.input_sha256
            || contract.decode_input_frame(input).is_err()
        {
            return Err(PortableBindingError::Frame);
        }
        Ok(())
    }
}
fn digest_checked_frame(frame: &[u8]) -> Result<String, PortableBindingError> {
    if frame.len() > MAX_CAPABILITY_FRAME_BYTES {
        return Err(PortableBindingError::Frame);
    }
    Ok(digest(frame))
}
fn evidence_digest(evidence: &[u8]) -> Result<String, PortableBindingError> {
    if evidence.is_empty() || evidence.len() > MAX_EVIDENCE {
        return Err(PortableBindingError::Evidence);
    }
    Ok(digest(evidence))
}

enum State {
    Pending,
    Recorded(Box<PortableExecutionReceipt>),
    Consumed,
}
struct Entry {
    binding: PortableExecutionBinding,
    state: State,
}

/// Private, bounded, process-local state. No deserialization, eviction or reset
/// API. Serialize access through &mut self. Keep the ledger in the trusted host;
/// recreating it loses replay protection. Not a persistent authorization store.
#[derive(Default)]
pub struct PortableExecutionLedger {
    entries: BTreeMap<String, Entry>,
}

impl PortableExecutionLedger {
    /// trusted_approved_binding_sha256 must come from an independent owner or
    /// policy approval channel, never from a model, worker or submitted receipt.
    pub fn register_approved(
        &mut self,
        binding: PortableExecutionBinding,
        contract: &CapabilityContract,
        input: &[u8],
        trusted_approved_binding_sha256: &str,
    ) -> Result<(), PortableBindingError> {
        use PortableBindingError as E;
        binding.validate(contract, input)?;
        if binding.binding_sha256()? != trusted_approved_binding_sha256 {
            return Err(E::Approval);
        }
        if self.entries.contains_key(&binding.request_id) {
            return Err(E::Duplicate);
        }
        if self.entries.len() >= MAX_REQUESTS {
            return Err(E::Capacity);
        }
        self.entries.insert(
            binding.request_id.clone(),
            Entry {
                binding,
                state: State::Pending,
            },
        );
        Ok(())
    }

    /// TRUSTED HOST ONLY: the caller must have measured the actual source,
    /// implementation, runtime and dependencies and independently verified
    /// behavior of this exact input/output pair. The evidence bytes must be
    /// the host's verification evidence, not a worker-provided success claim.
    /// This records those facts; it does not establish them by itself.
    pub fn record_host_verified_result(
        &mut self,
        observed: &PortableExecutionBinding,
        contract: &CapabilityContract,
        input: &[u8],
        output: &[u8],
        verification_evidence: &[u8],
    ) -> Result<PortableExecutionReceipt, PortableBindingError> {
        use PortableBindingError as E;
        let entry = self
            .entries
            .get_mut(&observed.request_id)
            .ok_or(E::Unknown)?;
        match entry.state {
            State::Pending => {}
            State::Recorded(_) => return Err(E::Duplicate),
            State::Consumed => return Err(E::Replay),
        }
        if &entry.binding != observed {
            return Err(E::Observation);
        }
        observed.validate(contract, input)?;
        let output_sha256 = digest_checked_frame(output)?;
        contract.decode_output_frame(output).map_err(|_| E::Frame)?;
        let receipt = PortableExecutionReceipt {
            schema_version: VERSION,
            binding: observed.clone(),
            output_sha256,
            verification_evidence_sha256: evidence_digest(verification_evidence)?,
        };
        entry.state = State::Recorded(Box::new(receipt.clone()));
        Ok(receipt)
    }

    /// Admit an untrusted submitted receipt/result only if it exactly matches
    /// the host-held observation. Successful admission consumes the request;
    /// rejected submissions do not consume it. Returned value is decoded again
    /// against the current exact contract. No downstream execution is invoked.
    pub fn accept_once(
        &mut self,
        receipt: &PortableExecutionReceipt,
        contract: &CapabilityContract,
        input: &[u8],
        output: &[u8],
        verification_evidence: &[u8],
    ) -> Result<composer_core::ContractValue, PortableBindingError> {
        use PortableBindingError as E;
        let entry = self
            .entries
            .get_mut(&receipt.binding.request_id)
            .ok_or(E::Unknown)?;
        let stored = match &entry.state {
            State::Pending => return Err(E::NotRecorded),
            State::Consumed => return Err(E::Replay),
            State::Recorded(stored) => stored.as_ref(),
        };
        if receipt != stored
            || digest_checked_frame(output)? != stored.output_sha256
            || evidence_digest(verification_evidence)? != stored.verification_evidence_sha256
        {
            return Err(E::Receipt);
        }
        entry.binding.validate(contract, input)?;
        let value = contract.decode_output_frame(output).map_err(|_| E::Frame)?;
        entry.state = State::Consumed;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ContractValue as V;
    use composer_core::{
        CAPABILITY_CONTRACT_VERSION, ContractField, ContractType, ContractValue,
        NetworkRequirement, RuntimeRequirements, StorageRequirement,
    };
    fn field(name: &str) -> ContractField {
        ContractField {
            name: name.into(),
            description: "fixture".into(),
            data_type: ContractType::Text,
            unit: None,
        }
    }
    fn value(name: &str, text: &str) -> V {
        V::Record(BTreeMap::from([(name.into(), V::Text(text.into()))]))
    }
    fn fixture() -> (
        CapabilityContract,
        PortableExecutionBinding,
        Vec<u8>,
        Vec<u8>,
    ) {
        let c = CapabilityContract {
            schema_version: CAPABILITY_CONTRACT_VERSION,
            capability_id: "fixture".into(),
            revision: 1,
            description: "fixture".into(),
            inputs: vec![field("input")],
            outputs: vec![field("output")],
            dependencies: vec![],
            runtime: RuntimeRequirements {
                network: NetworkRequirement::None,
                storage: StorageRequirement::None,
                minimum_memory_bytes: None,
                maximum_duration_ms: None,
            },
        };
        let input = c.encode_input_frame(&value("input", "abc")).unwrap();
        let output = c.encode_output_frame(&value("output", "ABC")).unwrap();
        let i = PortableImplementationIdentity {
            repository_url: "https://example.invalid/fixture".into(),
            commit_sha: "a".repeat(40),
            implementation_sha256: "b".repeat(64),
            runtime_sha256: "c".repeat(64),
            dependencies_sha256: "d".repeat(64),
        };
        let b = PortableExecutionBinding::prepare("1".repeat(64), &c, i, "e".repeat(64), &input)
            .unwrap();
        (c, b, input, output)
    }
    const EVIDENCE: &[u8] =
        b"synthetic trusted-host test observation, not real behavioral evidence";
    fn registered(
        c: &CapabilityContract,
        b: &PortableExecutionBinding,
        input: &[u8],
    ) -> PortableExecutionLedger {
        let mut l = PortableExecutionLedger::default();
        // Test-only stand-in for an independently supplied approval digest.
        l.register_approved(b.clone(), c, input, &b.binding_sha256().unwrap())
            .unwrap();
        l
    }

    #[test]
    #[ignore = "requires exact cached Python image; first-party fixture and existing isolated preflight only"]
    fn live_measured_binding_durable_admission() {
        use composer_integration::{
            AdapterLanguage, PolyglotComponent, PolyglotContractCase, ProcessAdapterReview,
            preflight_verified_process_outputs,
        };
        use composer_intelligence::{
            CapsuleManifest, CapsuleOptions, SourceLanguage, analyze_repository,
            create_feature_capsule,
        };
        use std::{fs, path::PathBuf};
        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = std::env::temp_dir().join(format!(
            "composer-measured-binding-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let scratch = Scratch(root);
        let root = &scratch.0;
        let source = root.join("source");
        let deps = root.join("dependencies");
        let ledger_path = root.join("ledger");
        for path in [&source, &deps, &ledger_path] {
            fs::create_dir(path).unwrap();
        }
        let script = "import json,sys\ndef uppercase(text):\n    return text.upper()\nif __name__=='__main__':\n    print(json.dumps({'output': uppercase(json.load(sys.stdin)['input'])}))\n";
        fs::write(source.join("main.py"), script).unwrap();
        fs::write(source.join("LICENSE"), "MIT first-party fixture\n").unwrap();
        let graph = analyze_repository(&source).unwrap();
        let seed = graph
            .symbols
            .iter()
            .find(|s| s.name == "uppercase")
            .unwrap();
        let capsule = root.join("capsule");
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: "fixture".into(),
                description: "fixture".into(),
                seed_symbol_ids: vec![seed.id.clone()],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        let manifest_path = capsule.join("manifest.json");
        let mut manifest: CapsuleManifest =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest.source_repository_url = Some("https://example.invalid/fixture".into());
        manifest.source_commit_sha = Some("a".repeat(40));
        fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let (c, _, input, expected_frame) = fixture();
        // Independent fixed expectations for this repository-authored test.
        // This synthetic approval is not an owner approval for real upstream code.
        let cases = vec![
            PolyglotContractCase {
                input: serde_json::json!({"input":"abc"}),
                expected_output: serde_json::json!({"output":"ABC"}),
            },
            PolyglotContractCase {
                input: serde_json::json!({"input":"aZ9"}),
                expected_output: serde_json::json!({"output":"AZ9"}),
            },
        ];
        let contracts = root.join("contracts.json");
        let original_cases = serde_json::to_vec(&cases).unwrap();
        fs::write(&contracts, &original_cases).unwrap();
        let review = ProcessAdapterReview {
            manifest_sha256: digest(&fs::read(&manifest_path).unwrap()),
            repository_url: manifest.source_repository_url.unwrap(),
            commit_sha: manifest.source_commit_sha.unwrap(),
            entrypoint: "main.py".into(),
            contracts_sha256: digest(&original_cases),
            runtime_image_id:
                "sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7".into(),
            source: AdapterLanguage::Python,
            target: AdapterLanguage::JavaScript,
            license_reviewed: true,
            dependency_closure_reviewed: true,
            interface_reviewed: true,
            independent_contract_reviewed: true,
        };
        let prepare = |r: &ProcessAdapterReview| {
            PortableExecutionBinding::prepare_from_staged_artifacts(
                "1".repeat(64),
                &c,
                &capsule,
                &deps,
                &contracts,
                r,
                "e".repeat(64),
                &input,
            )
        };
        let (binding, measurement) = prepare(&review).unwrap();
        assert_eq!(
            binding.implementation.implementation_sha256,
            measurement.implementation_sha256
        );
        assert_eq!(
            binding.implementation.dependencies_sha256,
            measurement.dependency_staging_sha256
        );
        assert_eq!(
            binding.implementation.runtime_sha256,
            review.runtime_image_id.strip_prefix("sha256:").unwrap()
        );
        assert_eq!(measurement.contracts_sha256, review.contracts_sha256);
        let approved = binding.binding_sha256().unwrap();
        let ledger = DurablePortableExecutionLedger::open(&ledger_path).unwrap();
        assert_eq!(
            ledger.register_approved(binding.clone(), &c, &input, &"0".repeat(64)),
            Err(PortableBindingError::Approval)
        );
        // The old approval must fail even when a new case file and its review
        // digest are both supplied. No execution is attempted for mutations.
        let changed_cases = br#"[{"input":{"input":"abc"},"expected_output":{"output":"WRONG"}}]"#;
        fs::write(&contracts, changed_cases).unwrap();
        assert!(matches!(
            prepare(&review),
            Err(PortableBindingError::Observation)
        ));
        let mut changed_review = review.clone();
        changed_review.contracts_sha256 = digest(changed_cases);
        let (changed, _) = prepare(&changed_review).unwrap();
        assert_ne!(changed.binding_sha256().unwrap(), approved);
        assert_eq!(
            ledger.register_approved(changed, &c, &input, &approved),
            Err(PortableBindingError::Approval)
        );
        fs::write(&contracts, &original_cases).unwrap();
        // Staged dependency mutation also invalidates the old approval.
        fs::write(deps.join("fixture.bin"), b"not a real dependency").unwrap();
        let (changed, _) = prepare(&review).unwrap();
        assert_eq!(
            ledger.register_approved(changed, &c, &input, &approved),
            Err(PortableBindingError::Approval)
        );
        fs::remove_file(deps.join("fixture.bin")).unwrap();
        // Source mutation fails against the reviewed manifest.
        fs::write(capsule.join("source/main.py"), b"changed").unwrap();
        assert!(matches!(
            prepare(&review),
            Err(PortableBindingError::Observation)
        ));
        fs::write(capsule.join("source/main.py"), script).unwrap();
        assert_eq!(prepare(&review).unwrap().0, binding);
        ledger
            .register_approved(binding.clone(), &c, &input, &approved)
            .unwrap();
        // Capture the actual JSON bytes from the same read that passed the
        // independent equality check. CV01 is encoded from the observed value,
        // not from the expected value. This remains a JSON worker route.
        let component = PolyglotComponent {
            capsule_root: capsule.clone(),
            language: SourceLanguage::Python,
            entrypoint: review.entrypoint.clone(),
            runtime_image_id: review.runtime_image_id.clone(),
            contract_cases: serde_json::from_slice(&original_cases).unwrap(),
        };
        assert_eq!(component.contract_cases.len(), 2);
        let outputs =
            preflight_verified_process_outputs(&component, &root.join("preflight")).unwrap();
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].case_index, 1);
        assert_eq!(outputs[1].case_index, 2);
        // Python's default JSON spacing and newline must survive capture.
        assert_eq!(outputs[0].raw_json, b"{\"output\": \"ABC\"}\n");
        assert_eq!(outputs[1].raw_json, b"{\"output\": \"AZ9\"}\n");
        let actual_text = outputs[0]
            .value
            .as_object()
            .unwrap()
            .get("output")
            .unwrap()
            .as_str()
            .unwrap();
        let actual_frame = c
            .encode_output_frame(&value("output", actual_text))
            .unwrap();
        assert_eq!(actual_frame, expected_frame);
        let raw_output_sha256 = digest(&outputs[0].raw_json);
        let mut invalid = component.clone();
        invalid.contract_cases[1].expected_output = serde_json::json!({"output":"WRONG"});
        assert!(
            preflight_verified_process_outputs(&invalid, &root.join("negative-preflight")).is_err()
        );
        let (observed, after) = prepare(&review).unwrap();
        assert_eq!(observed, binding);
        assert_eq!(after, measurement);
        let evidence=serde_json::to_vec(&serde_json::json!({
            "fixture_only":true,"verifier":"preflight_verified_process_outputs",
            "verified_cases":2,"contracts_sha256":measurement.contracts_sha256,
            "binding_sha256":approved,"cv01_output_origin":"captured_json_value_host_encoded", "worker_json_sha256":raw_output_sha256
        })).unwrap();
        let receipt = ledger
            .record_host_verified_result(&observed, &c, &input, &actual_frame, &evidence)
            .unwrap();
        assert_eq!(receipt.output_sha256, digest(&actual_frame));
        assert_eq!(receipt.verification_evidence_sha256, digest(&evidence));
        let reopened = DurablePortableExecutionLedger::open(&ledger_path).unwrap();
        // The same semantic JSON with different whitespace is different raw
        // evidence. Recomputed evidence cannot substitute the host record.
        let mut changed_evidence: serde_json::Value = serde_json::from_slice(&evidence).unwrap();
        changed_evidence["worker_json_sha256"] = serde_json::json!(digest(b"{\"output\":\"ABC\"}"));
        let changed_evidence = serde_json::to_vec(&changed_evidence).unwrap();
        assert_eq!(
            reopened.accept_once(&receipt, &c, &input, &actual_frame, &changed_evidence),
            Err(PortableBindingError::Receipt)
        );
        let wrong = c.encode_output_frame(&value("output", "WRONG")).unwrap();
        assert_eq!(
            reopened.accept_once(&receipt, &c, &input, &wrong, &evidence),
            Err(PortableBindingError::Receipt)
        );
        assert_eq!(
            reopened
                .accept_once(&receipt, &c, &input, &actual_frame, &evidence)
                .unwrap(),
            value("output", "ABC")
        );
        assert_eq!(
            reopened.accept_once(&receipt, &c, &input, &actual_frame, &evidence),
            Err(PortableBindingError::Replay)
        );
        println!(
            "first-party measured binding: 2 isolated JSON cases passed; contract, dependency, source, approval, output and replay controls passed; CV01 encoded captured JSON value; raw JSON digest bound; mismatching case rejected"
        );
    }

    #[test]
    fn approved_record_is_admitted_once() {
        let (c, b, i, o) = fixture();
        let mut l = registered(&c, &b, &i);
        let r = l
            .record_host_verified_result(&b, &c, &i, &o, EVIDENCE)
            .unwrap();
        let json = serde_json::to_vec(&r).unwrap();
        let r: PortableExecutionReceipt = serde_json::from_slice(&json).unwrap();
        assert_eq!(
            l.accept_once(&r, &c, &i, &o, EVIDENCE).unwrap(),
            value("output", "ABC")
        );
        assert_eq!(
            l.accept_once(&r, &c, &i, &o, EVIDENCE),
            Err(PortableBindingError::Replay)
        );
        assert_eq!(
            l.record_host_verified_result(&b, &c, &i, &o, EVIDENCE),
            Err(PortableBindingError::Replay)
        );
        assert_eq!(
            l.register_approved(b.clone(), &c, &i, &b.binding_sha256().unwrap()),
            Err(PortableBindingError::Duplicate)
        );
    }
    #[test]
    fn approval_and_host_observation_are_required() {
        let (c, b, i, o) = fixture();
        let mut l = PortableExecutionLedger::default();
        assert_eq!(
            l.register_approved(b.clone(), &c, &i, &"0".repeat(64)),
            Err(PortableBindingError::Approval)
        );
        let r = PortableExecutionReceipt {
            schema_version: VERSION,
            binding: b.clone(),
            output_sha256: digest(&o),
            verification_evidence_sha256: digest(EVIDENCE),
        };
        assert_eq!(
            l.accept_once(&r, &c, &i, &o, EVIDENCE),
            Err(PortableBindingError::Unknown)
        );
        let mut l = registered(&c, &b, &i);
        assert_eq!(
            l.accept_once(&r, &c, &i, &o, EVIDENCE),
            Err(PortableBindingError::NotRecorded)
        );
    }
    #[test]
    fn rejects_changed_artifact_identity_and_authorization() {
        let (c, b, i, o) = fixture();
        let mut l = registered(&c, &b, &i);
        for mutate in [
            |x: &mut PortableExecutionBinding| {
                x.implementation.repository_url = "https://example.invalid/other".into()
            },
            |x: &mut PortableExecutionBinding| x.implementation.commit_sha = "f".repeat(40),
            |x: &mut PortableExecutionBinding| {
                x.implementation.implementation_sha256 = "f".repeat(64)
            },
            |x: &mut PortableExecutionBinding| x.implementation.runtime_sha256 = "f".repeat(64),
            |x: &mut PortableExecutionBinding| {
                x.implementation.dependencies_sha256 = "f".repeat(64)
            },
            |x: &mut PortableExecutionBinding| x.authorization_packet_sha256 = "f".repeat(64),
        ] {
            let mut other = b.clone();
            mutate(&mut other);
            assert_eq!(
                l.record_host_verified_result(&other, &c, &i, &o, EVIDENCE),
                Err(PortableBindingError::Observation)
            );
            assert_eq!(
                l.register_approved(other, &c, &i, &b.binding_sha256().unwrap()),
                Err(PortableBindingError::Approval)
            );
        }
        l.record_host_verified_result(&b, &c, &i, &o, EVIDENCE)
            .unwrap();
    }
    #[test]
    fn stale_or_edited_contract_and_substituted_input_fail() {
        let (mut c, b, i, o) = fixture();
        let mut l = registered(&c, &b, &i);
        c.revision += 1;
        assert_eq!(
            l.record_host_verified_result(&b, &c, &i, &o, EVIDENCE),
            Err(PortableBindingError::Contract)
        );
        c.revision -= 1;
        c.description = "changed same revision".into();
        assert_eq!(
            l.record_host_verified_result(&b, &c, &i, &o, EVIDENCE),
            Err(PortableBindingError::Contract)
        );
        c.description = "fixture".into();
        let other = c.encode_input_frame(&value("input", "other")).unwrap();
        assert_eq!(
            l.record_host_verified_result(&b, &c, &other, &o, EVIDENCE),
            Err(PortableBindingError::Frame)
        );
        assert_eq!(
            l.record_host_verified_result(&b, &c, &i, &i, EVIDENCE),
            Err(PortableBindingError::Frame)
        );
    }
    #[test]
    fn rejects_substitution_even_with_recomputed_untrusted_hashes() {
        let (c, b, i, o) = fixture();
        let mut l = registered(&c, &b, &i);
        let r = l
            .record_host_verified_result(&b, &c, &i, &o, EVIDENCE)
            .unwrap();
        let other = c.encode_output_frame(&value("output", "WRONG")).unwrap();
        let mut forged = r.clone();
        forged.output_sha256 = digest(&other);
        assert_eq!(
            l.accept_once(&forged, &c, &i, &other, EVIDENCE),
            Err(PortableBindingError::Receipt)
        );
        assert_eq!(
            l.accept_once(&r, &c, &i, &other, EVIDENCE),
            Err(PortableBindingError::Receipt)
        );
        forged = r.clone();
        forged.verification_evidence_sha256 = digest(b"forged");
        assert_eq!(
            l.accept_once(&forged, &c, &i, &o, b"forged"),
            Err(PortableBindingError::Receipt)
        );
        assert_eq!(
            l.accept_once(&r, &c, &i, &o, b"forged"),
            Err(PortableBindingError::Receipt)
        );
        assert!(l.accept_once(&r, &c, &i, &o, EVIDENCE).is_ok());
    }
    #[test]
    fn bounded_ledger_and_strict_receipt_schema() {
        let (c, b, i, o) = fixture();
        let mut l = registered(&c, &b, &i);
        assert_eq!(
            l.record_host_verified_result(&b, &c, &i, &o, b""),
            Err(PortableBindingError::Evidence)
        );
        assert_eq!(
            l.record_host_verified_result(&b, &c, &i, &o, &vec![0; MAX_EVIDENCE + 1]),
            Err(PortableBindingError::Evidence)
        );
        let r = l
            .record_host_verified_result(&b, &c, &i, &o, EVIDENCE)
            .unwrap();
        let mut json = serde_json::to_value(&r).unwrap();
        json["execution_authorized"] = serde_json::json!(true);
        assert!(serde_json::from_value::<PortableExecutionReceipt>(json).is_err());
        for n in 2..=MAX_REQUESTS {
            let mut other = b.clone();
            other.request_id = format!("{n:064x}");
            let approved = other.binding_sha256().unwrap();
            l.register_approved(other, &c, &i, &approved).unwrap();
        }
        let mut other = b.clone();
        other.request_id = "f".repeat(64);
        let approved = other.binding_sha256().unwrap();
        assert_eq!(
            l.register_approved(other, &c, &i, &approved),
            Err(PortableBindingError::Capacity)
        );
        assert!(l.accept_once(&r, &c, &i, &o, EVIDENCE).is_ok());
    }
}

#[path = "portable_durable_ledger.rs"]
mod durable;
pub use durable::DurablePortableExecutionLedger;
