use crate::CompositionModel;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) const SYSTEM: &str = "Draft behavioral input/output examples for the user's requirement and exact typed signature. Return only JSON with cases (each has inputs, expected, rationale) and uncertainties (strings). All inputs and expected are strings representing literal values of the specified types. Provide 3 to 8 distinct examples when the requirement is unambiguous. At most 12 cases. Include normal and boundary cases that distinguish plausible implementations. If there are no uncertainties, return an empty array, never an empty string inside the array. At most 8 nonempty uncertainties. Use strings for every literal, including numeric and boolean values. Do not guess ambiguous behavior; list uncertainty. Do not emit Rust code, API names, commands, or approval. These are model-proposed examples, not independent verification.";

pub(crate) fn schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["cases","uncertainties"],
    "properties":{
        "cases":{"type":"array","maxItems":12,"items":{"type":"object","additionalProperties":false,
            "required":["inputs","expected","rationale"],"properties":{
                "inputs":{"type":"array","maxItems":4,"items":{"type":"string"}},
                "expected":{"type":"string"},"rationale":{"type":"string"}}}},
        "uncertainties":{"type":"array","maxItems":8,"items":{"type":"string"}}
    }})
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftExample {
    pub inputs: Vec<String>,
    pub expected: String,
    pub rationale: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    cases: Vec<DraftExample>,
    uncertainties: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct BehavioralContractDraft {
    pub requirement: String,
    pub signature: String,
    pub cases: Vec<DraftExample>,
    pub uncertainties: Vec<String>,
    pub rust_test_draft: Option<String>,
    pub assurance: &'static str,
    pub execution_authorized: bool,
    pub independently_verified: bool,
}
pub(crate) fn clean(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}
pub(crate) fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && ![
            "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn",
            "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
            "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
            "unsafe", "use", "where", "while", "async", "await", "dyn", "try", "gen",
        ]
        .contains(&s)
}
fn supported(t: &str, result: bool) -> bool {
    matches!(
        t,
        "bool"
            | "char"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "isize"
            | "String"
            | "Vec<i64>"
    ) || (!result && t == "&str")
}
pub(crate) fn parse_signature(s: &str) -> Result<(&str, Vec<&str>, &str), String> {
    if !clean(s, 200) {
        return Err("invalid signature".into());
    }
    let (head, result) = s
        .rsplit_once("->")
        .ok_or("expected alias(type,...)->type")?;
    let (name, args) = head.split_once('(').ok_or("invalid signature")?;
    let args = args.strip_suffix(')').ok_or("invalid signature")?;
    let params = if args.trim().is_empty() {
        vec![]
    } else {
        args.split(',').map(str::trim).collect()
    };
    let result = result.trim();
    if !identifier(name)
        || params.len() > 4
        || !supported(result, true)
        || params.iter().any(|t| !supported(t, false))
    {
        return Err("unsupported contract signature".into());
    }
    Ok((name, params, result))
}
pub(crate) fn literal(value: &str, ty: &str) -> Result<String, String> {
    if value.len() > 256 {
        return Err("literal exceeds bound".into());
    }
    let invalid = || format!("invalid literal for {ty}");
    macro_rules! number {
        ($t:ty, $suffix:expr) => {{
            let n: $t = value.parse().map_err(|_| invalid())?;
            format!("{n}{}", $suffix)
        }};
    }
    Ok(match ty {
        "bool" => match value {
            "true" | "false" => value.into(),
            _ => return Err(invalid()),
        },
        "char" => {
            let mut chars = value.chars();
            let ch = chars.next().ok_or_else(invalid)?;
            if chars.next().is_some() {
                return Err(invalid());
            }
            format!("{ch:?}")
        }
        "&str" => format!("{value:?}"),
        "String" => format!("String::from({value:?})"),
        "Vec<i64>" => {
            let values: Vec<i64> = serde_json::from_str(value).map_err(|_| invalid())?;
            if values.len() > 32 {
                return Err(invalid());
            }
            format!(
                "vec![{}]",
                values
                    .iter()
                    .map(|v| format!("{v}i64"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        "u8" => number!(u8, "u8"),
        "u16" => number!(u16, "u16"),
        "u32" => number!(u32, "u32"),
        "u64" => number!(u64, "u64"),
        "usize" => number!(u32, "usize"),
        "i8" => number!(i8, "i8"),
        "i16" => number!(i16, "i16"),
        "i32" => number!(i32, "i32"),
        "i64" => number!(i64, "i64"),
        "isize" => number!(i32, "isize"),
        _ => return Err(invalid()),
    })
}
pub fn draft_behavioral_contract(
    model: &dyn CompositionModel,
    requirement: &str,
    signature: &str,
    crate_name: &str,
) -> Result<BehavioralContractDraft, String> {
    if !clean(requirement, 4096) || !identifier(crate_name) {
        return Err("invalid requirement or target crate name".into());
    }
    let (name, params, result) = parse_signature(signature)?;
    let mut feedback = None;
    for _ in 0..3 {
        let input =
            json!({"requirement":requirement,"signature":signature,"validation_feedback":feedback});
        let raw = model.complete(SYSTEM, &input)?;
        match validate_draft(
            &raw,
            requirement,
            signature,
            crate_name,
            name,
            &params,
            result,
        ) {
            Ok(draft) => return Ok(draft),
            Err(error) => feedback = Some(error),
        }
    }
    Err(format!(
        "model contract proposal rejected after three attempts: {}",
        feedback.unwrap_or_default()
    ))
}

fn validate_draft(
    raw: &str,
    requirement: &str,
    signature: &str,
    crate_name: &str,
    name: &str,
    params: &[&str],
    result: &str,
) -> Result<BehavioralContractDraft, String> {
    if raw.len() > 32768 {
        return Err("contract proposal exceeds size bound".into());
    }
    let proposal: Proposal =
        serde_json::from_str(raw).map_err(|_| "invalid contract proposal schema")?;
    if proposal.cases.len() > 12
        || proposal.uncertainties.len() > 8
        || proposal.uncertainties.iter().any(|u| !clean(u, 512))
    {
        return Err("maximum 12 cases and 8 nonempty uncertainties of at most 512 bytes; use [] for no uncertainty".into());
    }
    let mut seen = BTreeSet::new();
    let mut body = String::new();
    for case in &proposal.cases {
        if case.inputs.len() != params.len() || !clean(&case.rationale, 512) {
            return Err("invalid case arity or rationale".into());
        }
        let args = case
            .inputs
            .iter()
            .zip(params)
            .map(|(v, t)| literal(v, t))
            .collect::<Result<Vec<_>, _>>()?;
        let expected = literal(&case.expected, result)?;
        if !seen.insert(args.clone()) {
            return Err("duplicate or contradictory inputs".into());
        }
        body.push_str(&format!(
            "    assert_eq!({name}({}), {expected});\n",
            args.join(", ")
        ));
    }
    // An under-specified requirement is explicitly non-executable, even as a draft.
    let rust_test_draft = if proposal.uncertainties.is_empty() && proposal.cases.len() >= 3 {
        Some(format!(
            "// MODEL-GENERATED DRAFT: independent review required.\nuse {crate_name}::{name};\n#[test]\nfn proposed_behavior() {{\n{body}}}\n"
        ))
    } else {
        None
    };
    Ok(BehavioralContractDraft {
        requirement: requirement.into(),
        signature: signature.into(),
        cases: proposal.cases,
        uncertainties: proposal.uncertainties,
        rust_test_draft,
        assurance: "model_proposed_not_independent",
        execution_authorized: false,
        independently_verified: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Model(&'static str);
    impl CompositionModel for Model {
        fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
            assert_eq!(system, SYSTEM);
            assert!(input.get("requirement").is_some());
            Ok(self.0.into())
        }
    }
    #[test]
    fn renders_only_typed_examples_and_keeps_review_boundary() {
        let draft=draft_behavioral_contract(&Model(r#"{"cases":[{"inputs":["2"],"expected":"4","rationale":"normal"},{"inputs":["0"],"expected":"0","rationale":"zero"},{"inputs":["3"],"expected":"6","rationale":"normal"}],"uncertainties":[]}"#),"double input","ported(u32)->u32","target").unwrap();
        assert!(
            draft
                .rust_test_draft
                .unwrap()
                .contains("assert_eq!(ported(2u32), 4u32)")
        );
        assert!(!draft.execution_authorized && !draft.independently_verified);
    }
    #[test]
    fn uncertain_requirement_has_no_rust_draft() {
        let draft = draft_behavioral_contract(
            &Model(r#"{"cases":[],"uncertainties":["Which rounding policy?"]}"#),
            "round a value",
            "ported(i32)->i32",
            "target",
        )
        .unwrap();
        assert!(draft.rust_test_draft.is_none());
    }
    #[test]
    fn rejects_code_and_duplicate_or_wrong_typed_examples() {
        for raw in [
            r#"{"cases":[{"inputs":["2); panic!()"],"expected":"4","rationale":"bad"}],"uncertainties":[]}"#,
            r#"{"cases":[{"inputs":["2"],"expected":"4","rationale":"a"},{"inputs":["02"],"expected":"5","rationale":"b"}],"uncertainties":[]}"#,
            r#"{"cases":[{"inputs":["2"],"expected":"4294967296","rationale":"overflow"}],"uncertainties":[]}"#,
            r#"{"cases":[],"uncertainties":[],"approved":true}"#,
        ] {
            assert!(
                draft_behavioral_contract(
                    &Model(raw),
                    "double input",
                    "ported(u32)->u32",
                    "target"
                )
                .is_err()
            );
        }
        assert!(parse_signature("ported(u32)->u32; panic!()").is_err());
    }
    #[test]
    fn malformed_proposal_retries_with_validation_feedback() {
        use std::cell::Cell;
        struct Retry(Cell<usize>);
        impl CompositionModel for Retry {
            fn complete(&self, _: &str, input: &Value) -> Result<String, String> {
                let n = self.0.get();
                self.0.set(n + 1);
                if n == 0 {
                    return Ok("not json".into());
                }
                assert_eq!(
                    input["validation_feedback"],
                    "invalid contract proposal schema"
                );
                Ok(r#"{"cases":[],"uncertainties":["Missing rounding rule"]}"#.into())
            }
        }
        let model = Retry(Cell::new(0));
        let draft =
            draft_behavioral_contract(&model, "round a value", "ported(i32)->i32", "target")
                .unwrap();
        assert_eq!(model.0.get(), 2);
        assert!(draft.rust_test_draft.is_none());
    }
    #[test]
    fn strings_are_escaped_as_literals() {
        assert_eq!(
            literal("x\"; panic!(); //", "&str").unwrap(),
            r#""x\"; panic!(); //""#
        );
        assert!(literal("ab", "char").is_err());
        assert_eq!(literal("(", "char").unwrap(), "'('");
    }
}
