//! Deterministic, bounded reference contracts. No executable model text,
//! upstream implementation, candidate identity, or model-produced oracle.
use crate::contract_draft::{DraftExample, clean, identifier, literal, parse_signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    requirement: String,
    signature: String,
    target_crate: String,
    expression: Expr,
    #[serde(default)]
    probes: Vec<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Expr {
    Input {
        index: usize,
    },
    Integer {
        value: i64,
    },
    Boolean {
        value: bool,
    },
    Text {
        value: String,
    },
    List {
        values: Vec<i64>,
    },
    Unary {
        op: Unary,
        value: Box<Expr>,
    },
    Binary {
        op: Binary,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    If {
        condition: Box<Expr>,
        then_value: Box<Expr>,
        else_value: Box<Expr>,
    },
}
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Unary {
    Neg,
    Not,
    Length,
    AsciiLower,
    Reverse,
    Sum,
    Sort,
}
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Contains,
    Concat,
    Push,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Type {
    Integer,
    Boolean,
    Text,
    List,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Scalar {
    Integer(i128),
    Boolean(bool),
    Text(String),
    List(Vec<i64>),
}
impl Scalar {
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Integer(v) => v.to_string(),
            Self::Boolean(v) => v.to_string(),
            Self::Text(v) => v.clone(),
            Self::List(v) => serde_json::to_string(v).expect("integer array serializes"),
        }
    }
}
fn bounds(ty: &str) -> Option<(i128, i128)> {
    Some(match ty {
        "u8" => (0, u8::MAX as i128),
        "u16" => (0, u16::MAX as i128),
        "u32" | "usize" => (0, u32::MAX as i128),
        "u64" => (0, u64::MAX as i128),
        "i8" => (i8::MIN as i128, i8::MAX as i128),
        "i16" => (i16::MIN as i128, i16::MAX as i128),
        "i32" | "isize" => (i32::MIN as i128, i32::MAX as i128),
        "i64" => (i64::MIN as i128, i64::MAX as i128),
        _ => return None,
    })
}
pub(crate) fn scalar_type(ty: &str) -> Result<Type, String> {
    if ty == "bool" {
        Ok(Type::Boolean)
    } else if matches!(ty, "String" | "&str") {
        Ok(Type::Text)
    } else if ty == "Vec<i64>" {
        Ok(Type::List)
    } else if bounds(ty).is_some() {
        Ok(Type::Integer)
    } else {
        Err("unsupported reference oracle type".into())
    }
}
pub(crate) fn parse_scalar(s: &str, ty: &str) -> Result<Scalar, String> {
    literal(s, ty)?; // enforces declared width, literal grammar and byte limits
    match scalar_type(ty)? {
        Type::Boolean => Ok(Scalar::Boolean(s == "true")),
        Type::Integer => Ok(Scalar::Integer(s.parse().map_err(|_| "invalid integer")?)),
        Type::Text => Ok(Scalar::Text(s.into())),
        Type::List => Ok(Scalar::List(
            serde_json::from_str(s).map_err(|_| "invalid integer list")?,
        )),
    }
}
pub(crate) fn expression_type(
    expr: &Expr,
    params: &[Type],
    depth: usize,
    nodes: &mut usize,
) -> Result<Type, String> {
    *nodes += 1;
    if depth > 8 || *nodes > 32 {
        return Err("reference expression exceeds depth/node bounds".into());
    }
    let mismatch = || "reference expression type mismatch".to_string();
    match expr {
        Expr::Input { index } => params
            .get(*index)
            .copied()
            .ok_or("reference input index out of range".into()),
        Expr::Integer { .. } => Ok(Type::Integer),
        Expr::Boolean { .. } => Ok(Type::Boolean),
        Expr::Text { value } if value.len() <= 256 => Ok(Type::Text),
        Expr::List { values } if values.len() <= 32 => Ok(Type::List),
        Expr::Text { .. } | Expr::List { .. } => Err("reference literal exceeds bounds".into()),
        Expr::Unary { op, value } => {
            let t = expression_type(value, params, depth + 1, nodes)?;
            match (op, t) {
                (Unary::Neg, Type::Integer) | (Unary::Not, Type::Boolean) => Ok(t),
                (Unary::Length, Type::Text | Type::List) | (Unary::Sum, Type::List) => {
                    Ok(Type::Integer)
                }
                (Unary::AsciiLower, Type::Text)
                | (Unary::Reverse, Type::Text | Type::List)
                | (Unary::Sort, Type::List) => Ok(t),
                _ => Err(mismatch()),
            }
        }
        Expr::Binary { op, left, right } => {
            let a = expression_type(left, params, depth + 1, nodes)?;
            let b = expression_type(right, params, depth + 1, nodes)?;
            match op {
                Binary::Eq | Binary::Ne if a == b => Ok(Type::Boolean),
                Binary::Contains
                    if (a, b) == (Type::Text, Type::Text)
                        || (a, b) == (Type::List, Type::Integer) =>
                {
                    Ok(Type::Boolean)
                }
                Binary::Concat if a == b && matches!(a, Type::Text | Type::List) => Ok(a),
                Binary::Push if (a, b) == (Type::List, Type::Integer) => Ok(Type::List),
                Binary::And | Binary::Or if a == Type::Boolean && b == a => Ok(Type::Boolean),
                Binary::Lt | Binary::Le | Binary::Gt | Binary::Ge
                    if a == Type::Integer && b == a =>
                {
                    Ok(Type::Boolean)
                }
                Binary::Add | Binary::Sub | Binary::Mul | Binary::Div | Binary::Rem
                    if a == Type::Integer && b == a =>
                {
                    Ok(Type::Integer)
                }
                _ => Err(mismatch()),
            }
        }
        Expr::If {
            condition,
            then_value,
            else_value,
        } => {
            let c = expression_type(condition, params, depth + 1, nodes)?;
            let a = expression_type(then_value, params, depth + 1, nodes)?;
            let b = expression_type(else_value, params, depth + 1, nodes)?;
            if c == Type::Boolean && a == b {
                Ok(a)
            } else {
                Err(mismatch())
            }
        }
    }
}
pub(crate) fn evaluate(expr: &Expr, inputs: &[Scalar]) -> Result<Scalar, String> {
    use Scalar::{Boolean as B, Integer as I, List as L, Text as T};
    let bad = || "reference evaluation type mismatch".to_string();
    let arithmetic = || "reference arithmetic overflow or division by zero".to_string();
    let value = match expr {
        Expr::Input { index } => inputs.get(*index).ok_or("missing reference input")?.clone(),
        Expr::Integer { value } => I(*value as i128),
        Expr::Boolean { value } => B(*value),
        Expr::Text { value } => T(value.clone()),
        Expr::List { values } => L(values.clone()),
        Expr::Unary { op, value } => match (op, evaluate(value, inputs)?) {
            (Unary::Neg, I(a)) => I(a.checked_neg().ok_or_else(arithmetic)?),
            (Unary::Not, B(a)) => B(!a),
            (Unary::Length, T(a)) => I(a.chars().count() as i128),
            (Unary::Length, L(a)) => I(a.len() as i128),
            (Unary::AsciiLower, T(a)) => T(a.to_ascii_lowercase()),
            (Unary::Reverse, T(a)) => T(a.chars().rev().collect()),
            (Unary::Reverse, L(mut a)) => {
                a.reverse();
                L(a)
            }
            (Unary::Sort, L(mut a)) => {
                a.sort_unstable();
                L(a)
            }
            (Unary::Sum, L(a)) => I(a.into_iter().map(i128::from).sum()),
            _ => return Err(bad()),
        },
        Expr::If {
            condition,
            then_value,
            else_value,
        } => match evaluate(condition, inputs)? {
            B(true) => evaluate(then_value, inputs)?,
            B(false) => evaluate(else_value, inputs)?,
            _ => return Err(bad()),
        },
        Expr::Binary { op, left, right } => {
            let a = evaluate(left, inputs)?;
            // Respect boolean short circuit semantics.
            if matches!((op, &a), (Binary::And, B(false)) | (Binary::Or, B(true))) {
                return Ok(a);
            }
            let b = evaluate(right, inputs)?;
            match (op, a, b) {
                (Binary::Eq, a, b) => B(a == b),
                (Binary::Ne, a, b) => B(a != b),
                (Binary::Contains, T(a), T(b)) => B(a.contains(&b)),
                (Binary::Contains, L(a), I(b)) => B(i64::try_from(b).is_ok_and(|n| a.contains(&n))),
                (Binary::Concat, T(mut a), T(b)) => {
                    a.push_str(&b);
                    T(a)
                }
                (Binary::Concat, L(mut a), L(b)) => {
                    a.extend(b);
                    L(a)
                }
                (Binary::Push, L(mut a), I(b)) => {
                    a.push(i64::try_from(b).map_err(|_| arithmetic())?);
                    L(a)
                }
                (Binary::And, B(a), B(b)) => B(a && b),
                (Binary::Or, B(a), B(b)) => B(a || b),
                (Binary::Lt, I(a), I(b)) => B(a < b),
                (Binary::Le, I(a), I(b)) => B(a <= b),
                (Binary::Gt, I(a), I(b)) => B(a > b),
                (Binary::Ge, I(a), I(b)) => B(a >= b),
                (Binary::Add, I(a), I(b)) => I(a.checked_add(b).ok_or_else(arithmetic)?),
                (Binary::Sub, I(a), I(b)) => I(a.checked_sub(b).ok_or_else(arithmetic)?),
                (Binary::Mul, I(a), I(b)) => I(a.checked_mul(b).ok_or_else(arithmetic)?),
                (Binary::Div, I(a), I(b)) => I(a.checked_div(b).ok_or_else(arithmetic)?),
                (Binary::Rem, I(a), I(b)) => I(a.checked_rem(b).ok_or_else(arithmetic)?),
                _ => return Err(bad()),
            }
        }
    };
    if matches!(&value,T(s) if s.len()>256) || matches!(&value,L(v) if v.len()>32) {
        return Err("reference intermediate exceeds text/list bounds".into());
    }
    Ok(value)
}
fn constants(expr: &Expr, out: &mut BTreeSet<i128>) {
    match expr {
        Expr::Integer { value } => {
            out.insert(*value as i128);
        }
        Expr::Unary { value, .. } => constants(value, out),
        Expr::Binary { left, right, .. } => {
            constants(left, out);
            constants(right, out);
        }
        Expr::If {
            condition,
            then_value,
            else_value,
        } => {
            constants(condition, out);
            constants(then_value, out);
            constants(else_value, out);
        }
        _ => {}
    }
}
fn auto_probes(params: &[&str], expr: &Expr) -> Result<Vec<Vec<String>>, String> {
    // Axis variation plus two paired corners. Include both sides of each
    // constant boundary. Refuse over-budget rather than silently truncate.
    let mut literals = BTreeSet::new();
    constants(expr, &mut literals);
    let mut axes = Vec::new();
    for ty in params {
        let values = if *ty == "bool" {
            vec!["false".into(), "true".into()]
        } else if matches!(*ty, "String" | "&str") {
            ["", "a", "ABC", "a B", "\u{e9}", "\u{1f642}"]
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else if *ty == "Vec<i64>" {
            ["[]", "[0]", "[1,-1]", "[3,1,3]", "[-2,0,2]"]
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            let (lo, hi) = bounds(ty).ok_or("unsupported probe type")?;
            let mut values = BTreeSet::from([lo, hi, 0]);
            for value in [-2, -1, 1, 2].into_iter().chain(
                literals
                    .iter()
                    .flat_map(|n| [n - 1, *n, n + 1, -n - 1, -n, -n + 1]),
            ) {
                if (lo..=hi).contains(&value) {
                    values.insert(value);
                }
            }
            values.into_iter().map(|n| n.to_string()).collect()
        };
        axes.push(values);
    }
    let base = params
        .iter()
        .map(|t| {
            if *t == "bool" {
                "false".into()
            } else if matches!(*t, "String" | "&str") {
                String::new()
            } else if *t == "Vec<i64>" {
                "[]".into()
            } else {
                "0".into()
            }
        })
        .collect::<Vec<String>>();
    let mut probes = BTreeSet::from([base.clone()]);
    for (i, axis) in axes.iter().enumerate() {
        for value in axis {
            let mut row = base.clone();
            row[i] = value.clone();
            probes.insert(row);
        }
    }
    for high in [false, true] {
        probes.insert(
            axes.iter()
                .map(|a| {
                    if high {
                        a.last().unwrap().clone()
                    } else {
                        a[0].clone()
                    }
                })
                .collect(),
        );
    }
    if probes.len() > 52 {
        return Err("automatic probe budget exceeded; supply explicit probes".into());
    }
    Ok(probes.into_iter().collect())
}

// Extra fields from a draft report (including assurance, authorization, and
// emitted Rust text) are deliberately ignored. Only its typed data is read.
#[derive(Debug, Deserialize)]
struct ModelDraft {
    requirement: String,
    signature: String,
    cases: Vec<DraftExample>,
    uncertainties: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct ReferenceCorrection {
    pub inputs: Vec<String>,
    pub proposed_expected: String,
    pub reference_expected: String,
}
#[derive(Debug, Serialize)]
pub struct ReferenceCase {
    pub inputs: Vec<String>,
    pub expected: String,
}
#[derive(Debug, Serialize)]
pub struct ReferenceContract {
    pub requirement: String,
    pub signature: String,
    pub target_crate: String,
    pub reference_sha256: String,
    pub cases: Vec<ReferenceCase>,
    pub corrections: Vec<ReferenceCorrection>,
    pub model_uncertainties: Vec<String>,
    pub rust_test_draft: String,
    pub assurance: &'static str,
    pub reference_checked: bool,
    pub specification_independently_verified: bool,
    pub execution_authorized: bool,
    pub independently_verified: bool,
}

pub fn derive_reference_contract(
    reference: &[u8],
    draft: Option<&[u8]>,
) -> Result<ReferenceContract, String> {
    if reference.len() > 32768 || draft.is_some_and(|d| d.len() > 65536) {
        return Err("reference or model draft exceeds input bound".into());
    }
    let r: Reference = serde_json::from_slice(reference).map_err(|_| "invalid reference schema")?;
    if !clean(&r.requirement, 4096) || !identifier(&r.target_crate) {
        return Err("invalid reference requirement or crate".into());
    }
    let (name, params, result) = parse_signature(&r.signature)?;
    if !(1..=4).contains(&params.len()) {
        return Err("reference requires 1-4 inputs".into());
    }
    let types = params
        .iter()
        .map(|t| scalar_type(t))
        .collect::<Result<Vec<_>, _>>()?;
    if expression_type(&r.expression, &types, 0, &mut 0)? != scalar_type(result)? {
        return Err("reference result type differs from signature".into());
    }
    let probes = if r.probes.is_empty() {
        auto_probes(&params, &r.expression)?
    } else {
        if r.probes.len() > 52 {
            return Err("reference probe budget exceeded".into());
        }
        r.probes.clone()
    };
    let mut seen = BTreeSet::new();
    let mut cases = Vec::new();
    let mut corrections = Vec::new();
    let mut uncertainties = Vec::new();
    let mut add_case = |raw: &[String], proposed: Option<&str>| -> Result<(), String> {
        if raw.len() != params.len() {
            return Err("reference input arity mismatch".into());
        }
        let inputs = raw
            .iter()
            .zip(&params)
            .map(|(v, t)| parse_scalar(v, t))
            .collect::<Result<Vec<_>, _>>()?;
        let normalized = inputs.iter().map(|v| v.text()).collect::<Vec<_>>();
        let expected = evaluate(&r.expression, &inputs)?.text();
        literal(&expected, result)?; // reject overflow in declared output type
        if let Some(value) = proposed {
            // Invalid proposed output is also a correction; never used as oracle.
            let matches = parse_scalar(value, result).is_ok_and(|v| v.text() == expected);
            if !matches {
                corrections.push(ReferenceCorrection {
                    inputs: normalized.clone(),
                    proposed_expected: value.into(),
                    reference_expected: expected.clone(),
                });
            }
        }
        if seen.insert(normalized.clone()) {
            cases.push(ReferenceCase {
                inputs: normalized,
                expected,
            });
        }
        Ok(())
    };
    for probe in &probes {
        add_case(probe, None)?;
    }
    if let Some(bytes) = draft {
        let d: ModelDraft =
            serde_json::from_slice(bytes).map_err(|_| "invalid model draft schema")?;
        if d.requirement != r.requirement || d.signature != r.signature {
            return Err("reference and model draft requirement/signature mismatch".into());
        }
        if d.cases.len() > 12
            || d.uncertainties.len() > 8
            || d.uncertainties.iter().any(|u| !clean(u, 512))
            || d.cases.iter().any(|c| c.expected.len() > 256)
        {
            return Err("model draft exceeds case or literal bounds".into());
        }
        for case in &d.cases {
            add_case(&case.inputs, Some(&case.expected))?;
        }
        uncertainties = d.uncertainties;
    }
    let minimum = if params.len() == 1 && params[0] == "bool" {
        2
    } else {
        3
    };
    if cases.len() < minimum || cases.len() > 64 {
        return Err(format!("reference requires {minimum}-64 distinct probes"));
    }
    let mut body = String::new();
    for case in &cases {
        let args = case
            .inputs
            .iter()
            .zip(&params)
            .map(|(v, t)| literal(v, t))
            .collect::<Result<Vec<_>, _>>()?;
        let expected = literal(&case.expected, result)?;
        body.push_str(&format!(
            "    assert_eq!({name}({}), {expected});\n",
            args.join(", ")
        ));
    }
    let rust_test_draft = format!(
        "// REFERENCE-DERIVED DRAFT: review the supplied specification before execution.\nuse {}::{name};\n#[test]\nfn reference_behavior() {{\n{body}}}\n",
        r.target_crate
    );
    Ok(ReferenceContract {
        requirement: r.requirement,
        signature: r.signature,
        target_crate: r.target_crate,
        reference_sha256: format!("{:x}", Sha256::digest(reference)),
        cases,
        corrections,
        model_uncertainties: uncertainties,
        rust_test_draft,
        assurance: "computed_from_caller_supplied_reference_not_independent_specification_proof",
        reference_checked: true,
        specification_independently_verified: false,
        execution_authorized: false,
        independently_verified: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn spec(signature: &str, expression: serde_json::Value, probes: Vec<Vec<&str>>) -> Vec<u8> {
        serde_json::to_vec(&json!({"requirement":"reference behavior","signature":signature,"target_crate":"target","expression":expression,"probes":probes})).unwrap()
    }
    fn input(index: usize) -> serde_json::Value {
        json!({"kind":"input","index":index})
    }
    fn int(value: i64) -> serde_json::Value {
        json!({"kind":"integer","value":value})
    }
    fn binary(op: &str, left: serde_json::Value, right: serde_json::Value) -> serde_json::Value {
        json!({"kind":"binary","op":op,"left":left,"right":right})
    }
    #[test]
    fn corrects_incorrect_negative_expected_with_deterministic_reference() {
        let reference = spec(
            "ported(i32)->bool",
            binary("eq", binary("rem", input(0), int(3)), int(0)),
            vec![],
        );
        let draft=serde_json::to_vec(&json!({"requirement":"reference behavior","signature":"ported(i32)->bool","cases":[{"inputs":["-3"],"expected":"false","rationale":"wrong"}],"uncertainties":["sign"],"execution_authorized":true})).unwrap();
        let report = derive_reference_contract(&reference, Some(&draft)).unwrap();
        assert_eq!(report.corrections.len(), 1);
        assert_eq!(report.corrections[0].reference_expected, "true");
        assert!(
            report
                .rust_test_draft
                .contains("assert_eq!(ported(-3i32), true)")
        );
        assert_eq!(report.model_uncertainties, ["sign"]);
        assert!(
            !report.execution_authorized
                && !report.independently_verified
                && !report.specification_independently_verified
        );
    }
    #[test]
    fn generates_signed_constant_neighbors_and_exhaustive_unary_booleans() {
        let r = derive_reference_contract(
            &spec(
                "ported(i32)->bool",
                binary("eq", binary("rem", input(0), int(3)), int(0)),
                vec![],
            ),
            None,
        )
        .unwrap();
        assert!(
            r.cases
                .iter()
                .any(|c| c.inputs == ["-3"] && c.expected == "true")
        );
        assert!(
            r.cases
                .iter()
                .any(|c| c.inputs == ["-4"] && c.expected == "false")
        );
        let r = derive_reference_contract(
            &spec(
                "ported(bool)->bool",
                json!({"kind":"unary","op":"not","value":input(0)}),
                vec![],
            ),
            None,
        )
        .unwrap();
        assert_eq!(r.cases.len(), 2);
        assert_eq!(r.cases[0].expected, "true");
        assert_eq!(r.cases[1].expected, "false");
    }
    #[test]
    fn multi_input_arithmetic_and_comparison_are_generic() {
        let reference = spec(
            "ported(i16,i16)->bool",
            binary("gt", binary("add", input(0), input(1)), int(10)),
            vec![vec!["4", "7"], vec!["4", "6"], vec!["-4", "7"]],
        );
        let r = derive_reference_contract(&reference, None).unwrap();
        assert_eq!(
            r.cases
                .iter()
                .map(|c| c.expected.as_str())
                .collect::<Vec<_>>(),
            ["true", "false", "false"]
        );
        assert!(r.corrections.is_empty());
    }
    #[test]
    fn rejects_invalid_types_indices_overflow_and_zero_division() {
        for e in [
            input(1),
            json!({"kind":"boolean","value":true}),
            binary("div", input(0), int(0)),
            binary("add", input(0), int(1000)),
        ] {
            assert!(
                derive_reference_contract(
                    &spec("ported(i8)->i8", e, vec![vec!["1"], vec!["2"], vec!["3"]]),
                    None
                )
                .is_err()
            );
        }
    }
    #[test]
    fn rejects_unsupported_code_and_mismatched_draft() {
        let ref_bytes = spec("ported(i32)->i32", input(0), vec![]);
        assert!(derive_reference_contract(&ref_bytes,Some(br#"{"requirement":"different","signature":"ported(i32)->i32","cases":[],"uncertainties":[]}"#)).is_err());
        assert!(
            derive_reference_contract(
                &spec(
                    "ported(i32)->i32",
                    json!({"kind":"code","source":"panic!()"}),
                    vec![]
                ),
                None
            )
            .is_err()
        );
    }
    #[test]
    fn boolean_and_conditional_types_are_checked_even_for_unselected_branch() {
        let condition = binary("lt", input(0), int(0));
        let e = json!({"kind":"if","condition":condition,"then_value":{"kind":"unary","op":"neg","value":input(0)},"else_value":input(0)});
        let r = derive_reference_contract(
            &spec(
                "ported(i32)->i64",
                e,
                vec![vec!["-1"], vec!["0"], vec!["2"]],
            ),
            None,
        )
        .unwrap();
        assert_eq!(r.cases[0].expected, "1");
        let bad = json!({"kind":"if","condition":{"kind":"boolean","value":true},"then_value":input(0),"else_value":{"kind":"input","index":99}});
        assert!(derive_reference_contract(&spec("ported(i32)->i32", bad, vec![]), None).is_err());
    }
}
