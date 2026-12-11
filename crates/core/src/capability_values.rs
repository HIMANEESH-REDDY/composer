//! In-memory portable values. Deliberately no implicit JSON, ABI, or wire
//! representation: each transport must establish its own lossless decoding.
use crate::{CapabilityContract, CapabilityContractError, ContractField, ContractType};
use std::collections::BTreeMap;
use thiserror::Error;

pub(crate) const MAX_VALUE_NODES: usize = 16_384;
const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum ContractValue {
    Null,
    Text(String),
    Boolean(bool),
    Bytes(Vec<u8>),
    Integer(i64),
    Float64(f64),
    List(Vec<ContractValue>),
    Record(BTreeMap<String, ContractValue>),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CapabilityValueError {
    #[error("invalid contract: {0}")]
    Contract(#[from] CapabilityContractError),
    #[error("type mismatch at {0}")]
    Type(String),
    #[error("record fields mismatch at {0}")]
    Fields(String),
    #[error("integer outside declared range at {0}")]
    Range(String),
    #[error("nonfinite floating point value at {0}")]
    Nonfinite(String),
    #[error("value exceeds validation budget")]
    Limit,
}

#[derive(Default)]
struct Budget {
    nodes: usize,
    bytes: usize,
}

impl Budget {
    fn node(&mut self) -> Result<(), CapabilityValueError> {
        self.nodes += 1;
        if self.nodes > MAX_VALUE_NODES {
            return Err(CapabilityValueError::Limit);
        }
        Ok(())
    }

    fn payload(&mut self, bytes: usize) -> Result<(), CapabilityValueError> {
        self.bytes = self
            .bytes
            .checked_add(bytes)
            .ok_or(CapabilityValueError::Limit)?;
        if self.bytes > MAX_PAYLOAD_BYTES {
            return Err(CapabilityValueError::Limit);
        }
        Ok(())
    }
}

fn record(
    fields: &[ContractField],
    value: &ContractValue,
    path: &str,
    budget: &mut Budget,
) -> Result<(), CapabilityValueError> {
    let ContractValue::Record(values) = value else {
        return Err(CapabilityValueError::Type(path.into()));
    };
    if fields.len() != values.len() {
        return Err(CapabilityValueError::Fields(path.into()));
    }
    for field in fields {
        // Only use validated declaration names, not unexpected user keys,
        // and never include actual data in error messages.
        let actual = values
            .get(&field.name)
            .ok_or_else(|| CapabilityValueError::Fields(path.into()))?;
        budget.payload(field.name.len())?;
        check(
            &field.data_type,
            actual,
            &format!("{path}.{}", field.name),
            budget,
        )?;
    }
    Ok(())
}

fn check(
    ty: &ContractType,
    value: &ContractValue,
    path: &str,
    budget: &mut Budget,
) -> Result<(), CapabilityValueError> {
    use CapabilityValueError as E;
    use ContractValue as V;
    budget.node()?;
    match (ty, value) {
        (ContractType::Nullable { .. }, V::Null) => Ok(()),
        (ContractType::Nullable { value: inner }, v) => check(inner, v, path, budget),
        (ContractType::Text, V::Text(s)) => budget.payload(s.len()),
        (ContractType::Bytes, V::Bytes(b)) => budget.payload(b.len()),
        (ContractType::Boolean, V::Boolean(_)) => budget.payload(1),
        (ContractType::Integer { minimum, maximum }, V::Integer(n)) => {
            if !(minimum..=maximum).contains(&n) {
                return Err(E::Range(path.into()));
            }
            budget.payload(8)
        }
        (ContractType::Float64, V::Float64(n)) => {
            if !n.is_finite() {
                return Err(E::Nonfinite(path.into()));
            }
            budget.payload(8)
        }
        (ContractType::List { item }, V::List(values)) => {
            // Avoid iterating an oversized list, even when every item is empty.
            if values.len() > MAX_VALUE_NODES.saturating_sub(budget.nodes) {
                return Err(E::Limit);
            }
            for (index, value) in values.iter().enumerate() {
                check(item, value, &format!("{path}[{index}]"), budget)?;
            }
            Ok(())
        }
        (ContractType::Record { fields }, V::Record(_)) => record(fields, value, path, budget),
        _ => Err(E::Type(path.into())),
    }
}

impl CapabilityContract {
    /// Validate decoded input values. Units and runtime requirements still
    /// require separate compatibility and enforcement checks.
    pub fn validate_input_value(&self, value: &ContractValue) -> Result<(), CapabilityValueError> {
        self.validate()?;
        let mut budget = Budget::default();
        budget.node()?;
        record(&self.inputs, value, "input", &mut budget)
    }

    /// Validate a complete projected input using borrowed values before cloning.
    /// Shares the same field, payload, node and type checks as normal input validation.
    pub(crate) fn validate_borrowed_input(
        &self,
        values: &BTreeMap<&str, &ContractValue>,
    ) -> Result<(), CapabilityValueError> {
        self.validate()?;
        let mut budget = Budget::default();
        budget.node()?;
        if values.len() != self.inputs.len() {
            return Err(CapabilityValueError::Fields("input".into()));
        }
        for field in &self.inputs {
            let value = values
                .get(field.name.as_str())
                .ok_or_else(|| CapabilityValueError::Fields("input".into()))?;
            budget.payload(field.name.len())?;
            check(
                &field.data_type,
                value,
                &format!("input.{}", field.name),
                &mut budget,
            )?;
        }
        Ok(())
    }

    /// Validate decoded output values, not whether the implementation performed
    /// the correct operation. Independent behavioral contracts remain mandatory.
    pub fn validate_output_value(&self, value: &ContractValue) -> Result<(), CapabilityValueError> {
        self.validate()?;
        let mut budget = Budget::default();
        budget.node()?;
        record(&self.outputs, value, "output", &mut budget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CAPABILITY_CONTRACT_VERSION, NetworkRequirement, RuntimeRequirements, StorageRequirement,
    };
    use ContractValue as V;
    fn field(name: &str, data_type: ContractType) -> ContractField {
        ContractField {
            name: name.into(),
            description: "test field".into(),
            data_type,
            unit: None,
        }
    }
    fn contract(input: ContractType, output: ContractType) -> CapabilityContract {
        CapabilityContract {
            schema_version: CAPABILITY_CONTRACT_VERSION,
            capability_id: "sample".into(),
            revision: 1,
            description: "test capability".into(),
            inputs: vec![field("value", input)],
            outputs: vec![field("result", output)],
            dependencies: vec![],
            runtime: RuntimeRequirements {
                network: NetworkRequirement::None,
                storage: StorageRequirement::None,
                minimum_memory_bytes: None,
                maximum_duration_ms: None,
            },
        }
    }
    fn obj(name: &str, value: V) -> V {
        V::Record(BTreeMap::from([(name.into(), value)]))
    }

    #[test]
    fn exact_integer_bounds_and_no_implicit_coercion() {
        let c = contract(
            ContractType::Integer {
                minimum: i64::MIN,
                maximum: i64::MAX,
            },
            ContractType::Integer {
                minimum: 0,
                maximum: 42,
            },
        );
        for n in [i64::MIN, i64::MAX, 9_007_199_254_740_992] {
            c.validate_input_value(&obj("value", V::Integer(n)))
                .unwrap();
        }
        for n in [0, 42] {
            c.validate_output_value(&obj("result", V::Integer(n)))
                .unwrap();
        }
        for n in [-1, 43] {
            assert_eq!(
                c.validate_output_value(&obj("result", V::Integer(n))),
                Err(CapabilityValueError::Range("output.result".into()))
            );
        }
        for v in [
            V::Float64(1.0),
            V::Boolean(true),
            V::Text("1".into()),
            V::Null,
        ] {
            assert_eq!(
                c.validate_input_value(&obj("value", v)),
                Err(CapabilityValueError::Type("input.value".into()))
            );
        }
    }

    #[test]
    fn rejects_nonfinite_floats_and_preserves_binary_values() {
        let c = contract(ContractType::Bytes, ContractType::Float64);
        c.validate_input_value(&obj("value", V::Bytes(vec![0, 255, 128])))
            .unwrap();
        assert!(
            c.validate_input_value(&obj("value", V::Text("00ff80".into())))
                .is_err()
        );
        for n in [0.0, -0.0, f64::MAX, f64::MIN_POSITIVE] {
            c.validate_output_value(&obj("result", V::Float64(n)))
                .unwrap();
        }
        for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                c.validate_output_value(&obj("result", V::Float64(n))),
                Err(CapabilityValueError::Nonfinite("output.result".into()))
            );
        }
    }

    #[test]
    fn nested_values_nullable_is_not_optional_and_errors_are_redacted() {
        let c = contract(
            ContractType::List {
                item: Box::new(ContractType::Record {
                    fields: vec![
                        field(
                            "text",
                            ContractType::Nullable {
                                value: Box::new(ContractType::Text),
                            },
                        ),
                        field("enabled", ContractType::Boolean),
                    ],
                }),
            },
            ContractType::Boolean,
        );
        let row = |text| {
            V::Record(BTreeMap::from([
                ("text".into(), text),
                ("enabled".into(), V::Boolean(true)),
            ]))
        };
        c.validate_input_value(&obj(
            "value",
            V::List(vec![row(V::Null), row(V::Text("caf?".into()))]),
        ))
        .unwrap();
        assert_eq!(
            c.validate_input_value(&obj("value", V::List(vec![row(V::Bytes(vec![1]))]))),
            Err(CapabilityValueError::Type("input.value[0].text".into()))
        );
        let bad = obj(
            "value",
            V::List(vec![V::Record(BTreeMap::from([
                ("enabled".into(), V::Boolean(true)),
                ("PRIVATE_SENTINEL".into(), V::Text("secret".into())),
            ]))]),
        );
        let err = c.validate_input_value(&bad).unwrap_err().to_string();
        assert_eq!(err, "record fields mismatch at input.value[0]");
        assert!(
            c.validate_input_value(&obj(
                "value",
                V::List(vec![obj("enabled", V::Boolean(true))])
            ))
            .is_err()
        );
        assert!(
            c.validate_output_value(&V::Record(BTreeMap::new()))
                .is_err()
        );
    }

    #[test]
    fn enforces_payload_and_node_budgets_across_nested_values() {
        let c = contract(
            ContractType::List {
                item: Box::new(ContractType::Text),
            },
            ContractType::Bytes,
        );
        c.validate_input_value(&obj(
            "value",
            V::List(vec![V::Text(String::new()); MAX_VALUE_NODES - 2]),
        ))
        .unwrap();
        assert_eq!(
            c.validate_input_value(&obj(
                "value",
                V::List(vec![V::Text(String::new()); MAX_VALUE_NODES - 1])
            )),
            Err(CapabilityValueError::Limit)
        );
        c.validate_output_value(&obj(
            "result",
            V::Bytes(vec![0; MAX_PAYLOAD_BYTES - "result".len()]),
        ))
        .unwrap();
        assert_eq!(
            c.validate_output_value(&obj("result", V::Bytes(vec![0; MAX_PAYLOAD_BYTES]))),
            Err(CapabilityValueError::Limit)
        );
        assert_eq!(
            c.validate_input_value(&obj(
                "value",
                V::List(vec![V::Text("x".repeat(MAX_PAYLOAD_BYTES / 2)); 2])
            )),
            Err(CapabilityValueError::Limit)
        );
    }

    #[test]
    fn validates_declaration_before_values_and_accepts_empty_inputs_only_when_declared() {
        let mut c = contract(ContractType::Text, ContractType::Text);
        c.inputs.clear();
        c.validate_input_value(&V::Record(BTreeMap::new())).unwrap();
        assert!(c.validate_input_value(&V::Null).is_err());
        c.schema_version = 0;
        assert_eq!(
            c.validate_input_value(&V::Record(BTreeMap::new())),
            Err(CapabilityValueError::Contract(
                CapabilityContractError::UnsupportedVersion
            ))
        );
    }
}
