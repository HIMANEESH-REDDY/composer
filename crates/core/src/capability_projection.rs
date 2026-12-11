//! Explicit, bounded output-value transforms. No semantic inference, source
//! approval, invocation, permission grant, or behavioral acceptance.
use crate::{
    CapabilityContract, CapabilityContractError, CapabilityDependency, CapabilityEdgeError,
    CapabilityValueError, ContractType, ContractValue, capability_edges::field_compatible,
    capability_values::MAX_VALUE_NODES,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutputTransform {
    ListLength { max_items: usize },
    ListNonempty { max_items: usize },
    RecordField { field: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityOutputProjection {
    pub source: CapabilityDependency,
    pub destination: CapabilityDependency,
    pub source_field: String,
    pub destination_field: String,
    pub transform: OutputTransform,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CapabilityProjectionError {
    #[error("invalid contract: {0}")]
    Contract(#[from] CapabilityContractError),
    #[error("projection identity or revision mismatch")]
    Identity,
    #[error("destination does not declare the source dependency")]
    Dependency,
    #[error("projection must preserve the declared input interface and cover one scalar output")]
    Mapping,
    #[error("unsupported projection type or unit")]
    Type,
    #[error("incompatible field: {0}")]
    Compatibility(#[from] CapabilityEdgeError),
    #[error("invalid or exceeded collection limit")]
    Limit,
    #[error("source output rejected: {0}")]
    Source(CapabilityValueError),
    #[error("projected output rejected: {0}")]
    Destination(CapabilityValueError),
}

impl CapabilityOutputProjection {
    /// Validate the explicitly selected transform. The destination describes
    /// the projected output, not an executable wrapper or an approved source.
    pub fn validate(
        &self,
        source: &CapabilityContract,
        destination: &CapabilityContract,
    ) -> Result<(), CapabilityProjectionError> {
        use CapabilityProjectionError as E;
        use ContractType as T;
        source.validate()?;
        destination.validate()?;
        let matches = |id: &CapabilityDependency, c: &CapabilityContract| {
            id.capability_id == c.capability_id && id.revision == c.revision
        };
        if !matches(&self.source, source)
            || !matches(&self.destination, destination)
            || source.capability_id == destination.capability_id
        {
            return Err(E::Identity);
        }
        if !destination.dependencies.contains(&self.source) {
            return Err(E::Dependency);
        }
        if source.inputs != destination.inputs || destination.outputs.len() != 1 {
            return Err(E::Mapping);
        }
        let src = source
            .outputs
            .iter()
            .find(|f| f.name == self.source_field)
            .ok_or(E::Mapping)?;
        let dst = &destination.outputs[0];
        if dst.name != self.destination_field {
            return Err(E::Mapping);
        }
        match &self.transform {
            OutputTransform::ListLength { max_items }
            | OutputTransform::ListNonempty { max_items } => {
                if !(1..=MAX_VALUE_NODES).contains(max_items) {
                    return Err(E::Limit);
                }
                if !matches!(src.data_type, T::List { .. })
                    || src.unit.is_some()
                    || dst.unit.is_some()
                {
                    return Err(E::Type);
                }
                match (&self.transform, &dst.data_type) {
                    (OutputTransform::ListLength { .. }, T::Integer { minimum, maximum })
                        if *minimum <= 0 && *maximum >= *max_items as i64 =>
                    {
                        Ok(())
                    }
                    (OutputTransform::ListNonempty { .. }, T::Boolean) => Ok(()),
                    _ => Err(E::Type),
                }
            }
            OutputTransform::RecordField { field } => {
                let T::Record { fields } = &src.data_type else {
                    return Err(E::Type);
                };
                if src.unit.is_some() {
                    return Err(E::Type);
                }
                let member = fields.iter().find(|f| &f.name == field).ok_or(E::Mapping)?;
                if !matches!(
                    member.data_type,
                    T::Text | T::Boolean | T::Bytes | T::Integer { .. } | T::Float64
                ) || !matches!(
                    dst.data_type,
                    T::Text | T::Boolean | T::Bytes | T::Integer { .. } | T::Float64
                ) {
                    return Err(E::Type);
                }
                field_compatible(member, dst, "projection.output")?;
                Ok(())
            }
        }
    }

    /// Validate the complete decoded upstream record before any projection,
    /// including fields that will be discarded. Never call an upstream function.
    pub fn project(
        &self,
        source: &CapabilityContract,
        destination: &CapabilityContract,
        output: &ContractValue,
    ) -> Result<ContractValue, CapabilityProjectionError> {
        use CapabilityProjectionError as E;
        use ContractValue as V;
        self.validate(source, destination)?;
        source.validate_output_value(output).map_err(E::Source)?;
        let V::Record(values) = output else {
            return Err(E::Mapping);
        };
        let value = values.get(&self.source_field).ok_or(E::Mapping)?;
        let projected = match (&self.transform, value) {
            (OutputTransform::ListLength { max_items }, V::List(items)) => {
                if items.len() > *max_items {
                    return Err(E::Limit);
                }
                V::Integer(i64::try_from(items.len()).map_err(|_| E::Limit)?)
            }
            (OutputTransform::ListNonempty { max_items }, V::List(items)) => {
                if items.len() > *max_items {
                    return Err(E::Limit);
                }
                V::Boolean(!items.is_empty())
            }
            (OutputTransform::RecordField { field }, V::Record(fields)) => {
                fields.get(field).ok_or(E::Mapping)?.clone()
            }
            _ => return Err(E::Type),
        };
        let result = V::Record(BTreeMap::from([(
            self.destination_field.clone(),
            projected,
        )]));
        destination
            .validate_output_value(&result)
            .map_err(E::Destination)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CAPABILITY_CONTRACT_VERSION, ContractField, NetworkRequirement, RuntimeRequirements,
        StorageRequirement,
    };
    use CapabilityProjectionError as E;
    use ContractType as T;
    use ContractValue as V;

    fn field(name: &str, data_type: T) -> ContractField {
        ContractField {
            name: name.into(),
            description: "owned fixture".into(),
            data_type,
            unit: None,
        }
    }
    fn id(c: &CapabilityContract) -> CapabilityDependency {
        CapabilityDependency {
            capability_id: c.capability_id.clone(),
            revision: c.revision,
        }
    }
    fn fixture(
        input: T,
        output: T,
        transform: OutputTransform,
    ) -> (
        CapabilityContract,
        CapabilityContract,
        CapabilityOutputProjection,
    ) {
        let src = CapabilityContract {
            schema_version: CAPABILITY_CONTRACT_VERSION,
            capability_id: "source".into(),
            revision: 1,
            description: "owned fixture".into(),
            inputs: vec![field("text", T::Text)],
            outputs: vec![field("items", input)],
            dependencies: vec![],
            runtime: RuntimeRequirements {
                network: NetworkRequirement::None,
                storage: StorageRequirement::None,
                minimum_memory_bytes: None,
                maximum_duration_ms: None,
            },
        };
        let mut dst = src.clone();
        dst.capability_id = "projection".into();
        dst.outputs = vec![field("result", output)];
        dst.dependencies = vec![id(&src)];
        let p = CapabilityOutputProjection {
            source: id(&src),
            destination: id(&dst),
            source_field: "items".into(),
            destination_field: "result".into(),
            transform,
        };
        (src, dst, p)
    }
    fn record(name: &str, v: V) -> V {
        V::Record(BTreeMap::from([(name.into(), v)]))
    }
    fn list() -> T {
        T::List {
            item: Box::new(T::Text),
        }
    }
    fn count() -> T {
        T::Integer {
            minimum: 0,
            maximum: 4,
        }
    }

    #[test]
    fn collection_length_counts_elements_not_text_bytes() {
        let (s, d, p) = fixture(
            list(),
            count(),
            OutputTransform::ListLength { max_items: 4 },
        );
        for (items, expected) in [
            (vec![], 0),
            (vec![V::Text("e\u{301}".into()), V::Text("hello".into())], 2),
            (vec![V::Text("x".into()); 4], 4),
        ] {
            assert_eq!(
                p.project(&s, &d, &record("items", V::List(items))).unwrap(),
                record("result", V::Integer(expected))
            );
        }
    }
    #[test]
    fn nonempty_distinguishes_empty_and_nonempty_collection() {
        let (s, d, p) = fixture(
            list(),
            T::Boolean,
            OutputTransform::ListNonempty { max_items: 4 },
        );
        assert_eq!(
            p.project(&s, &d, &record("items", V::List(vec![])))
                .unwrap(),
            record("result", V::Boolean(false))
        );
        assert_eq!(
            p.project(&s, &d, &record("items", V::List(vec![V::Text("".into())])))
                .unwrap(),
            record("result", V::Boolean(true))
        );
    }
    #[test]
    fn limits_and_complete_source_validation_are_fail_closed() {
        let (mut s, d, p) = fixture(
            list(),
            count(),
            OutputTransform::ListLength { max_items: 4 },
        );
        assert_eq!(
            p.project(
                &s,
                &d,
                &record("items", V::List(vec![V::Text("x".into()); 5]))
            ),
            Err(E::Limit)
        );
        assert!(matches!(
            p.project(&s, &d, &record("items", V::List(vec![V::Integer(1)]))),
            Err(E::Source(_))
        ));
        assert!(matches!(
            p.project(
                &s,
                &d,
                &record("items", V::List(vec![V::Text("x".repeat(1024 * 1024 + 1))]))
            ),
            Err(E::Source(CapabilityValueError::Limit))
        ));
        s.outputs.push(field("extra", T::Boolean));
        assert!(matches!(
            p.project(&s, &d, &record("items", V::List(vec![]))),
            Err(E::Source(_))
        ));
    }
    #[test]
    fn rejects_wrong_types_ranges_units_and_limits() {
        let (s, mut d, mut p) = fixture(
            list(),
            count(),
            OutputTransform::ListLength { max_items: 4 },
        );
        d.outputs[0].data_type = T::Integer {
            minimum: 1,
            maximum: 4,
        };
        assert_eq!(p.validate(&s, &d), Err(E::Type));
        d.outputs[0].data_type = T::Integer {
            minimum: 0,
            maximum: 3,
        };
        assert_eq!(p.validate(&s, &d), Err(E::Type));
        d.outputs[0].data_type = count();
        d.outputs[0].unit = Some("bytes".into());
        assert_eq!(p.validate(&s, &d), Err(E::Type));
        d.outputs[0].unit = None;
        for limit in [0, MAX_VALUE_NODES + 1] {
            p.transform = OutputTransform::ListLength { max_items: limit };
            assert_eq!(p.validate(&s, &d), Err(E::Limit));
        }
        p.transform = OutputTransform::ListNonempty { max_items: 4 };
        assert_eq!(p.validate(&s, &d), Err(E::Type));
    }
    #[test]
    fn record_field_is_explicit_and_preserves_type_and_units() {
        let (s, mut d, p) = fixture(
            T::Record {
                fields: vec![field("name", T::Text), field("ok", T::Boolean)],
            },
            T::Text,
            OutputTransform::RecordField {
                field: "name".into(),
            },
        );
        let actual = record(
            "items",
            V::Record(BTreeMap::from([
                ("name".into(), V::Text("sample".into())),
                ("ok".into(), V::Boolean(true)),
            ])),
        );
        assert_eq!(
            p.project(&s, &d, &actual).unwrap(),
            record("result", V::Text("sample".into()))
        );
        assert!(matches!(
            p.project(
                &s,
                &d,
                &record("items", record("name", V::Text("sample".into())))
            ),
            Err(E::Source(_))
        ));
        d.outputs[0].unit = Some("meters".into());
        assert!(matches!(p.validate(&s, &d), Err(E::Compatibility(_))));
    }
    #[test]
    fn rechecks_revision_dependency_and_complete_interface() {
        let (s, mut d, p) = fixture(
            list(),
            count(),
            OutputTransform::ListLength { max_items: 4 },
        );
        d.revision = 2;
        assert_eq!(p.validate(&s, &d), Err(E::Identity));
        d.revision = 1;
        d.dependencies.clear();
        assert_eq!(p.validate(&s, &d), Err(E::Dependency));
        d.dependencies.push(id(&s));
        d.inputs.clear();
        assert_eq!(p.validate(&s, &d), Err(E::Mapping));
    }
    #[test]
    fn only_enumerated_operations_and_fields_deserialize() {
        assert!(
            serde_json::from_str::<OutputTransform>(r#"{"operation":"execute","code":"anything"}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<OutputTransform>(
                r#"{"operation":"list_length","max_items":4,"code":"anything"}"#
            )
            .is_err()
        );
        let op = OutputTransform::ListLength { max_items: 4 };
        assert_eq!(
            serde_json::from_str::<OutputTransform>(&serde_json::to_string(&op).unwrap()).unwrap(),
            op
        );
    }
}
