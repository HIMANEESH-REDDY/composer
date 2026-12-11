//! Model proposes a bounded expression; independent evidence is withheld from
//! the model and checked by the same deterministic reference interpreter.
use crate::{
    CompositionModel,
    contract_draft::{clean, parse_signature},
    reference_contract::{Expr, evaluate, expression_type, parse_scalar, scalar_type},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(crate) const SYSTEM: &str = "Extract the behavior into a typed expression. Return JSON {expression,uncertainties}. Expression is a JSON tree, not code. Nodes: {kind:input,index:0} (zero-based argument index), {kind:integer,value:1}, {kind:boolean,value:true}, {kind:text,value:string}, {kind:list,values:[integers]}, {kind:unary,op:NAME,value:expression}, {kind:binary,op:NAME,left:expression,right:expression}, {kind:if,condition:expression,then_value:expression,else_value:expression}. Unary ops: neg,not,length (Unicode scalar count or list length),ascii_lower,reverse,sum,sort. Binary ops: add,sub,mul,div,rem,eq,ne,lt,le,gt,ge,and,or,contains,concat,push. Integer division truncates toward zero. List type Vec<i64>. For a transition signature the first argument is current state; return next state. Use only supported operations, at most 32 nodes, depth 4. For ambiguous or unsupported requirements return expression:null and nonempty uncertainties. Never guess or invent capabilities. Return [] for no uncertainties. No code or approval.";

pub(crate) fn schema() -> Value {
    let mut defs = serde_json::Map::new();
    for d in 0..=4 {
        let mut nodes = vec![
            json!({"type":"object","additionalProperties":false,"required":["kind","index"],"properties":{"kind":{"const":"input"},"index":{"type":"integer","minimum":0,"maximum":3}}}),
            json!({"type":"object","additionalProperties":false,"required":["kind","value"],"properties":{"kind":{"const":"integer"},"value":{"type":"integer"}}}),
            json!({"type":"object","additionalProperties":false,"required":["kind","value"],"properties":{"kind":{"const":"boolean"},"value":{"type":"boolean"}}}),
            json!({"type":"object","additionalProperties":false,"required":["kind","value"],"properties":{"kind":{"const":"text"},"value":{"type":"string","maxLength":256}}}),
            json!({"type":"object","additionalProperties":false,"required":["kind","values"],"properties":{"kind":{"const":"list"},"values":{"type":"array","maxItems":32,"items":{"type":"integer"}}}}),
        ];
        if d > 0 {
            let child = json!({"$ref":format!("#/$defs/expr{}",d-1)});
            nodes.extend([
                json!({"type":"object","additionalProperties":false,"required":["kind","op","value"],"properties":{"kind":{"const":"unary"},"op":{"enum":["neg","not","length","ascii_lower","reverse","sum","sort"]},"value":child}}),
                json!({"type":"object","additionalProperties":false,"required":["kind","op","left","right"],"properties":{"kind":{"const":"binary"},"op":{"enum":["add","sub","mul","div","rem","eq","ne","lt","le","gt","ge","and","or","contains","concat","push"]},"left":child,"right":child}}),
                json!({"type":"object","additionalProperties":false,"required":["kind","condition","then_value","else_value"],"properties":{"kind":{"const":"if"},"condition":child,"then_value":child,"else_value":child}}),
            ]);
        }
        defs.insert(format!("expr{d}"), json!({"anyOf":nodes}));
    }
    json!({"$defs":defs,"type":"object","additionalProperties":false,"required":["expression","uncertainties"],"properties":{"expression":{"anyOf":[{"$ref":"#/$defs/expr4"},{"type":"null"}]},"uncertainties":{"type":"array","maxItems":8,"items":{"type":"string"}}}})
}

pub(crate) const CATALOG_SYSTEM: &str = "Select the single supplied candidate ID whose behavior matches the requirement. Inputs are numbered from zero; input 0 is current state for transitions. Return JSON with choice (exact candidate ID or null if no match) and uncertainties (empty array if clear). Never invent an ID.";
pub(crate) fn catalog_schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["choice","uncertainties"],"properties":{"choice":{"anyOf":[{"type":"string"},{"type":"null"}]},"uncertainties":{"type":"array","maxItems":8,"items":{"type":"string"}}}})
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogProposal {
    choice: Option<String>,
    uncertainties: Vec<String>,
}

const UNARY: [(&str, &str); 7] = [
    ("neg", "arithmetic negation"),
    ("not", "boolean negation"),
    ("length", "count Unicode scalar values or list elements"),
    ("ascii_lower", "ASCII lowercase"),
    ("reverse", "reverse order"),
    ("sum", "sum integer list elements"),
    (
        "sort",
        "sort signed integers ascending retaining duplicates",
    ),
];
const BINARY: [(&str, &str); 16] = [
    ("add", "add"),
    ("sub", "subtract second from first"),
    ("mul", "multiply"),
    ("div", "divide first by second truncating toward zero"),
    ("rem", "signed remainder"),
    ("eq", "equal"),
    ("ne", "not equal"),
    ("lt", "first less than second"),
    ("le", "first less than or equal to second"),
    ("gt", "first greater than second"),
    ("ge", "first greater than or equal to second"),
    ("and", "boolean and"),
    ("or", "boolean or"),
    ("contains", "first contains second"),
    ("concat", "concatenate first followed by second"),
    (
        "push",
        "append second integer to end of first list retaining order and duplicates",
    ),
];

pub(crate) fn typed_catalog(
    params: &[crate::reference_contract::Type],
    output: crate::reference_contract::Type,
    composed: bool,
    stateful: bool,
) -> Result<Vec<Value>, String> {
    let mut candidates = Vec::new();
    let mut primitives = Vec::new();
    let mut seen = BTreeSet::new();
    let mut add = |behavior: String, expression: Value| -> Result<(), String> {
        let node: Expr = serde_json::from_value(expression.clone())
            .map_err(|_| "internal catalog expression invalid")?;
        if let Ok(ty) = expression_type(&node, params, 0, &mut 0) {
            primitives.push((behavior.clone(), expression.clone(), ty));
            if ty == output && seen.insert(expression.to_string()) {
                candidates.push(json!({"id":format!("c{}",candidates.len()),"behavior":behavior,"expression":expression}));
            }
        }
        Ok(())
    };
    let input = |i| json!({"kind":"input","index":i});
    let unary = UNARY;
    let binary = BINARY;
    for i in 0..params.len() {
        add(format!("return input {i} unchanged"), input(i))?;
        for (op, desc) in unary {
            add(
                format!("{desc} of input {i}"),
                json!({"kind":"unary","op":op,"value":input(i)}),
            )?;
        }
        for j in 0..params.len() {
            if i == j {
                continue;
            }
            for (op, desc) in binary {
                add(
                    format!("{desc}: input {i}, input {j}"),
                    json!({"kind":"binary","op":op,"left":input(i),"right":input(j)}),
                )?;
            }
        }
    }
    drop(add);
    if composed {
        // Enumerate from the same operation table. Neither requirement words
        // nor withheld evidence participate in enumeration or ordering.
        let mut add_nested = |behavior: String, expression: Value| -> Result<(), String> {
            let node: Expr = serde_json::from_value(expression.clone())
                .map_err(|_| "internal composed expression invalid")?;
            if expression_type(&node, params, 0, &mut 0).ok() == Some(output)
                && seen.insert(expression.to_string())
            {
                if candidates.len() >= 96 {
                    return Err(
                        "composed catalog exceeds 96 candidates; use expression-tree mode".into(),
                    );
                }
                candidates.push(json!({"id":format!("c{}",candidates.len()),"behavior":behavior,"expression":expression}));
            }
            Ok(())
        };
        for (description, expression, ty) in &primitives {
            if expression["kind"] == "input" {
                continue;
            }
            for (op, _) in unary {
                add_nested(
                    format!("{op}({description})"),
                    json!({"kind":"unary","op":op,"value":expression}),
                )?;
            }
            for j in 0..params.len() {
                for (op, _) in binary {
                    add_nested(
                        format!("{op}(({description}), input {j})"),
                        json!({"kind":"binary","op":op,"left":expression,"right":input(j)}),
                    )?;
                    add_nested(
                        format!("{op}(input {j}, ({description}))"),
                        json!({"kind":"binary","op":op,"left":input(j),"right":expression}),
                    )?;
                }
            }
            // Guarded state updates: explicit Boolean event controls whether
            // the primitive update is applied or the state is left unchanged.
            if stateful && *ty == output {
                for (j, t) in params.iter().enumerate().skip(1) {
                    if *t == crate::reference_contract::Type::Boolean {
                        add_nested(
                            format!(
                                "if input {j} is true: {description}; otherwise preserve input 0"
                            ),
                            json!({"kind":"if","condition":input(j),"then_value":expression,"else_value":input(0)}),
                        )?;
                        add_nested(
                            format!(
                                "if input {j} is false: {description}; otherwise preserve input 0"
                            ),
                            json!({"kind":"if","condition":input(j),"then_value":input(0),"else_value":expression}),
                        )?;
                    }
                }
            }
        }
    }
    let limit = if composed { 96 } else { 64 };
    if candidates.is_empty() || candidates.len() > limit {
        return Err(format!(
            "typed catalog requires 1-{limit} eligible operations; use expression-tree mode"
        ));
    }
    Ok(candidates)
}

/// Three-operation chains extend the two-operation grammar with one more
/// unary/binary operation or Boolean guard. Calibration is mandatory to
/// avoid presenting thousands of expressions to a local model.
pub(crate) fn deep_catalog(
    params: &[crate::reference_contract::Type],
    output: crate::reference_contract::Type,
    stateful: bool,
) -> Result<Vec<Value>, String> {
    use crate::reference_contract::Type;
    fn ops(e: &Value) -> usize {
        match e["kind"].as_str() {
            Some("unary") => 1 + ops(&e["value"]),
            Some("binary") => 1 + ops(&e["left"]) + ops(&e["right"]),
            Some("if") => 1 + ops(&e["condition"]) + ops(&e["then_value"]) + ops(&e["else_value"]),
            _ => 0,
        }
    }
    let mut seeds = Vec::new();
    let mut candidates = Vec::new();
    for t in [Type::Integer, Type::Boolean, Type::Text, Type::List] {
        let base = match typed_catalog(params, t, true, stateful) {
            Ok(base) => base,
            // Empty type strata have no eligible expressions; other errors
            // (including oversize strata) fail closed.
            Err(e) if e.starts_with("typed catalog requires 1-96") => continue,
            Err(e) => return Err(e),
        };
        for c in base {
            if ops(&c["expression"]) == 2 {
                seeds.push(c.clone());
            }
            if t == output {
                candidates.push(c);
            }
        }
    }
    let mut seen = candidates
        .iter()
        .map(|c| c["expression"].to_string())
        .collect::<BTreeSet<_>>();
    let mut add = |description: String, expression: Value| -> Result<(), String> {
        let node: Expr = serde_json::from_value(expression.clone())
            .map_err(|_| "internal deep expression invalid")?;
        if expression_type(&node, params, 0, &mut 0).ok() == Some(output)
            && seen.insert(expression.to_string())
        {
            if candidates.len() >= 4096 {
                return Err("deep catalog exceeds 4096 candidates".into());
            }
            candidates.push(json!({"id":format!("c{}",candidates.len()),"behavior":description,"expression":expression}));
        }
        Ok(())
    };
    for seed in seeds {
        let e = &seed["expression"];
        let desc = seed["behavior"].as_str().ok_or("invalid deep seed")?;
        let input = |i| json!({"kind":"input","index":i});
        for (op, _) in UNARY {
            add(
                format!("{op}({desc})"),
                json!({"kind":"unary","op":op,"value":e}),
            )?;
        }
        for (j, param) in params.iter().enumerate() {
            for (op, _) in BINARY {
                add(
                    format!("{op}(({desc}), input {j})"),
                    json!({"kind":"binary","op":op,"left":e,"right":input(j)}),
                )?;
                add(
                    format!("{op}(input {j}, ({desc}))"),
                    json!({"kind":"binary","op":op,"left":input(j),"right":e}),
                )?;
            }
            if stateful && j > 0 && *param == Type::Boolean {
                add(
                    format!("if input {j} is true: {desc}; otherwise preserve input 0"),
                    json!({"kind":"if","condition":input(j),"then_value":e,"else_value":input(0)}),
                )?;
                add(
                    format!("if input {j} is false: {desc}; otherwise preserve input 0"),
                    json!({"kind":"if","condition":input(j),"then_value":input(0),"else_value":e}),
                )?;
            }
        }
    }
    if candidates.is_empty() {
        return Err("deep catalog has no type-compatible expressions".into());
    }
    Ok(candidates)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    requirement: String,
    signature: String,
    #[serde(default)]
    cases: Vec<Case>,
    #[serde(default)]
    traces: Vec<Trace>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    inputs: Vec<String>,
    expected: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Trace {
    initial: String,
    steps: Vec<Step>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    inputs: Vec<String>,
    expected_state: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    expression: Option<Expr>,
    uncertainties: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct ExtractedSpecification {
    pub requirement: String,
    pub signature: String,
    pub expression: Option<Value>,
    pub uncertainties: Vec<String>,
    pub evidence_sha256: String,
    pub cases_checked: usize,
    pub transition_steps_checked: usize,
    pub evidence_matches: bool,
    pub extraction_mode: &'static str,
    pub selection_evidence_sha256: Option<String>,
    pub candidates_before_selection: Option<usize>,
    pub candidates_after_selection: Option<usize>,
    pub specification_independently_verified: bool,
    pub execution_authorized: bool,
    pub assurance: &'static str,
}
pub fn extract_reference_spec(
    model: &dyn CompositionModel,
    evidence: &[u8],
) -> Result<ExtractedSpecification, String> {
    extract_inner(model, evidence, false, false, None, false)
}
pub fn extract_catalog_spec(
    model: &dyn CompositionModel,
    evidence: &[u8],
) -> Result<ExtractedSpecification, String> {
    extract_inner(model, evidence, true, false, None, false)
}
pub fn extract_composed_spec(
    model: &dyn CompositionModel,
    evidence: &[u8],
) -> Result<ExtractedSpecification, String> {
    extract_inner(model, evidence, true, true, None, false)
}
fn validate_evidence(
    e: &Evidence,
    params: &[&str],
    result: &str,
) -> Result<BTreeSet<Vec<String>>, String> {
    if !(1..=4).contains(&params.len()) || e.cases.len() > 64 || e.traces.len() > 8 {
        return Err("invalid evidence bounds".into());
    }
    let mut unique = BTreeSet::new();
    for c in &e.cases {
        if c.inputs.len() != params.len() {
            return Err("evidence arity mismatch".into());
        }
        let canonical = c
            .inputs
            .iter()
            .zip(params)
            .map(|(v, t)| parse_scalar(v, t).map(|s| s.text()))
            .collect::<Result<Vec<_>, _>>()?;
        parse_scalar(&c.expected, result)?;
        if !unique.insert(canonical) {
            return Err("duplicate evidence inputs".into());
        }
    }
    let transition_count = e.traces.iter().map(|t| t.steps.len()).sum::<usize>();
    if !e.traces.is_empty() {
        if params[0] != result || params.len() < 2 || e.traces.len() < 2 || transition_count > 64 {
            return Err("traces require 2-8 sequences with matching state input/output type and at least one event input".into());
        }
        let mut sequences = BTreeSet::new();
        for t in &e.traces {
            if !(2..=16).contains(&t.steps.len()) {
                return Err("each trace needs 2-16 steps".into());
            }
            let initial = parse_scalar(&t.initial, params[0])?.text();
            let mut state = initial.clone();
            let mut key = vec![vec![initial]];
            for step in &t.steps {
                if step.inputs.len() != params.len() - 1 {
                    return Err("transition input arity mismatch".into());
                }
                let events = step
                    .inputs
                    .iter()
                    .zip(&params[1..])
                    .map(|(v, t)| parse_scalar(v, t).map(|s| s.text()))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut observed = vec![state];
                observed.extend(events.clone());
                unique.insert(observed);
                key.push(events);
                state = parse_scalar(&step.expected_state, result)?.text();
            }
            if !sequences.insert(key) {
                return Err("duplicate state trace".into());
            }
        }
    } else {
        let minimum = if params == ["bool"] { 2 } else { 3 };
        if unique.len() < minimum {
            return Err("insufficient independent cases".into());
        }
    }
    Ok(unique)
}
fn check_evidence(
    e: &Evidence,
    params: &[&str],
    result: &str,
    expr: &Expr,
) -> Result<(usize, usize), String> {
    let mut cases_checked = 0;
    let mut transition_steps_checked = 0;
    for (i, c) in e.cases.iter().enumerate() {
        let inputs = c
            .inputs
            .iter()
            .zip(params)
            .map(|(v, t)| parse_scalar(v, t))
            .collect::<Result<Vec<_>, _>>()?;
        let expected = parse_scalar(&c.expected, result)?;
        let actual = evaluate(expr, &inputs)?;
        if actual != expected {
            return Err(format!(
                "independent case {i} rejected proposed specification"
            ));
        }
        cases_checked += 1;
    }
    for (i, t) in e.traces.iter().enumerate() {
        let mut state = parse_scalar(&t.initial, params[0])?;
        for (j, step) in t.steps.iter().enumerate() {
            let mut inputs = vec![state];
            inputs.extend(
                step.inputs
                    .iter()
                    .zip(&params[1..])
                    .map(|(v, t)| parse_scalar(v, t))
                    .collect::<Result<Vec<_>, _>>()?,
            );
            state = evaluate(expr, &inputs)?;
            if state != parse_scalar(&step.expected_state, result)? {
                return Err(format!(
                    "independent trace {i} step {j} rejected proposed specification"
                ));
            }
            transition_steps_checked += 1;
        }
    }
    Ok((cases_checked, transition_steps_checked))
}
pub fn extract_calibrated_spec(
    model: &dyn CompositionModel,
    selection: &[u8],
    acceptance: &[u8],
) -> Result<ExtractedSpecification, String> {
    extract_inner(model, acceptance, true, true, Some(selection), false)
}
pub fn extract_deep_spec(
    model: &dyn CompositionModel,
    selection: &[u8],
    acceptance: &[u8],
) -> Result<ExtractedSpecification, String> {
    extract_inner(model, acceptance, true, true, Some(selection), true)
}
fn extract_inner(
    model: &dyn CompositionModel,
    evidence: &[u8],
    catalog: bool,
    composed: bool,
    selection: Option<&[u8]>,
    deep: bool,
) -> Result<ExtractedSpecification, String> {
    if evidence.len() > 65536 {
        return Err("evidence exceeds byte bound".into());
    }
    let e: Evidence =
        serde_json::from_slice(evidence).map_err(|_| "invalid independent evidence schema")?;
    if !clean(&e.requirement, 4096) {
        return Err("invalid requirement".into());
    }
    let (_, params, result) = parse_signature(&e.signature)?;
    let types = params
        .iter()
        .map(|t| scalar_type(t))
        .collect::<Result<Vec<_>, _>>()?;
    let output_type = scalar_type(result)?;
    let acceptance_inputs = validate_evidence(&e, &params, result)?;
    let calibration = if let Some(bytes) = selection {
        if bytes.len() > 65536 {
            return Err("selection evidence exceeds byte bound".into());
        }
        let sample: Evidence =
            serde_json::from_slice(bytes).map_err(|_| "invalid selection evidence schema")?;
        if sample.requirement != e.requirement
            || sample.signature != e.signature
            || sample.traces.is_empty() != e.traces.is_empty()
        {
            return Err("selection evidence requirement, signature or mode differs from acceptance evidence".into());
        }
        let selection_inputs = validate_evidence(&sample, &params, result)?;
        if !acceptance_inputs.is_disjoint(&selection_inputs) {
            return Err("selection and acceptance observations overlap".into());
        }
        Some(sample)
    } else {
        None
    };
    // Never send expected values, probe inputs, trace initial state, or
    // observed mismatches to the proposer. No test-guided retries.
    let mode = if e.traces.is_empty() {
        "pure"
    } else {
        "state_transition"
    };
    let mut candidates_before_selection = None;
    let mut candidates_after_selection = None;
    let p: Proposal = if catalog {
        let mut candidates = if deep {
            deep_catalog(&types, output_type, !e.traces.is_empty())?
        } else {
            typed_catalog(&types, output_type, composed, !e.traces.is_empty())?
        };
        if let Some(sample) = &calibration {
            candidates_before_selection = Some(candidates.len());
            let mut survivors = Vec::new();
            for candidate in candidates {
                let expr: Expr = serde_json::from_value(candidate["expression"].clone())
                    .map_err(|_| "invalid catalog expression")?;
                if check_evidence(sample, &params, result, &expr).is_ok() {
                    survivors.push(candidate);
                }
            }
            candidates = survivors;
            candidates_after_selection = Some(candidates.len());
            if candidates.is_empty() {
                return Err("no composed candidate matches the separate selection evidence".into());
            }
        }
        if candidates.len() > 96 {
            return Err("selection evidence leaves more than 96 candidates; provide more discriminating independent calibration".into());
        }
        let descriptions = candidates
            .iter()
            .map(|c| json!({"id":c["id"],"behavior":c["behavior"]}))
            .collect::<Vec<_>>();
        if serde_json::to_vec(&descriptions)
            .map_err(|_| "catalog serialization failed")?
            .len()
            > 16384
        {
            return Err("catalog prompt exceeds size bound".into());
        }
        let raw=model.complete(CATALOG_SYSTEM,&json!({"requirement":e.requirement,"signature":e.signature,"mode":mode,"candidates":descriptions}))?;
        if raw.len() > 32768 {
            return Err("specification proposal exceeds bound".into());
        }
        let chosen: CatalogProposal =
            serde_json::from_str(&raw).map_err(|_| "invalid catalog proposal")?;
        let expression = match chosen.choice {
            None => None,
            Some(id) => {
                let candidate = candidates
                    .iter()
                    .find(|c| c["id"].as_str() == Some(id.as_str()))
                    .ok_or("model chose an unknown typed expression ID")?;
                Some(
                    serde_json::from_value(candidate["expression"].clone())
                        .map_err(|_| "invalid typed expression")?,
                )
            }
        };
        Proposal {
            expression,
            uncertainties: chosen.uncertainties,
        }
    } else {
        let raw = model.complete(
            SYSTEM,
            &json!({"requirement":e.requirement,"signature":e.signature,"mode":mode}),
        )?;
        if raw.len() > 32768 {
            return Err("specification proposal exceeds bound".into());
        }
        serde_json::from_str(&raw).map_err(|_| "invalid specification proposal")?
    };
    if p.uncertainties.len() > 8 || p.uncertainties.iter().any(|u| !clean(u, 512)) {
        return Err("invalid specification uncertainties".into());
    }
    let mut report = ExtractedSpecification {
        requirement: e.requirement.clone(),
        signature: e.signature.clone(),
        expression: None,
        uncertainties: p.uncertainties,
        evidence_sha256: format!("{:x}", Sha256::digest(evidence)),
        cases_checked: 0,
        transition_steps_checked: 0,
        evidence_matches: false,
        selection_evidence_sha256: selection.map(|b| format!("{:x}", Sha256::digest(b))),
        candidates_before_selection,
        candidates_after_selection,
        extraction_mode: if deep {
            "deep_calibrated_catalog"
        } else if selection.is_some() {
            "calibrated_catalog"
        } else if composed {
            "composed_catalog"
        } else if catalog {
            "typed_catalog"
        } else {
            "expression_tree"
        },
        specification_independently_verified: false,
        execution_authorized: false,
        assurance: "model_extracted_specification_finite_evidence_only",
    };
    let Some(expr) = p.expression else {
        if report.uncertainties.is_empty() {
            return Err("missing expression and uncertainty".into());
        }
        return Ok(report);
    };
    if expression_type(&expr, &types, 0, &mut 0)? != output_type {
        return Err("proposed expression type differs from signature".into());
    }
    report.expression =
        Some(serde_json::to_value(&expr).map_err(|_| "expression serialization failed")?);
    if !report.uncertainties.is_empty() {
        return Ok(report);
    }
    let (cases_checked, transition_steps_checked) = check_evidence(&e, &params, result, &expr)?;
    report.cases_checked = cases_checked;
    report.transition_steps_checked = transition_steps_checked;
    report.evidence_matches = true;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Proposer(Value);
    impl CompositionModel for Proposer {
        fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
            assert_eq!(system, SYSTEM);
            assert_eq!(input.as_object().unwrap().len(), 3);
            assert!(input.get("cases").is_none() && input.get("traces").is_none());
            Ok(json!({"expression":self.0,"uncertainties":[]}).to_string())
        }
    }
    fn evidence(requirement: &str, signature: &str, cases: Value, traces: Value) -> Vec<u8> {
        serde_json::to_vec(
            &json!({"requirement":requirement,"signature":signature,"cases":cases,"traces":traces}),
        )
        .unwrap()
    }
    #[test]
    fn catalog_rejects_unknown_ids_and_withholds_evidence() {
        struct Select(bool);
        impl CompositionModel for Select {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                assert_eq!(system, CATALOG_SYSTEM);
                assert_eq!(input.as_object().unwrap().len(), 4);
                assert!(input.get("cases").is_none() && input.get("traces").is_none());
                let c = input["candidates"].as_array().unwrap();
                assert!(c.iter().all(|c| c.get("expression").is_none()));
                let id = if self.0 {
                    c.iter()
                        .find(|c| c["behavior"].as_str().unwrap().contains("ascending"))
                        .unwrap()["id"]
                        .clone()
                } else {
                    json!("unknown")
                };
                Ok(json!({"choice":id,"uncertainties":[]}).to_string())
            }
        }
        let e = evidence(
            "Sort integers",
            "ported(Vec<i64>)->Vec<i64>",
            json!([{"inputs":["[]"],"expected":"[]"},{"inputs":["[3,1,3]"],"expected":"[1,3,3]"},{"inputs":["[-1,2,-3]"],"expected":"[-3,-1,2]"}]),
            json!([]),
        );
        assert!(
            extract_catalog_spec(&Select(true), &e)
                .unwrap()
                .evidence_matches
        );
        assert!(extract_catalog_spec(&Select(false), &e).is_err());
    }
    #[test]
    fn composed_catalog_checks_nested_and_guarded_state_updates() {
        struct Choose(&'static str, bool);
        impl CompositionModel for Choose {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                assert_eq!(system, CATALOG_SYSTEM);
                assert!(input.get("cases").is_none() && input.get("traces").is_none());
                let c = input["candidates"].as_array().unwrap();
                assert!(c.len() <= 96);
                let id = if self.1 {
                    c.iter()
                        .find(|v| v["behavior"].as_str().unwrap().contains(self.0))
                        .unwrap()["id"]
                        .clone()
                } else {
                    json!("c0")
                };
                Ok(json!({"choice":id,"uncertainties":[]}).to_string())
            }
        }
        let pure = evidence(
            "Sort descending",
            "ported(Vec<i64>)->Vec<i64>",
            json!([
            {"inputs":["[1,3,2]"],"expected":"[3,2,1]"},
            {"inputs":["[2,2,-1]"],"expected":"[2,2,-1]"},
            {"inputs":["[]"],"expected":"[]"}]),
            json!([]),
        );
        let report = extract_composed_spec(&Choose("reverse(sort signed", true), &pure).unwrap();
        assert_eq!(report.extraction_mode, "composed_catalog");
        assert_eq!(report.cases_checked, 3);
        assert!(!report.execution_authorized);
        assert!(extract_composed_spec(&Choose("", false), &pure).is_err());
        let state = evidence(
            "Append only when enabled",
            "step(Vec<i64>,i64,bool)->Vec<i64>",
            json!([]),
            json!([
            {"initial":"[]","steps":[{"inputs":["2","false"],"expected_state":"[]"},{"inputs":["3","true"],"expected_state":"[3]"}]},
            {"initial":"[7]","steps":[{"inputs":["1","true"],"expected_state":"[7,1]"},{"inputs":["1","false"],"expected_state":"[7,1]"}]}]),
        );
        let report = extract_composed_spec(
            &Choose("if input 2 is true: append second integer", true),
            &state,
        )
        .unwrap();
        assert_eq!(report.transition_steps_checked, 4);
        assert!(extract_composed_spec(&Choose("", false), &state).is_err());
    }
    #[test]
    fn calibrated_catalog_uses_disjoint_evidence_and_rejects_heldout_mismatch() {
        struct Pick;
        impl CompositionModel for Pick {
            fn complete(&self, _: &str, input: &Value) -> Result<String, String> {
                assert!(input.get("cases").is_none() && input.get("traces").is_none());
                let candidates = input["candidates"].as_array().unwrap();
                assert_eq!(candidates.len(), 1);
                Ok(json!({"choice":candidates[0]["id"],"uncertainties":[]}).to_string())
            }
        }
        let sample = evidence(
            "Descending order",
            "ported(Vec<i64>)->Vec<i64>",
            json!([
            {"inputs":["[2,1,3]"],"expected":"[3,2,1]"},{"inputs":["[8,9]"],"expected":"[9,8]"},{"inputs":["[4,4,5]"],"expected":"[5,4,4]"}]),
            json!([]),
        );
        let holdout = evidence(
            "Descending order",
            "ported(Vec<i64>)->Vec<i64>",
            json!([
            {"inputs":["[1,3,2]"],"expected":"[3,2,1]"},{"inputs":["[2,2,-1]"],"expected":"[2,2,-1]"},{"inputs":["[]"],"expected":"[]"}]),
            json!([]),
        );
        let r = extract_calibrated_spec(&Pick, &sample, &holdout).unwrap();
        assert_eq!(r.candidates_after_selection, Some(1));
        assert_eq!(r.cases_checked, 3);
        assert!(!r.execution_authorized);
        assert!(
            extract_calibrated_spec(&Pick, &sample, &sample)
                .unwrap_err()
                .contains("overlap")
        );
        let mut bad: Value = serde_json::from_slice(&holdout).unwrap();
        bad["cases"][0]["expected"] = json!("[1,2,3]");
        assert!(
            extract_calibrated_spec(&Pick, &sample, &serde_json::to_vec(&bad).unwrap())
                .unwrap_err()
                .contains("rejected proposed specification")
        );
    }
    #[test]
    fn deep_catalog_selects_three_operations_without_acceptance_feedback() {
        struct Pick;
        impl CompositionModel for Pick {
            fn complete(&self, _: &str, input: &Value) -> Result<String, String> {
                assert!(input.get("cases").is_none() && input.get("traces").is_none());
                let candidates = input["candidates"].as_array().unwrap();
                let c = candidates
                    .iter()
                    .find(|c| {
                        c["behavior"]
                            .as_str()
                            .unwrap()
                            .contains("reverse(sort(append")
                    })
                    .ok_or("missing three-operation candidate")?;
                Ok(json!({"choice":c["id"],"uncertainties":[]}).to_string())
            }
        }
        let sample = evidence(
            "Append and sort descending",
            "ported(Vec<i64>,i64)->Vec<i64>",
            json!([
            {"inputs":["[2,4,1]","3"],"expected":"[4,3,2,1]"},
            {"inputs":["[8,1]","8"],"expected":"[8,8,1]"},
            {"inputs":["[-4,-2]","-3"],"expected":"[-2,-3,-4]"}]),
            json!([]),
        );
        let holdout = evidence(
            "Append and sort descending",
            "ported(Vec<i64>,i64)->Vec<i64>",
            json!([
            {"inputs":["[]","2"],"expected":"[2]"},
            {"inputs":["[3,1,3]","2"],"expected":"[3,3,2,1]"},
            {"inputs":["[0,-1]","3"],"expected":"[3,0,-1]"}]),
            json!([]),
        );
        let r = extract_deep_spec(&Pick, &sample, &holdout).unwrap();
        assert_eq!(r.extraction_mode, "deep_calibrated_catalog");
        assert_eq!(r.cases_checked, 3);
        assert!(!r.execution_authorized);
        assert!(r.candidates_before_selection.unwrap() > r.candidates_after_selection.unwrap());
    }
    #[test]
    fn text_scalar_length_withheld_examples() {
        let e = evidence(
            "Count Unicode scalar values",
            "ported(&str)->usize",
            json!([
            {"inputs":[""],"expected":"0"},{"inputs":["a b"],"expected":"3"},{"inputs":["\u{e9}\u{1f642}"],"expected":"2"}]),
            json!([]),
        );
        let r = extract_reference_spec(
            &Proposer(json!({"kind":"unary","op":"length","value":{"kind":"input","index":0}})),
            &e,
        )
        .unwrap();
        assert_eq!(r.cases_checked, 3);
        assert!(
            r.evidence_matches
                && !r.execution_authorized
                && !r.specification_independently_verified
        );
    }
    #[test]
    fn list_sort_and_wrong_proposal_rejected() {
        let e = evidence(
            "Sort integers ascending",
            "ported(Vec<i64>)->Vec<i64>",
            json!([
            {"inputs":["[]"],"expected":"[]"},{"inputs":["[3,1,3]"],"expected":"[1,3,3]"},{"inputs":["[0,-2,1]"],"expected":"[-2,0,1]"}]),
            json!([]),
        );
        let expr =
            |op| Proposer(json!({"kind":"unary","op":op,"value":{"kind":"input","index":0}}));
        assert!(
            extract_reference_spec(&expr("sort"), &e)
                .unwrap()
                .evidence_matches
        );
        assert!(extract_reference_spec(&expr("reverse"), &e).is_err());
    }
    #[test]
    fn state_transition_replays_evolving_state_and_rejects_wrong_transition() {
        let e = evidence(
            "Append an integer to the queue",
            "step(Vec<i64>,i64)->Vec<i64>",
            json!([]),
            json!([
            {"initial":"[]","steps":[{"inputs":["2"],"expected_state":"[2]"},{"inputs":["-1"],"expected_state":"[2,-1]"}]},
            {"initial":"[7]","steps":[{"inputs":["7"],"expected_state":"[7,7]"},{"inputs":["0"],"expected_state":"[7,7,0]"}]}]),
        );
        let r=extract_reference_spec(&Proposer(json!({"kind":"binary","op":"push","left":{"kind":"input","index":0},"right":{"kind":"input","index":1}})),&e).unwrap();
        assert_eq!(r.transition_steps_checked, 4);
        assert!(r.evidence_matches);
        assert!(extract_reference_spec(&Proposer(json!({"kind":"input","index":0})), &e).is_err());
    }
    #[test]
    fn ambiguity_and_unsupported_nodes_never_authorize_execution() {
        struct Ambiguous;
        impl CompositionModel for Ambiguous {
            fn complete(&self, _: &str, _: &Value) -> Result<String, String> {
                Ok(r#"{"expression":null,"uncertainties":["Unspecified ordering"]}"#.into())
            }
        }
        let e = evidence(
            "Reorder values",
            "ported(Vec<i64>)->Vec<i64>",
            json!([
            {"inputs":["[]"],"expected":"[]"},{"inputs":["[2,1]"],"expected":"[1,2]"},{"inputs":["[0]"],"expected":"[0]"}]),
            json!([]),
        );
        let r = extract_reference_spec(&Ambiguous, &e).unwrap();
        assert!(!r.evidence_matches && !r.execution_authorized);
        assert!(
            extract_reference_spec(&Proposer(json!({"kind":"code","source":"panic!()"})), &e)
                .is_err()
        );
    }
}
