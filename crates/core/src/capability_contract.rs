//! Portable capability declarations. A valid declaration is not an implementation,
//! a runtime allocation, a permission grant, or evidence of behavior.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub const CAPABILITY_CONTRACT_VERSION: u32 = 1;
pub const JSON_SAFE_INTEGER_MAX: i64 = 9_007_199_254_740_991;
const MAX_FIELDS: usize = 32;
const MAX_TYPES: usize = 256;
const MAX_DEPTH: usize = 8;
const MAX_CONTRACTS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ContractType {
    Text,
    Boolean,
    Bytes,
    Integer { minimum: i64, maximum: i64 },
    Float64,
    List { item: Box<ContractType> },
    Record { fields: Vec<ContractField> },
    Nullable { value: Box<ContractType> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractField {
    pub name: String,
    pub description: String,
    pub data_type: ContractType,
    /// Semantic unit, if relevant. No implicit unit conversions are allowed.
    pub unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityDependency {
    pub capability_id: String,
    /// Exact declaration revision, not a package or source version.
    pub revision: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkRequirement {
    None,
    Required,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageRequirement {
    None,
    Temporary,
    Persistent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeRequirements {
    pub network: NetworkRequirement,
    pub storage: StorageRequirement,
    /// Minimum required memory, not an enforced allocation.
    pub minimum_memory_bytes: Option<u64>,
    /// Maximum acceptable duration, not an enforced timeout.
    pub maximum_duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityContract {
    pub schema_version: u32,
    pub capability_id: String,
    pub revision: u32,
    pub description: String,
    pub inputs: Vec<ContractField>,
    pub outputs: Vec<ContractField>,
    pub dependencies: Vec<CapabilityDependency>,
    pub runtime: RuntimeRequirements,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CapabilityContractError {
    #[error("unsupported capability contract schema version")]
    UnsupportedVersion,
    #[error("invalid capability identity or revision")]
    Identity,
    #[error("invalid description, unit, or field name")]
    Field,
    #[error("duplicate field name: {0}")]
    DuplicateField(String),
    #[error("contract exceeds structural limits")]
    StructuralLimit,
    #[error("output declaration must not be empty")]
    MissingOutput,
    #[error("integer minimum exceeds maximum")]
    IntegerRange,
    #[error("invalid runtime resource requirement")]
    Runtime,
    #[error("invalid, duplicate, or self-referential dependency")]
    Dependency,
    #[error("duplicate capability identity in contract set")]
    DuplicateCapability,
    #[error("dependency missing or revision does not match: {0}")]
    UnresolvedDependency(String),
    #[error("cyclic capability dependencies")]
    DependencyCycle,
}

fn identifier(s: &str, separator: u8) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == separator)
        && !s.as_bytes().windows(2).any(|w| w == [separator, separator])
}

fn description(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}

fn fields(
    fields: &[ContractField],
    depth: usize,
    nodes: &mut usize,
) -> Result<(), CapabilityContractError> {
    use CapabilityContractError as E;
    if fields.len() > MAX_FIELDS {
        return Err(E::StructuralLimit);
    }
    let mut seen = BTreeSet::new();
    for field in fields {
        if !identifier(&field.name, b'_')
            || !description(&field.description, 512)
            || field.unit.as_ref().is_some_and(|u| !description(u, 64))
        {
            return Err(E::Field);
        }
        if !seen.insert(&field.name) {
            return Err(E::DuplicateField(field.name.clone()));
        }
        validate_type(&field.data_type, depth, nodes)?;
    }
    Ok(())
}

fn validate_type(
    ty: &ContractType,
    depth: usize,
    nodes: &mut usize,
) -> Result<(), CapabilityContractError> {
    use CapabilityContractError as E;
    *nodes += 1;
    if depth > MAX_DEPTH || *nodes > MAX_TYPES {
        return Err(E::StructuralLimit);
    }
    match ty {
        ContractType::Integer { minimum, maximum } if minimum > maximum => Err(E::IntegerRange),
        ContractType::List { item } | ContractType::Nullable { value: item } => {
            validate_type(item, depth + 1, nodes)
        }
        ContractType::Record { fields: members } => fields(members, depth + 1, nodes),
        _ => Ok(()),
    }
}

impl CapabilityContract {
    /// Check the declaration, not the implementation or its execution rights.
    pub fn validate(&self) -> Result<(), CapabilityContractError> {
        use CapabilityContractError as E;
        if self.schema_version != CAPABILITY_CONTRACT_VERSION {
            return Err(E::UnsupportedVersion);
        }
        if !identifier(&self.capability_id, b'-') || self.revision == 0 {
            return Err(E::Identity);
        }
        if !description(&self.description, 512) {
            return Err(E::Field);
        }
        if self.outputs.is_empty() {
            return Err(E::MissingOutput);
        }
        let mut nodes = 0;
        fields(&self.inputs, 1, &mut nodes)?;
        fields(&self.outputs, 1, &mut nodes)?;
        if self.runtime.minimum_memory_bytes == Some(0)
            || self.runtime.maximum_duration_ms == Some(0)
        {
            return Err(E::Runtime);
        }
        if self.dependencies.len() > MAX_CONTRACTS {
            return Err(E::StructuralLimit);
        }
        let mut seen = BTreeSet::new();
        for dep in &self.dependencies {
            if !identifier(&dep.capability_id, b'-')
                || dep.revision == 0
                || dep.capability_id == self.capability_id
                || !seen.insert(&dep.capability_id)
            {
                return Err(E::Dependency);
            }
        }
        Ok(())
    }
}

/// Validate a closed, acyclic set of declarations and exact dependency revisions.
/// Source acquisition, implementation bindings, and behavioral tests remain separate.
pub fn validate_capability_contracts(
    contracts: &[CapabilityContract],
) -> Result<(), CapabilityContractError> {
    use CapabilityContractError as E;
    if contracts.is_empty() || contracts.len() > MAX_CONTRACTS {
        return Err(E::StructuralLimit);
    }
    let mut by_id = BTreeMap::new();
    for contract in contracts {
        contract.validate()?;
        if by_id
            .insert(contract.capability_id.as_str(), contract)
            .is_some()
        {
            return Err(E::DuplicateCapability);
        }
    }
    for contract in contracts {
        for dep in &contract.dependencies {
            if by_id
                .get(dep.capability_id.as_str())
                .is_none_or(|c| c.revision != dep.revision)
            {
                return Err(E::UnresolvedDependency(dep.capability_id.clone()));
            }
        }
    }
    // Repeatedly remove leaves. Bounded by MAX_CONTRACTS; no recursive graph traversal.
    let mut resolved = BTreeSet::new();
    while resolved.len() < contracts.len() {
        let before = resolved.len();
        for contract in contracts {
            if contract
                .dependencies
                .iter()
                .all(|d| resolved.contains(d.capability_id.as_str()))
            {
                resolved.insert(contract.capability_id.as_str());
            }
        }
        if resolved.len() == before {
            return Err(E::DependencyCycle);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn field(name: &str, data_type: ContractType) -> ContractField {
        ContractField {
            name: name.into(),
            description: "test field".into(),
            data_type,
            unit: None,
        }
    }
    fn contract(id: &str) -> CapabilityContract {
        CapabilityContract {
            schema_version: CAPABILITY_CONTRACT_VERSION,
            capability_id: id.into(),
            revision: 1,
            description: "A reusable capability".into(),
            inputs: vec![field("text", ContractType::Text)],
            outputs: vec![field(
                "count",
                ContractType::Integer {
                    minimum: 0,
                    maximum: i64::MAX,
                },
            )],
            dependencies: vec![],
            runtime: RuntimeRequirements {
                network: NetworkRequirement::None,
                storage: StorageRequirement::None,
                minimum_memory_bytes: Some(1024),
                maximum_duration_ms: Some(1000),
            },
        }
    }
    fn dependency(id: &str, revision: u32) -> CapabilityDependency {
        CapabilityDependency {
            capability_id: id.into(),
            revision,
        }
    }

    #[test]
    fn versioned_declaration_round_trips_without_language_or_authority() {
        let mut c = contract("count-bytes");
        c.inputs[0].data_type = ContractType::List {
            item: Box::new(ContractType::Record {
                fields: vec![
                    field(
                        "payload",
                        ContractType::Nullable {
                            value: Box::new(ContractType::Bytes),
                        },
                    ),
                    field("weight", ContractType::Float64),
                    field("enabled", ContractType::Boolean),
                ],
            }),
        };
        c.validate().unwrap();
        let data = serde_json::to_value(&c).unwrap();
        assert!(data.get("language").is_none());
        assert!(data.get("execution_authorized").is_none());
        assert_eq!(
            serde_json::from_value::<CapabilityContract>(data).unwrap(),
            c
        );
    }

    #[test]
    fn rejects_schema_drift_and_undeclared_authority_fields() {
        let mut data = serde_json::to_value(contract("sample")).unwrap();
        data["execution_authorized"] = serde_json::json!(true);
        assert!(serde_json::from_value::<CapabilityContract>(data).is_err());
        let mut c = contract("sample");
        c.schema_version += 1;
        assert_eq!(
            c.validate(),
            Err(CapabilityContractError::UnsupportedVersion)
        );
    }

    #[test]
    fn rejects_invalid_ranges_names_and_duplicate_nested_fields() {
        let mut c = contract("sample");
        c.outputs[0].data_type = ContractType::Integer {
            minimum: 10,
            maximum: 0,
        };
        assert_eq!(c.validate(), Err(CapabilityContractError::IntegerRange));
        c.outputs[0].data_type = ContractType::Record {
            fields: vec![
                field("value", ContractType::Text),
                field("value", ContractType::Boolean),
            ],
        };
        assert_eq!(
            c.validate(),
            Err(CapabilityContractError::DuplicateField("value".into()))
        );
        c.outputs[0].data_type = ContractType::Text;
        c.outputs[0].name = "bad name".into();
        assert_eq!(c.validate(), Err(CapabilityContractError::Field));
    }

    #[test]
    fn bounds_structural_depth_and_runtime_claims() {
        let mut c = contract("sample");
        c.runtime.minimum_memory_bytes = Some(0);
        assert_eq!(c.validate(), Err(CapabilityContractError::Runtime));
        c.runtime.minimum_memory_bytes = None;
        for _ in 0..MAX_DEPTH {
            c.outputs[0].data_type = ContractType::List {
                item: Box::new(c.outputs[0].data_type.clone()),
            };
        }
        assert_eq!(c.validate(), Err(CapabilityContractError::StructuralLimit));
    }

    #[test]
    fn dependency_set_resolves_revisions_and_rejects_cycles() {
        let mut a = contract("first");
        let mut b = contract("second");
        b.dependencies.push(dependency("first", 1));
        assert_eq!(
            validate_capability_contracts(&[b.clone(), a.clone()]),
            Ok(())
        );
        b.dependencies[0].revision = 2;
        assert_eq!(
            validate_capability_contracts(&[a.clone(), b.clone()]),
            Err(CapabilityContractError::UnresolvedDependency(
                "first".into()
            ))
        );
        b.dependencies[0].revision = 1;
        a.dependencies.push(dependency("second", 1));
        assert_eq!(
            validate_capability_contracts(&[a, b]),
            Err(CapabilityContractError::DependencyCycle)
        );
    }

    #[test]
    fn rejects_missing_duplicate_and_self_dependencies() {
        let mut a = contract("first");
        a.dependencies.push(dependency("first", 1));
        assert_eq!(a.validate(), Err(CapabilityContractError::Dependency));
        a.dependencies = vec![dependency("second", 1), dependency("second", 2)];
        assert_eq!(a.validate(), Err(CapabilityContractError::Dependency));
        a.dependencies.pop();
        assert_eq!(
            validate_capability_contracts(&[a.clone()]),
            Err(CapabilityContractError::UnresolvedDependency(
                "second".into()
            ))
        );
        a.dependencies.clear();
        assert_eq!(
            validate_capability_contracts(&[a.clone(), a]),
            Err(CapabilityContractError::DuplicateCapability)
        );
    }
}
