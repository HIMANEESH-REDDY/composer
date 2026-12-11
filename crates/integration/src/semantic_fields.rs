//! Conservative semantic mapping using declared stable meaning identifiers.
use crate::{ApiScalar, JsonAdapterField, compile_json_adapter};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticField {
    pub name: String,
    pub meaning: String,
    pub kind: ApiScalar,
}

fn index(fields: &[SemanticField]) -> Result<BTreeMap<&str, &SemanticField>, String> {
    if !(1..=32).contains(&fields.len()) {
        return Err("invalid field count".into());
    }
    let mut result = BTreeMap::new();
    let mut names = BTreeSet::new();
    for f in fields {
        if f.meaning.is_empty()
            || f.meaning.len() > 96
            || !f
                .meaning
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
            || !names.insert(f.name.as_str())
            || result.insert(f.meaning.as_str(), f).is_some()
        {
            return Err("invalid or ambiguous semantic identity".into());
        }
    }
    Ok(result)
}

/// No type-only guessing or lossy coercion. Meaning IDs must be independently
/// declared in reviewed contracts; this cannot infer meanings from prose.
pub fn derive_semantic_mapping(
    source: &[SemanticField],
    target: &[SemanticField],
) -> Result<Vec<JsonAdapterField>, String> {
    let a = index(source)?;
    let b = index(target)?;
    if a.keys().ne(b.keys()) {
        return Err("unmatched semantic fields".into());
    }
    let mut mapping = Vec::new();
    for (meaning, from) in a {
        let to = b[meaning];
        if std::mem::discriminant(&from.kind) != std::mem::discriminant(&to.kind) {
            return Err("incompatible semantic field types".into());
        }
        mapping.push(JsonAdapterField {
            source: from.name.clone(),
            target: to.name.clone(),
            kind: from.kind,
        });
    }
    compile_json_adapter(&mapping)?;
    Ok(mapping)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn semantic_mapping_matches_meaning_not_position_or_type() {
        let source = vec![
            SemanticField {
                name: "price".into(),
                meaning: "order.price_cents".into(),
                kind: ApiScalar::Integer,
            },
            SemanticField {
                name: "quantity".into(),
                meaning: "order.quantity".into(),
                kind: ApiScalar::Integer,
            },
        ];
        let mut target = vec![
            SemanticField {
                name: "count".into(),
                meaning: "order.quantity".into(),
                kind: ApiScalar::Integer,
            },
            SemanticField {
                name: "cost".into(),
                meaning: "order.price_cents".into(),
                kind: ApiScalar::Integer,
            },
        ];
        let mapping = derive_semantic_mapping(&source, &target).unwrap();
        assert_eq!(
            (&mapping[0].source, &mapping[0].target),
            (&"price".to_string(), &"cost".to_string())
        );
        assert_eq!(mapping[1].target, "count");
        target[0].kind = ApiScalar::Boolean;
        assert!(derive_semantic_mapping(&source, &target).is_err());
        target[0].meaning = target[1].meaning.clone();
        assert!(derive_semantic_mapping(&source, &target).is_err());
    }
}
