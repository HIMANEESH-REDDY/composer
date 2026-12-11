//! Checked in-memory dataflow between portable contracts. An accepted edge
//! establishes declared shape compatibility, not semantic equivalence,
//! an executable transport, source approval, or a resource grant.
use crate::{
    CapabilityContract, CapabilityContractError, CapabilityDependency, CapabilityValueError,
    ContractField, ContractType, ContractValue,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityFieldMapping {
    pub source: String,
    pub target: String,
}

/// A single producer supplying the complete input record of one consumer.
/// Unused producer outputs may be projected out. Fan-in requires a
/// separately validated graph-level assembly step, not implicit merging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityEdge {
    pub producer: CapabilityDependency,
    pub consumer: CapabilityDependency,
    pub fields: Vec<CapabilityFieldMapping>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CapabilityEdgeError {
    #[error("invalid contract: {0}")]
    Contract(#[from] CapabilityContractError),
    #[error("edge identity or revision mismatch")]
    Identity,
    #[error("consumer does not declare the producer dependency")]
    Dependency,
    #[error("edge must map each consumer input exactly once from distinct declared outputs")]
    Mapping,
    #[error("incompatible declared types at {0}")]
    Type(String),
    #[error("producer integer range is not contained in consumer range at {0}")]
    Range(String),
    #[error("nullable producer cannot satisfy nonnullable consumer at {0}")]
    Nullability(String),
    #[error("declared units differ at {0}")]
    Unit(String),
    #[error("nested record shapes differ at {0}")]
    Shape(String),
    #[error("producer output rejected: {0}")]
    Output(CapabilityValueError),
    #[error("consumer input rejected: {0}")]
    Input(CapabilityValueError),
}

pub(crate) fn field_compatible(
    source: &ContractField,
    target: &ContractField,
    path: &str,
) -> Result<(), CapabilityEdgeError> {
    if source.unit != target.unit {
        return Err(CapabilityEdgeError::Unit(path.into()));
    }
    type_compatible(&source.data_type, &target.data_type, path)
}

// Called only after both declarations pass their structural depth/node bounds.
fn type_compatible(
    source: &ContractType,
    target: &ContractType,
    path: &str,
) -> Result<(), CapabilityEdgeError> {
    use CapabilityEdgeError as E;
    use ContractType as T;
    match (source, target) {
        (T::Nullable { value: s }, T::Nullable { value: t }) => type_compatible(s, t, path),
        (T::Nullable { .. }, _) => Err(E::Nullability(path.into())),
        (s, T::Nullable { value: t }) => type_compatible(s, t, path),
        (T::Text, T::Text)
        | (T::Boolean, T::Boolean)
        | (T::Bytes, T::Bytes)
        | (T::Float64, T::Float64) => Ok(()),
        (
            T::Integer {
                minimum: s_min,
                maximum: s_max,
            },
            T::Integer {
                minimum: t_min,
                maximum: t_max,
            },
        ) => {
            if s_min >= t_min && s_max <= t_max {
                Ok(())
            } else {
                Err(E::Range(path.into()))
            }
        }
        (T::List { item: s }, T::List { item: t }) => type_compatible(s, t, &format!("{path}[]")),
        (T::Record { fields: s }, T::Record { fields: t }) => {
            if s.len() != t.len() {
                return Err(E::Shape(path.into()));
            }
            for field in t {
                let source_field = s
                    .iter()
                    .find(|f| f.name == field.name)
                    .ok_or_else(|| E::Shape(path.into()))?;
                field_compatible(source_field, field, &format!("{path}.{}", field.name))?;
            }
            Ok(())
        }
        _ => Err(E::Type(path.into())),
    }
}

impl CapabilityEdge {
    /// Validate explicit, revision-bound mapping and declared type containment.
    /// Both contracts must also be part of a separately validated dependency set.
    pub fn validate(
        &self,
        producer: &CapabilityContract,
        consumer: &CapabilityContract,
    ) -> Result<(), CapabilityEdgeError> {
        use CapabilityEdgeError as E;
        producer.validate()?;
        consumer.validate()?;
        let matches = |binding: &CapabilityDependency, c: &CapabilityContract| {
            binding.capability_id == c.capability_id && binding.revision == c.revision
        };
        if !matches(&self.producer, producer)
            || !matches(&self.consumer, consumer)
            || producer.capability_id == consumer.capability_id
        {
            return Err(E::Identity);
        }
        if !consumer.dependencies.contains(&self.producer) {
            return Err(E::Dependency);
        }
        if self.fields.is_empty() || self.fields.len() != consumer.inputs.len() {
            return Err(E::Mapping);
        }
        let mut sources = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for mapping in &self.fields {
            let source = producer
                .outputs
                .iter()
                .find(|f| f.name == mapping.source)
                .ok_or(E::Mapping)?;
            let target = consumer
                .inputs
                .iter()
                .find(|f| f.name == mapping.target)
                .ok_or(E::Mapping)?;
            if !sources.insert(&source.name) || !targets.insert(&target.name) {
                return Err(E::Mapping);
            }
            field_compatible(source, target, &format!("input.{}", target.name))?;
        }
        Ok(())
    }

    /// Validate the full decoded producer output, project the explicitly mapped
    /// fields, then validate the resulting consumer record. Recheck the
    /// declaration and revision every call; never trust a stale prior check.
    /// No code execution, serialization, numeric conversion or unit conversion.
    pub fn transfer(
        &self,
        producer: &CapabilityContract,
        consumer: &CapabilityContract,
        output: &ContractValue,
    ) -> Result<ContractValue, CapabilityEdgeError> {
        self.validate(producer, consumer)?;
        producer
            .validate_output_value(output)
            .map_err(CapabilityEdgeError::Output)?;
        let ContractValue::Record(values) = output else {
            return Err(CapabilityEdgeError::Mapping);
        };
        let mut projected = BTreeMap::new();
        for mapping in &self.fields {
            let value = values
                .get(&mapping.source)
                .ok_or(CapabilityEdgeError::Mapping)?;
            // Output validation bounded the source payload and value nodes.
            // Distinct source fields ensure projection cannot duplicate it.
            projected.insert(mapping.target.clone(), value.clone());
        }
        let input = ContractValue::Record(projected);
        consumer
            .validate_input_value(&input)
            .map_err(CapabilityEdgeError::Input)?;
        Ok(input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CAPABILITY_CONTRACT_VERSION, NetworkRequirement, RuntimeRequirements, StorageRequirement,
        validate_capability_contracts,
    };
    use ContractType as T;
    use ContractValue as V;

    fn field(name: &str, data_type: T) -> ContractField {
        ContractField {
            name: name.into(),
            description: "fixture".into(),
            data_type,
            unit: None,
        }
    }
    fn identity(c: &CapabilityContract) -> CapabilityDependency {
        CapabilityDependency {
            capability_id: c.capability_id.clone(),
            revision: c.revision,
        }
    }
    fn contract(
        id: &str,
        inputs: Vec<ContractField>,
        outputs: Vec<ContractField>,
    ) -> CapabilityContract {
        CapabilityContract {
            schema_version: CAPABILITY_CONTRACT_VERSION,
            capability_id: id.into(),
            revision: 1,
            description: "fixture capability".into(),
            inputs,
            outputs,
            dependencies: vec![],
            runtime: RuntimeRequirements {
                network: NetworkRequirement::None,
                storage: StorageRequirement::None,
                minimum_memory_bytes: None,
                maximum_duration_ms: None,
            },
        }
    }
    fn mapping(source: &str, target: &str) -> CapabilityFieldMapping {
        CapabilityFieldMapping {
            source: source.into(),
            target: target.into(),
        }
    }
    fn pair(source: T, target: T) -> (CapabilityContract, CapabilityContract, CapabilityEdge) {
        let p = contract("producer", vec![], vec![field("result", source)]);
        let mut c = contract(
            "consumer",
            vec![field("value", target)],
            vec![field("done", T::Boolean)],
        );
        c.dependencies.push(identity(&p));
        let e = CapabilityEdge {
            producer: identity(&p),
            consumer: identity(&c),
            fields: vec![mapping("result", "value")],
        };
        (p, c, e)
    }
    fn integer(minimum: i64, maximum: i64) -> T {
        T::Integer { minimum, maximum }
    }
    fn record(name: &str, value: V) -> V {
        V::Record(BTreeMap::from([(name.into(), value)]))
    }
    fn nullable(value: T) -> T {
        T::Nullable {
            value: Box::new(value),
        }
    }

    #[test]
    fn explicit_renaming_and_range_containment_preserve_values() {
        let (mut p, c, e) = pair(integer(0, i64::MAX), integer(i64::MIN, i64::MAX));
        p.outputs.push(field("diagnostic", T::Text));
        validate_capability_contracts(&[p.clone(), c.clone()]).unwrap();
        let output = V::Record(BTreeMap::from([
            ("result".into(), V::Integer(i64::MAX)),
            ("diagnostic".into(), V::Text("unused".into())),
        ]));
        assert_eq!(
            e.transfer(&p, &c, &output).unwrap(),
            record("value", V::Integer(i64::MAX))
        );
        let serialized = serde_json::to_value(&e).unwrap();
        assert!(serialized.get("execution_authorized").is_none());
        assert_eq!(
            serde_json::from_value::<CapabilityEdge>(serialized).unwrap(),
            e
        );
    }

    #[test]
    fn rejects_narrowing_and_implicit_cross_type_conversion() {
        for (s, t) in [
            (integer(-1, 10), integer(0, 10)),
            (integer(0, 11), integer(0, 10)),
        ] {
            let (p, c, e) = pair(s, t);
            assert_eq!(
                e.validate(&p, &c),
                Err(CapabilityEdgeError::Range("input.value".into()))
            );
        }
        for (s, t) in [
            (integer(0, 1), T::Float64),
            (T::Bytes, T::Text),
            (T::Boolean, integer(0, 1)),
        ] {
            let (p, c, e) = pair(s, t);
            assert_eq!(
                e.validate(&p, &c),
                Err(CapabilityEdgeError::Type("input.value".into()))
            );
        }
    }

    #[test]
    fn nullability_can_widen_but_never_narrow() {
        let (p, c, e) = pair(T::Text, nullable(T::Text));
        assert_eq!(
            e.transfer(&p, &c, &record("result", V::Text("text".into())))
                .unwrap(),
            record("value", V::Text("text".into()))
        );
        let (p, c, e) = pair(nullable(T::Text), nullable(T::Text));
        assert_eq!(
            e.transfer(&p, &c, &record("result", V::Null)).unwrap(),
            record("value", V::Null)
        );
        let (p, c, e) = pair(nullable(T::Text), T::Text);
        assert_eq!(
            e.validate(&p, &c),
            Err(CapabilityEdgeError::Nullability("input.value".into()))
        );
    }

    #[test]
    fn nested_structures_check_names_units_and_ranges() {
        let nested = |unit: &str, maximum| T::List {
            item: Box::new(T::Record {
                fields: vec![
                    ContractField {
                        name: "distance".into(),
                        description: "fixture".into(),
                        data_type: integer(0, maximum),
                        unit: Some(unit.into()),
                    },
                    field("label", T::Text),
                ],
            }),
        };
        let (p, mut c, e) = pair(nested("m", 10), nested("m", 20));
        e.validate(&p, &c).unwrap();
        c.inputs[0].data_type = nested("cm", 20);
        assert_eq!(
            e.validate(&p, &c),
            Err(CapabilityEdgeError::Unit("input.value[].distance".into()))
        );
        c.inputs[0].data_type = nested("m", 5);
        assert_eq!(
            e.validate(&p, &c),
            Err(CapabilityEdgeError::Range("input.value[].distance".into()))
        );
        c.inputs[0].data_type = T::List {
            item: Box::new(T::Record {
                fields: vec![field("label", T::Text)],
            }),
        };
        assert_eq!(
            e.validate(&p, &c),
            Err(CapabilityEdgeError::Shape("input.value[]".into()))
        );
    }

    #[test]
    fn mapping_and_revision_must_be_explicit_complete_and_current() {
        let (mut p, mut c, mut e) = pair(T::Text, T::Text);
        c.inputs.push(field("other", T::Text));
        assert_eq!(e.validate(&p, &c), Err(CapabilityEdgeError::Mapping));
        e.fields.push(mapping("result", "other"));
        assert_eq!(e.validate(&p, &c), Err(CapabilityEdgeError::Mapping));
        p.outputs.push(field("extra", T::Text));
        e.fields[1] = mapping("extra", "value");
        assert_eq!(e.validate(&p, &c), Err(CapabilityEdgeError::Mapping));
        e.fields[1] = mapping("extra", "other");
        e.validate(&p, &c).unwrap();
        c.dependencies.clear();
        assert_eq!(e.validate(&p, &c), Err(CapabilityEdgeError::Dependency));
        c.dependencies.push(identity(&p));
        c.revision += 1;
        assert_eq!(e.validate(&p, &c), Err(CapabilityEdgeError::Identity));
    }

    #[test]
    fn runtime_values_are_checked_on_both_sides() {
        let (mut p, c, e) = pair(integer(0, 10), integer(0, 20));
        p.outputs.push(field("unused", T::Boolean));
        let invalid = V::Record(BTreeMap::from([
            ("result".into(), V::Integer(5)),
            ("unused".into(), V::Text("private".into())),
        ]));
        assert_eq!(
            e.transfer(&p, &c, &invalid),
            Err(CapabilityEdgeError::Output(CapabilityValueError::Type(
                "output.unused".into()
            )))
        );
        let (p, c, e) = pair(T::Text, nullable(T::Text));
        // Renaming plus added nullable wrapper must still obey the target
        // validation budget, not merely the declared shape.
        let (p, c, e) = {
            let mut c = c;
            c.inputs[0].name = "longer_name".into();
            let mut e = e;
            e.fields[0].target = "longer_name".into();
            (p, c, e)
        };
        let output = record("result", V::Text("x".repeat(1024 * 1024 - "result".len())));
        assert_eq!(
            e.transfer(&p, &c, &output),
            Err(CapabilityEdgeError::Input(CapabilityValueError::Limit))
        );
    }

    #[test]
    fn units_are_not_inferred_and_unknown_authority_fields_rejected() {
        let (mut p, mut c, e) = pair(T::Float64, T::Float64);
        p.outputs[0].unit = Some("m".into());
        assert_eq!(
            e.validate(&p, &c),
            Err(CapabilityEdgeError::Unit("input.value".into()))
        );
        c.inputs[0].unit = Some("m".into());
        e.validate(&p, &c).unwrap();
        let mut json = serde_json::to_value(&e).unwrap();
        json["execution_authorized"] = serde_json::json!(true);
        assert!(serde_json::from_value::<CapabilityEdge>(json).is_err());
    }
}
