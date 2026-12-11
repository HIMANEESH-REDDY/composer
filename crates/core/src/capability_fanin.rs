//! Bounded multi-producer input assembly. No scheduling, execution authority,
//! authentication, semantic inference or implicit merge.
use crate::{
    CapabilityContract, CapabilityContractError, CapabilityDependency, CapabilityEdgeError,
    CapabilityFieldMapping, CapabilityValueError, ContractValue,
    capability_edges::field_compatible,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

const MAX_PRODUCERS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityProducerMapping {
    pub producer: CapabilityDependency,
    pub fields: Vec<CapabilityFieldMapping>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityFanIn {
    pub consumer: CapabilityDependency,
    pub producers: Vec<CapabilityProducerMapping>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CapabilityFanInError {
    #[error("invalid contract: {0}")]
    Contract(#[from] CapabilityContractError),
    #[error("invalid or duplicate producer identity, or revision mismatch")]
    Identity,
    #[error("producer set does not match mapping")]
    ProducerSet,
    #[error("producer is not a declared consumer dependency")]
    Dependency,
    #[error("each input requires one explicit mapping from a distinct producer field")]
    Mapping,
    #[error("incompatible edge: {0}")]
    Compatibility(#[from] CapabilityEdgeError),
    #[error("producer output rejected: {0}")]
    Output(CapabilityValueError),
    #[error("assembled input rejected: {0}")]
    Input(CapabilityValueError),
}

fn matches(binding: &CapabilityDependency, c: &CapabilityContract) -> bool {
    binding.capability_id == c.capability_id && binding.revision == c.revision
}

impl CapabilityFanIn {
    /// Validate explicit mappings for a complete input record. Non-dataflow
    /// dependencies may exist; validate the entire dependency DAG separately.
    /// Producer declarations may be supplied in any order.
    pub fn validate(
        &self,
        consumer: &CapabilityContract,
        producers: &[&CapabilityContract],
    ) -> Result<(), CapabilityFanInError> {
        use CapabilityFanInError as E;
        consumer.validate()?;
        if !matches(&self.consumer, consumer) {
            return Err(E::Identity);
        }
        if !(2..=MAX_PRODUCERS).contains(&self.producers.len())
            || self.producers.len() != producers.len()
            || self.producers.len() > consumer.inputs.len()
        {
            return Err(E::ProducerSet);
        }
        let mut by_id = BTreeMap::new();
        for &producer in producers {
            producer.validate()?;
            if producer.capability_id == consumer.capability_id
                || by_id
                    .insert(producer.capability_id.as_str(), producer)
                    .is_some()
            {
                return Err(E::Identity);
            }
        }
        let mut used = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for group in &self.producers {
            let producer = by_id
                .get(group.producer.capability_id.as_str())
                .ok_or(E::ProducerSet)?;
            if !matches(&group.producer, producer) || !used.insert(producer.capability_id.as_str())
            {
                return Err(E::Identity);
            }
            if !consumer.dependencies.contains(&group.producer) {
                return Err(E::Dependency);
            }
            if group.fields.is_empty() || group.fields.len() > consumer.inputs.len() {
                return Err(E::Mapping);
            }
            let mut sources = BTreeSet::new();
            for mapping in &group.fields {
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
                if !sources.insert(source.name.as_str()) || !targets.insert(target.name.as_str()) {
                    return Err(E::Mapping);
                }
                field_compatible(source, target, &format!("input.{}", target.name))?;
            }
        }
        if targets.len() != consumer.inputs.len() || used.len() != by_id.len() {
            return Err(E::Mapping);
        }
        Ok(())
    }

    /// Validate every producer output including unused fields, assemble borrowed
    /// references, enforce the aggregate consumer budget, and only then clone.
    /// Each value is paired with its declaration; callers must authenticate the
    /// actual execution result separately. A failed transfer returns no input.
    pub fn assemble(
        &self,
        consumer: &CapabilityContract,
        outputs: &[(&CapabilityContract, &ContractValue)],
    ) -> Result<ContractValue, CapabilityFanInError> {
        use CapabilityFanInError as E;
        if outputs.len() > MAX_PRODUCERS {
            return Err(E::ProducerSet);
        }
        let declarations: Vec<_> = outputs.iter().map(|(c, _)| *c).collect();
        self.validate(consumer, &declarations)?;
        let mut by_id = BTreeMap::new();
        for &(producer, output) in outputs {
            producer.validate_output_value(output).map_err(E::Output)?;
            let ContractValue::Record(fields) = output else {
                return Err(E::Mapping);
            };
            by_id.insert(producer.capability_id.as_str(), fields);
        }
        let mut projected = BTreeMap::new();
        for group in &self.producers {
            let fields = by_id
                .get(group.producer.capability_id.as_str())
                .ok_or(E::ProducerSet)?;
            for mapping in &group.fields {
                let value = fields.get(&mapping.source).ok_or(E::Mapping)?;
                projected.insert(mapping.target.as_str(), value);
            }
        }
        consumer
            .validate_borrowed_input(&projected)
            .map_err(E::Input)?;
        Ok(ContractValue::Record(
            projected
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value.clone()))
                .collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CAPABILITY_CONTRACT_VERSION, ContractField, ContractType as T, NetworkRequirement,
        RuntimeRequirements, StorageRequirement, validate_capability_contracts,
    };
    use ContractValue as V;

    fn field(name: &str, data_type: T) -> ContractField {
        ContractField {
            name: name.into(),
            description: "fixture".into(),
            data_type,
            unit: None,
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
    fn identity(c: &CapabilityContract) -> CapabilityDependency {
        CapabilityDependency {
            capability_id: c.capability_id.clone(),
            revision: c.revision,
        }
    }
    fn mapping(c: &CapabilityContract, target: &str) -> CapabilityProducerMapping {
        CapabilityProducerMapping {
            producer: identity(c),
            fields: vec![CapabilityFieldMapping {
                source: "result".into(),
                target: target.into(),
            }],
        }
    }
    fn record(fields: Vec<(&str, V)>) -> V {
        V::Record(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
    fn fixture(
        ty: T,
    ) -> (
        CapabilityContract,
        CapabilityContract,
        CapabilityContract,
        CapabilityFanIn,
    ) {
        let a = contract("first", vec![], vec![field("result", ty.clone())]);
        let b = contract("second", vec![], vec![field("result", ty.clone())]);
        let mut c = contract(
            "join",
            vec![field("left", ty.clone()), field("right", ty)],
            vec![field("done", T::Boolean)],
        );
        c.dependencies = vec![identity(&a), identity(&b)];
        let f = CapabilityFanIn {
            consumer: identity(&c),
            producers: vec![mapping(&a, "left"), mapping(&b, "right")],
        };
        (a, b, c, f)
    }

    #[test]
    fn explicit_fanin_is_order_independent_and_lossless() {
        let (a, b, c, f) = fixture(T::Integer {
            minimum: i64::MIN,
            maximum: i64::MAX,
        });
        validate_capability_contracts(&[a.clone(), b.clone(), c.clone()]).unwrap();
        let x = record(vec![("result", V::Integer(i64::MIN))]);
        let y = record(vec![("result", V::Integer(i64::MAX))]);
        let expected = record(vec![
            ("left", V::Integer(i64::MIN)),
            ("right", V::Integer(i64::MAX)),
        ]);
        assert_eq!(f.assemble(&c, &[(&a, &x), (&b, &y)]).unwrap(), expected);
        assert_eq!(f.assemble(&c, &[(&b, &y), (&a, &x)]).unwrap(), expected);
        let json = serde_json::to_value(&f).unwrap();
        assert_eq!(serde_json::from_value::<CapabilityFanIn>(json).unwrap(), f);
    }
    #[test]
    fn rejects_missing_extra_duplicate_and_stale_producers() {
        let (a, mut b, c, f) = fixture(T::Text);
        assert_eq!(
            f.validate(&c, &[&a]),
            Err(CapabilityFanInError::ProducerSet)
        );
        assert_eq!(
            f.validate(&c, &[&a, &a]),
            Err(CapabilityFanInError::Identity)
        );
        b.revision += 1;
        assert_eq!(
            f.validate(&c, &[&a, &b]),
            Err(CapabilityFanInError::Identity)
        );
        b.revision -= 1;
        let other = contract("extra", vec![], vec![field("result", T::Text)]);
        assert_eq!(
            f.validate(&c, &[&a, &other]),
            Err(CapabilityFanInError::ProducerSet)
        );
        assert_eq!(
            f.validate(&c, &[&a, &b, &other]),
            Err(CapabilityFanInError::ProducerSet)
        );
    }
    #[test]
    fn conflicting_and_incomplete_mappings_fail() {
        let (a, b, c, mut f) = fixture(T::Text);
        f.producers[1].fields[0].target = "left".into();
        assert_eq!(
            f.validate(&c, &[&a, &b]),
            Err(CapabilityFanInError::Mapping)
        );
        f.producers[1].fields.clear();
        assert_eq!(
            f.validate(&c, &[&a, &b]),
            Err(CapabilityFanInError::Mapping)
        );
        f.producers[1] = f.producers[0].clone();
        assert_eq!(
            f.validate(&c, &[&a, &b]),
            Err(CapabilityFanInError::Identity)
        );
    }
    #[test]
    fn declaration_dependency_and_directional_types_are_checked() {
        let (a, b, mut c, f) = fixture(T::Integer {
            minimum: 0,
            maximum: 100,
        });
        c.inputs[0].data_type = T::Integer {
            minimum: 0,
            maximum: 99,
        };
        assert!(matches!(
            f.validate(&c, &[&a, &b]),
            Err(CapabilityFanInError::Compatibility(
                CapabilityEdgeError::Range(_)
            ))
        ));
        c.inputs[0].data_type = a.outputs[0].data_type.clone();
        c.inputs[0].unit = Some("m".into());
        assert!(matches!(
            f.validate(&c, &[&a, &b]),
            Err(CapabilityFanInError::Compatibility(
                CapabilityEdgeError::Unit(_)
            ))
        ));
        c.inputs[0].unit = None;
        c.dependencies.pop();
        assert_eq!(
            f.validate(&c, &[&a, &b]),
            Err(CapabilityFanInError::Dependency)
        );
    }
    #[test]
    fn validates_unused_fields_and_aggregate_payload_before_projection() {
        let (mut a, b, c, f) = fixture(T::Bytes);
        a.outputs.push(field("unused", T::Boolean));
        let x = record(vec![
            ("result", V::Bytes(vec![0; 600_000])),
            ("unused", V::Boolean(true)),
        ]);
        let y = record(vec![("result", V::Bytes(vec![0; 600_000]))]);
        a.validate_output_value(&x).unwrap();
        b.validate_output_value(&y).unwrap();
        assert_eq!(
            f.assemble(&c, &[(&a, &x), (&b, &y)]),
            Err(CapabilityFanInError::Input(CapabilityValueError::Limit))
        );
        let bad = record(vec![
            ("result", V::Bytes(vec![])),
            ("unused", V::Text("private".into())),
        ]);
        assert!(matches!(
            f.assemble(&c, &[(&a, &bad), (&b, &y)]),
            Err(CapabilityFanInError::Output(CapabilityValueError::Type(_)))
        ));
    }
    #[test]
    fn aggregate_node_budget_and_unknown_fields_are_checked() {
        let (a, b, c, f) = fixture(T::List {
            item: Box::new(T::Text),
        });
        let x = record(vec![(
            "result",
            V::List(vec![V::Text(String::new()); 9000]),
        )]);
        a.validate_output_value(&x).unwrap();
        b.validate_output_value(&x).unwrap();
        assert_eq!(
            f.assemble(&c, &[(&a, &x), (&b, &x)]),
            Err(CapabilityFanInError::Input(CapabilityValueError::Limit))
        );
        let mut json = serde_json::to_value(&f).unwrap();
        json["execution_authorized"] = serde_json::json!(true);
        assert!(serde_json::from_value::<CapabilityFanIn>(json).is_err());
    }
}
