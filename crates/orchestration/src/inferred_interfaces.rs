//! Advisory stateless component interfaces inferred from one application request.
use crate::{
    CompositionModel,
    contract_draft::{clean, identifier},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) const INPUT_TYPES: &[&str] = &[
    "bool", "char", "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32",
    "f64", "String", "&str", "&[u8]",
];
pub(crate) const OUTPUT_TYPES: &[&str] = &[
    "bool", "char", "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32",
    "f64", "String",
];
pub(crate) const SYSTEM: &str = "Infer 2 to 5 independent reusable stateless Rust functions needed by the application requirement. Return JSON with components (each name, purpose, inputs, output) and uncertainties. Use exact function names stated in the request, otherwise descriptive snake_case names. Each inputs array contains only Rust type strings, in argument order. Use borrowed &str for read-only text, &[u8] for bytes, exact requested numeric widths. Output is one owned scalar type. Use only supplied allowed input and output types. Purpose describes required behavior, not an implementation. Do not supply upstream packages, code, tests, paths, permissions or invented expected values. When the requirement specifies the functions, arguments, and return types clearly, uncertainties MUST be an empty array []. Only report a specific missing fact that prevents selecting a supported interface. Do not list ordinary type choices as uncertainties. For unsupported or uncertain requirements return nonempty uncertainties.";
pub(crate) fn schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["components","uncertainties"],"properties":{
        "components":{"type":"array","maxItems":5,"items":{"type":"object","additionalProperties":false,"required":["name","purpose","inputs","output"],"properties":{
            "name":{"type":"string","maxLength":64},"purpose":{"type":"string","maxLength":512},
            "inputs":{"type":"array","minItems":1,"maxItems":4,"items":{"enum":INPUT_TYPES}},
            "output":{"enum":OUTPUT_TYPES}}}},
        "uncertainties":{"type":"array","maxItems":8,"items":{"type":"string"}}}})
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentInterface {
    pub name: String,
    pub purpose: String,
    pub inputs: Vec<String>,
    pub output: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    components: Vec<ComponentInterface>,
    uncertainties: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct InterfaceDraft {
    pub components: Vec<ComponentInterface>,
    pub signatures: Vec<String>,
    pub execution_authorized: bool,
    pub independently_verified: bool,
}
// Enforce explicit, narrow natural-language input declarations. Do not
// interpret vague text descriptions as Rust types or invent missing arguments.
// Only use a clause anchored to an exact proposed name in the original request.
fn explicit_inputs(clause: &str) -> Option<Vec<String>> {
    let lower = clause.to_ascii_lowercase();
    let text = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut hints = Vec::new();
    for (phrase, count) in [("one", 1), ("two", 2), ("three", 3), ("four", 4)] {
        for qualifier in ["borrowed utf-8", "read-only utf-8", "borrowed", "read-only"] {
            for noun in [
                "string",
                "strings",
                "text string",
                "text strings",
                "title",
                "titles",
                "label",
                "labels",
            ] {
                let pattern = format!("{phrase} {qualifier} {noun}");
                if text.contains(&pattern) {
                    hints.push(vec!["&str".to_owned(); count]);
                }
            }
        }
    }
    if text.contains("a read-only byte slice") || text.contains("a borrowed byte slice") {
        hints.push(vec!["&[u8]".into()]);
    }
    if text.contains("a unicode character") || text.contains("a single unicode character") {
        hints.push(vec!["char".into()]);
    }
    hints.sort();
    hints.dedup();
    if hints.len() == 1 { hints.pop() } else { None }
}
fn name_position(requirement: &str, name: &str) -> Option<usize> {
    let matches = requirement
        .match_indices(name)
        .filter(|(i, _)| {
            let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
            (*i == 0 || !ident(requirement.as_bytes()[*i - 1]))
                && (*i + name.len() == requirement.len()
                    || !ident(requirement.as_bytes()[*i + name.len()]))
        })
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    if matches.len() == 1 {
        Some(matches[0])
    } else {
        None
    }
}
fn enforce_explicit_inputs(requirement: &str, components: &mut [ComponentInterface]) {
    let mut positions = components
        .iter()
        .enumerate()
        .filter_map(|(i, c)| name_position(requirement, &c.name).map(|pos| (pos, i)))
        .collect::<Vec<_>>();
    // Do not borrow a neighboring clause when any boundary is unanchored.
    if positions.len() != components.len() {
        return;
    }
    positions.sort_unstable();
    for (k, &(pos, i)) in positions.iter().enumerate() {
        let end = positions
            .get(k + 1)
            .map(|p| p.0)
            .unwrap_or(requirement.len());
        if let Some(inputs) = explicit_inputs(&requirement[pos + components[i].name.len()..end]) {
            components[i].inputs = inputs;
        }
    }
}

pub fn infer_component_interfaces(
    model: &dyn CompositionModel,
    requirement: &str,
) -> Result<InterfaceDraft, String> {
    if !clean(requirement, 4096) {
        return Err("invalid application requirement".into());
    }
    crate::assisted::retry_json::<Proposal, _>(
        model,
        SYSTEM,
        json!({"requirement":requirement,"allowed_input_types":INPUT_TYPES,"allowed_output_types":OUTPUT_TYPES}),
        |mut p| {
            if !p.uncertainties.is_empty() {
                return Err(format!(
                    "unresolved interface uncertainties: {}",
                    p.uncertainties
                        .iter()
                        .take(8)
                        .map(|v| v.chars().take(160).collect::<String>())
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
            if !(2..=5).contains(&p.components.len()) {
                return Err("expected two to five independent components".into());
            }
            enforce_explicit_inputs(requirement, &mut p.components);
            let mut names = BTreeSet::new();
            let mut signatures = Vec::new();
            for c in &p.components {
                if !identifier(&c.name)
                    || !names.insert(c.name.to_ascii_lowercase())
                    || !clean(&c.purpose, 512)
                    || !(1..=4).contains(&c.inputs.len())
                    || c.inputs.iter().any(|t| !INPUT_TYPES.contains(&t.as_str()))
                    || !OUTPUT_TYPES.contains(&c.output.as_str())
                {
                    return Err("invalid, duplicate or unsupported component interface".into());
                }
                signatures.push(format!("{}({})->{}", c.name, c.inputs.join(","), c.output));
            }
            Ok(InterfaceDraft {
                components: p.components,
                signatures,
                execution_authorized: false,
                independently_verified: false,
            })
        },
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Model(&'static str);
    impl CompositionModel for Model {
        fn complete(&self, _: &str, _: &Value) -> Result<String, String> {
            Ok(self.0.into())
        }
    }
    #[test]
    fn explicit_input_constraints_follow_named_clauses() {
        let mut components = vec![
            ComponentInterface {
                name: "compare_labels".into(),
                purpose: "compare".into(),
                inputs: vec!["String".into()],
                output: "f64".into(),
            },
            ComponentInterface {
                name: "classify".into(),
                purpose: "classify".into(),
                inputs: vec!["&str".into()],
                output: "bool".into(),
            },
        ];
        enforce_explicit_inputs(
            "Expose compare_labels taking two borrowed UTF-8 labels. Expose classify taking a Unicode character.",
            &mut components,
        );
        assert_eq!(components[0].inputs, ["&str", "&str"]);
        assert_eq!(components[1].inputs, ["char"]);
        assert_eq!(
            explicit_inputs("a borrowed byte slice"),
            Some(vec!["&[u8]".into()])
        );
        assert_eq!(explicit_inputs("process text"), None);
        assert_eq!(
            explicit_inputs("two borrowed strings and a Unicode character"),
            None
        );
        assert_eq!(
            name_position("compare_labels2 compare_labels", "compare_labels"),
            Some(16)
        );
    }
    #[test]
    fn inferred_interfaces_are_bounded_advisory_and_typed() {
        let good = r#"{"components":[{"name":"similarity","purpose":"Compare text","inputs":["&str","&str"],"output":"f64"},{"name":"checksum","purpose":"Checksum bytes","inputs":["&[u8]"],"output":"u32"}],"uncertainties":[]}"#;
        let draft =
            infer_component_interfaces(&Model(good), "Build document integrity tooling").unwrap();
        assert_eq!(
            draft.signatures,
            ["similarity(&str,&str)->f64", "checksum(&[u8])->u32"]
        );
        assert!(!draft.execution_authorized && !draft.independently_verified);
        for bad in [
            good.replace("u32", "*mut u32"),
            good.replace("checksum", "similarity"),
            good.replace("uncertainties\":[]", "uncertainties\":[\"unknown\"]"),
        ] {
            assert!(
                infer_component_interfaces(
                    &Model(Box::leak(bad.into_boxed_str())),
                    "Build tooling"
                )
                .is_err()
            );
        }
    }
}
