//! A controlled requirement compiler, not unrestricted language inference.
//! Explicit declarations and expressions are parsed before evidence is read.
use crate::contract_draft::identifier;
use crate::reference_contract::{Expr, expression_type, scalar_type};
use crate::{ApplicationContractDraft, derive_application_contract};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Serialize)]
struct Field {
    name: String,
    ty: String,
}
#[derive(Serialize)]
struct Component {
    name: String,
    group: String,
    operation_fields: Vec<Field>,
    updates: BTreeMap<String, Value>,
    result_type: String,
    result: Value,
    database_additions: BTreeMap<String, Value>,
}
#[derive(Serialize)]
struct Layout {
    state_fields: Vec<Field>,
    components: Vec<Component>,
}

fn name(s: &str) -> Result<String, String> {
    if !identifier(s) {
        return Err("invalid requirement identifier".into());
    }
    Ok(s.into())
}
fn field(s: &str) -> Result<Field, String> {
    let (n, t) = s.split_once(" as ").ok_or("field must be NAME as TYPE")?;
    let ty = match t {
        "integer" => "i64",
        "boolean" => "bool",
        "text" => "String",
        "integer list" => "Vec<i64>",
        _ => return Err("unsupported declared type".into()),
    };
    Ok(Field {
        name: name(n)?,
        ty: ty.into(),
    })
}
fn expression(raw: &str, fields: &[Field], expected: &str) -> Result<Value, String> {
    // JSON literals and function-call notation are deliberately data-only.
    // The existing typed interpreter validates operator names, arity and types.
    fn parse(s: &str, fields: &[Field], depth: usize, count: &mut usize) -> Result<Value, String> {
        *count += 1;
        if depth > 8 || *count > 32 || s.len() > 1024 {
            return Err("requirement expression budget exceeded".into());
        }
        let s = s.trim();
        if let Some(i) = fields.iter().position(|f| f.name == s) {
            return Ok(json!({"kind":"input","index":i}));
        }
        if let Ok(n) = s.parse::<i64>() {
            return Ok(json!({"kind":"integer","value":n}));
        }
        if matches!(s, "true" | "false") {
            return Ok(json!({"kind":"boolean","value":s=="true"}));
        }
        if s.starts_with('"') {
            let text: String = serde_json::from_str(s).map_err(|_| "invalid string literal")?;
            return Ok(json!({"kind":"text","value":text}));
        }
        if s.starts_with('[') {
            let values: Vec<i64> = serde_json::from_str(s).map_err(|_| "invalid list literal")?;
            return Ok(json!({"kind":"list","values":values}));
        }
        let (op, tail) = s.split_once('(').ok_or("unknown expression operand")?;
        let inner = tail.strip_suffix(')').ok_or("unterminated expression")?;
        let mut parts = Vec::new();
        let mut start = 0;
        let mut level = 0i32;
        let mut quoted = false;
        let mut escaped = false;
        for (i, c) in inner.char_indices() {
            if quoted {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    quoted = false;
                }
                continue;
            }
            match c {
                '"' => quoted = true,
                '(' | '[' => level += 1,
                ')' | ']' => {
                    level -= 1;
                    if level < 0 {
                        return Err("unbalanced expression".into());
                    }
                }
                ',' if level == 0 => {
                    parts.push(&inner[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        if quoted || level != 0 {
            return Err("unbalanced expression".into());
        }
        parts.push(&inner[start..]);
        if parts.iter().any(|s| s.trim().is_empty()) || parts.len() > 3 {
            return Err("invalid expression arity".into());
        }
        let args = parts
            .into_iter()
            .map(|p| parse(p, fields, depth + 1, count))
            .collect::<Result<Vec<_>, _>>()?;
        match args.as_slice() {
            [a] => Ok(json!({"kind":"unary","op":op,"value":a})),
            [a, b] => Ok(json!({"kind":"binary","op":op,"left":a,"right":b})),
            [a, b, c] if op == "if" => {
                Ok(json!({"kind":"if","condition":a,"then_value":b,"else_value":c}))
            }
            _ => Err("unsupported expression arity".into()),
        }
    }
    let v = parse(raw, fields, 0, &mut 0)?;
    let expr: Expr = serde_json::from_value(v.clone())
        .map_err(|_| "unsupported requirement expression operator")?;
    let types = fields
        .iter()
        .map(|f| scalar_type(&f.ty))
        .collect::<Result<Vec<_>, _>>()?;
    if expression_type(&expr, &types, 0, &mut 0)? != scalar_type(expected)? {
        return Err("requirement expression type differs from declaration".into());
    }
    Ok(v)
}
fn parse_requirement(requirement: &str) -> Result<Layout, String> {
    parse_requirement_with_minimum(requirement, 2)
}

/// Validate one proposed operation with the same typed compiler, without
/// relaxing the public application compiler's two-component minimum.
pub(crate) fn validate_draft_operation(requirement: &str) -> Result<(), String> {
    let layout = parse_requirement_with_minimum(requirement, 1)?;
    if layout.components.len() != 1 {
        return Err("expected one isolated operation".into());
    }
    Ok(())
}

fn parse_requirement_with_minimum(requirement: &str, minimum: usize) -> Result<Layout, String> {
    if requirement.len() > 8192 || requirement.lines().count() > 128 {
        return Err("requirement exceeds bounds".into());
    }
    let mut lines = requirement
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .peekable();
    let mut state_fields = Vec::new();
    let mut names = BTreeSet::new();
    while let Some(line) = lines.peek() {
        let Some(s) = line.strip_prefix("State ") else {
            break;
        };
        let f = field(
            s.strip_suffix('.')
                .ok_or("state declaration must end with a period")?,
        )?;
        if !names.insert(f.name.clone()) || state_fields.len() >= 4 {
            return Err("duplicate or excessive state field".into());
        }
        state_fields.push(f);
        lines.next();
    }
    if state_fields.is_empty() {
        return Err("requirement needs a state declaration".into());
    }
    let mut components = Vec::new();
    let mut routes = BTreeSet::new();
    while let Some(line) = lines.next() {
        let declaration = line
            .strip_prefix("Component ")
            .and_then(|s| s.strip_suffix('.'))
            .ok_or("expected component declaration")?;
        let (n, group) = match declaration.split_once(" in group ") {
            Some((n, g)) => (name(n)?, name(g)?),
            None => (name(declaration)?, name(declaration)?),
        };
        if !routes.insert(n.clone()) || components.len() >= 8 {
            return Err("duplicate or excessive component".into());
        }
        let mut operation_fields = Vec::new();
        let mut all = state_fields.clone();
        let mut local_names = names.clone();
        while let Some(line) = lines.peek() {
            let Some(s) = line.strip_prefix("Accept ") else {
                break;
            };
            let f = field(
                s.strip_suffix('.')
                    .ok_or("argument declaration must end with a period")?,
            )?;
            if !local_names.insert(f.name.clone()) || all.len() >= 8 {
                return Err("duplicate or excessive argument".into());
            }
            all.push(f.clone());
            operation_fields.push(f);
            lines.next();
        }
        let r = lines
            .next()
            .and_then(|s| s.strip_prefix("Result as "))
            .and_then(|s| s.strip_suffix('.'))
            .ok_or("expected result declaration")?;
        let result_type = field(&format!("result as {r}"))?.ty;
        let mut updates = BTreeMap::new();
        let mut database_additions = BTreeMap::new();
        let mut result = None;
        loop {
            let line = lines.next().ok_or("component missing End.")?;
            if line == "End." {
                break;
            }
            let line = line
                .strip_suffix('.')
                .ok_or("effect must end with a period")?;
            if let Some(s) = line.strip_prefix("Update ") {
                let (n, v) = s.split_once(" to ").ok_or("invalid update clause")?;
                let ty = &state_fields
                    .iter()
                    .find(|f| f.name == n)
                    .ok_or("update targets unknown state field")?
                    .ty;
                if updates
                    .insert(n.to_string(), expression(v, &all, ty)?)
                    .is_some()
                {
                    return Err("duplicate update".into());
                }
            } else if let Some(s) = line.strip_prefix("Add to row ") {
                let (n, v) = s
                    .split_once(" the value ")
                    .ok_or("invalid database clause")?;
                if database_additions
                    .insert(name(n)?, expression(v, &all, "i64")?)
                    .is_some()
                {
                    return Err("duplicate database effect".into());
                }
            } else if let Some(s) = line.strip_prefix("Return ") {
                if result.replace(expression(s, &all, &result_type)?).is_some() {
                    return Err("duplicate return".into());
                }
            } else {
                return Err("unsupported requirement clause".into());
            }
        }
        components.push(Component {
            name: n,
            group,
            operation_fields,
            updates,
            result_type,
            result: result.ok_or("missing return expression")?,
            database_additions,
        });
    }
    if components.len() < minimum {
        return Err(format!("requirement needs at least {minimum} components"));
    }
    Ok(Layout {
        state_fields,
        components,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    traces: Vec<Trace>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Trace {
    initial_state: Value,
    transitions: Vec<Step>,
    database: Option<Database>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    component: String,
    operation: Value,
    expected_state: Value,
    expected_result: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Database {
    python_image_id: String,
    expected_rows: BTreeMap<String, i64>,
}
#[derive(Debug, Serialize)]
pub struct CompiledRequirement {
    pub requirement_sha256: String,
    pub formal_model: Value,
    pub named_routes: BTreeMap<String, (usize, usize)>,
    pub evidence_sha256: String,
    pub contract: ApplicationContractDraft,
    pub evidence_matches: bool,
    pub execution_authorized: bool,
    pub independently_verified: bool,
    pub assurance: &'static str,
}

pub fn compile_application_requirement(
    requirement: &str,
    evidence: &[u8],
) -> Result<CompiledRequirement, String> {
    let layout = parse_requirement(requirement)?;
    if evidence.len() > 131072 {
        return Err("acceptance evidence exceeds bounds".into());
    }
    let e: Evidence =
        serde_json::from_slice(evidence).map_err(|_| "invalid requirement acceptance schema")?;
    let mut rules = Vec::new();
    let mut groups = Vec::<String>::new();
    let mut group_sizes = Vec::<usize>::new();
    let mut named_routes = BTreeMap::new();
    for c in &layout.components {
        let g = if let Some(i) = groups.iter().position(|g| g == &c.group) {
            i
        } else {
            groups.push(c.group.clone());
            group_sizes.push(0);
            groups.len() - 1
        };
        let i = group_sizes[g];
        group_sizes[g] += 1;
        named_routes.insert(c.name.clone(), (g, i));
        rules.push(json!({"group_index":g,"component_index":i,"operation_fields":c.operation_fields,"updates":c.updates,"result_type":c.result_type,"result":c.result,"database_additions":c.database_additions}));
    }
    let mut traces = Vec::new();
    let mut acceptance = Vec::new();
    let mut covered = BTreeSet::new();
    for t in e.traces {
        let mut calls = Vec::new();
        let mut checks = Vec::new();
        for s in t.transitions {
            let &(g, i) = named_routes
                .get(&s.component)
                .ok_or("acceptance references unknown component")?;
            covered.insert((g, i));
            let call = json!({"group_index":g,"component_index":i,"operation":s.operation});
            let mut check = call.clone();
            check["expected_state"] = s.expected_state;
            check["expected_result"] = s.expected_result;
            calls.push(call);
            checks.push(check);
        }
        let database = t
            .database
            .as_ref()
            .map(|d| json!({"python_image_id":d.python_image_id}));
        let expected_db=t.database.as_ref().map(|d|json!({"python_image_id":d.python_image_id,"expected_rows":d.expected_rows,"concurrent_calls":[],"persistent_sessions":[],"service_request_waves":[]}));
        traces
            .push(json!({"initial_state":t.initial_state,"transitions":calls,"database":database}));
        acceptance.push(
            json!({"initial_state":t.initial_state,"transitions":checks,"database":expected_db}),
        );
    }
    if covered.len() != layout.components.len() {
        return Err("acceptance must cover every declared component".into());
    }
    let model = json!({"group_sizes":group_sizes,"state_fields":layout.state_fields,"rules":rules,"traces":traces});
    let contract = derive_application_contract(
        &serde_json::to_vec(&model).map_err(|_| "formal model serialization failed")?,
    )?;
    let oracle: Vec<composer_integration::ApplicationStateTrace> =
        serde_json::from_value(json!(acceptance))
            .map_err(|_| "invalid native acceptance contract")?;
    if serde_json::to_value(&contract.state_traces).map_err(|_| "contract serialization failed")?
        != serde_json::to_value(&oracle).map_err(|_| "oracle serialization failed")?
    {
        return Err("independent acceptance rejects compiled requirement".into());
    }
    Ok(CompiledRequirement {
        requirement_sha256: format!("{:x}", Sha256::digest(requirement.as_bytes())),
        formal_model: model,
        named_routes,
        evidence_sha256: format!("{:x}", Sha256::digest(evidence)),
        contract,
        evidence_matches: true,
        execution_authorized: false,
        independently_verified: false,
        assurance: "controlled_requirement_compiled_and_checked_against_finite_caller_evidence",
    })
}

/// Draft implementation bytes from the requirement alone; acceptance is not an
/// input to source generation. All executable syntax comes from fixed templates.
#[derive(Debug, Serialize)]
pub struct ComponentSourceDraft {
    pub name: String,
    pub group: String,
    pub language: &'static str,
    pub source: String,
    pub sha256: String,
}
#[derive(Debug, Serialize)]
pub struct ApplicationSourceDraft {
    pub requirement_sha256: String,
    pub components: Vec<ComponentSourceDraft>,
    pub execution_authorized: bool,
    pub independently_verified: bool,
    pub assurance: &'static str,
}

const PYTHON_RUNTIME: &str = include_str!("requirement_runtime.py");
fn py_string(s: &str) -> String {
    // Escape every non-ASCII scalar as a Python escape, including supplementary
    // characters; JSON surrogate pairs would not have Python scalar semantics.
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_ascii() && !c.is_control() => out.push(c),
            c => out.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    out.push('"');
    out
}
fn lower_python(e: &Expr) -> String {
    use crate::reference_contract::{Binary, Unary};
    match e {
        Expr::Input { index } => format!("args[{index}]"),
        Expr::Integer { value } => value.to_string(),
        Expr::Boolean { value } => {
            if *value {
                "True".into()
            } else {
                "False".into()
            }
        }
        Expr::Text { value } => py_string(value),
        Expr::List { values } => format!(
            "[{}]",
            values
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        Expr::Unary { op, value } => {
            let a = lower_python(value);
            let body = match op {
                Unary::Neg => format!("-({a})"),
                Unary::Not => format!("not ({a})"),
                Unary::Length => format!("len({a})"),
                Unary::AsciiLower => format!("({a}).translate(ASCII_LOWER)"),
                Unary::Reverse => format!("({a})[::-1]"),
                Unary::Sum => format!("sum({a})"),
                Unary::Sort => format!("sorted({a})"),
            };
            format!("bounded({body})")
        }
        Expr::Binary { op, left, right } => {
            let a = lower_python(left);
            let b = lower_python(right);
            let body = match op {
                Binary::Div => format!("trunc_div({a}, {b})"),
                Binary::Rem => format!("trunc_rem({a}, {b})"),
                Binary::Contains => format!("({b}) in ({a})"),
                Binary::Push => format!("({a}) + [typed({b}, 'i64')]"),
                _ => {
                    let token = match op {
                        Binary::Add | Binary::Concat => "+",
                        Binary::Sub => "-",
                        Binary::Mul => "*",
                        Binary::Eq => "==",
                        Binary::Ne => "!=",
                        Binary::Lt => "<",
                        Binary::Le => "<=",
                        Binary::Gt => ">",
                        Binary::Ge => ">=",
                        Binary::And => "and",
                        Binary::Or => "or",
                        _ => unreachable!("handled above"),
                    };
                    format!("({a}) {token} ({b})")
                }
            };
            format!("bounded({body})")
        }
        Expr::If {
            condition,
            then_value,
            else_value,
        } => format!(
            "({} if {} else {})",
            lower_python(then_value),
            lower_python(condition),
            lower_python(else_value)
        ),
    }
}
fn lower_value(v: &Value) -> Result<String, String> {
    let e: Expr = serde_json::from_value(v.clone()).map_err(|_| "invalid internal expression")?;
    Ok(lower_python(&e))
}
fn field_schema(fields: &[Field]) -> String {
    format!(
        "[{}]",
        fields
            .iter()
            .map(|f| format!("({}, {})", py_string(&f.name), py_string(&f.ty)))
            .collect::<Vec<_>>()
            .join(", ")
    )
}
pub fn draft_application_sources(requirement: &str) -> Result<ApplicationSourceDraft, String> {
    let layout = parse_requirement(requirement)?;
    let mut components = Vec::new();
    for c in &layout.components {
        let mut source = PYTHON_RUNTIME.to_owned();
        source.push_str("\n\ndef transform(request):\n");
        source.push_str("    if type(request) is not dict or set(request) != {'state', 'operation'}:\n        raise ValueError('invalid request envelope')\n");
        source.push_str(&format!("    args = fields(request['state'], {}) + fields(request['operation'], {})\n    next_state = dict(request['state'])\n",field_schema(&layout.state_fields),field_schema(&c.operation_fields)));
        for (key, v) in &c.updates {
            let f = layout
                .state_fields
                .iter()
                .find(|f| f.name == *key)
                .ok_or("unknown state field")?;
            source.push_str(&format!(
                "    next_state[{}] = typed({}, {})\n",
                py_string(key),
                lower_value(v)?,
                py_string(&f.ty)
            ));
        }
        source.push_str(&format!(
            "    result = typed({}, {})\n",
            lower_value(&c.result)?,
            py_string(&c.result_type)
        ));
        if !c.database_additions.is_empty() {
            let deltas = c
                .database_additions
                .iter()
                .map(|(k, v)| {
                    Ok(format!(
                        "({}, typed({}, 'i64'))",
                        py_string(k),
                        lower_value(v)?
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            source.push_str(&format!("    persist([{}])\n", deltas.join(", ")));
        }
        source.push_str("    return {'state': next_state, 'result': result}\n\nif __name__ == '__main__':\n    raw = sys.stdin.buffer.read(65537)\n    if len(raw) > 65536:\n        raise ValueError('request too large')\n    print(json.dumps(transform(json.loads(raw, object_pairs_hook=unique_object)), ensure_ascii=True, separators=(',', ':')))\n");
        components.push(ComponentSourceDraft {
            name: c.name.clone(),
            group: c.group.clone(),
            language: "python",
            sha256: format!("{:x}", Sha256::digest(source.as_bytes())),
            source,
        });
    }
    Ok(ApplicationSourceDraft {
        requirement_sha256: format!("{:x}", Sha256::digest(requirement.as_bytes())),
        components,
        execution_authorized: false,
        independently_verified: false,
        assurance: "deterministic_source_draft_requires_review_and_independent_runtime_acceptance",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const REQ: &str = "State total as integer.\nComponent credit.\nAccept amount as integer.\nAccept enabled as boolean.\nResult as integer.\nUpdate total to if(enabled,add(total,mul(amount,2)),total).\nReturn if(enabled,add(total,mul(amount,2)),total).\nEnd.\nComponent debit.\nAccept amount as integer.\nResult as integer.\nUpdate total to sub(total,amount).\nReturn sub(total,amount).\nEnd.";
    #[test]
    fn compiles_nested_branch_without_calibration_and_rejects_wrong_oracle() {
        let e = json!({"traces":[{"initial_state":{"total":10},"transitions":[
            {"component":"credit","operation":{"amount":3,"enabled":true},"expected_state":{"total":16},"expected_result":16},
            {"component":"debit","operation":{"amount":5},"expected_state":{"total":11},"expected_result":11},
            {"component":"credit","operation":{"amount":99,"enabled":false},"expected_state":{"total":11},"expected_result":11}]}]});
        let report =
            compile_application_requirement(REQ, &serde_json::to_vec(&e).unwrap()).unwrap();
        assert!(
            report.evidence_matches
                && !report.execution_authorized
                && !report.independently_verified
        );
        assert_eq!(report.contract.transitions_derived, 3);
        let mut bad = e;
        bad["traces"][0]["transitions"][0]["expected_result"] = json!(17);
        assert!(compile_application_requirement(REQ, &serde_json::to_vec(&bad).unwrap()).is_err());
    }
    #[test]
    fn source_draft_is_deterministic_and_has_no_acceptance_dependency() {
        let a = draft_application_sources(REQ).unwrap();
        let b = draft_application_sources(REQ).unwrap();
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            serde_json::to_value(&b).unwrap()
        );
        assert_eq!(a.components.len(), 2);
        assert!(!a.execution_authorized && !a.independently_verified);
        assert!(a.components[0].source.contains("args[2]"));
        assert!(!a.components[0].source.contains("eval("));
        assert!(draft_application_sources(&REQ.replace("mul(amount,2)", "exec(amount)")).is_err());
        assert_eq!(py_string("\u{1f642}"), r#""\U0001f642""#);
    }

    #[test]
    #[ignore = "requires immutable Python and Node Docker images"]
    fn live_generated_components_pass_reviewed_polyglot_pipeline() {
        use composer_integration::{
            PolyglotComponent, PolyglotContractCase, PolyglotOptions, PolyglotPipelineCase,
            compose_verified_polyglot,
        };
        use composer_intelligence::{
            CapsuleOptions, SourceLanguage, analyze_repository, create_feature_capsule,
        };
        use std::{fs, path::PathBuf};
        let requirement = "State capacity as integer.\nState reserved as integer.\nComponent reserve.\nAccept units as integer.\nResult as boolean.\nUpdate reserved to if(and(gt(units,0),le(add(reserved,units),capacity)),add(reserved,units),reserved).\nReturn and(gt(units,0),le(add(reserved,units),capacity)).\nEnd.\nComponent release.\nAccept units as integer.\nResult as boolean.\nUpdate reserved to if(and(gt(units,0),le(units,reserved)),sub(reserved,units),reserved).\nReturn and(gt(units,0),le(units,reserved)).\nEnd.";
        let draft = draft_application_sources(requirement).unwrap();
        let root = std::env::temp_dir().join(format!(
            "composer-generated-components-{}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let capsule = |name: &str, file: &str, source: &str| {
            let src = root.join(format!("{name}-source"));
            fs::create_dir(&src).unwrap();
            fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
            fs::write(src.join(file), source).unwrap();
            let graph = analyze_repository(&src).unwrap();
            let seed = graph
                .symbols
                .iter()
                .find(|s| s.name == "transform")
                .unwrap();
            let out = root.join(name);
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: name.into(),
                    description: "Generated component acceptance fixture".into(),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: out.clone(),
                },
            )
            .unwrap();
            out
        };
        let py = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let node = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        let identity = capsule(
            "transport",
            "main.js",
            "const fs=require('fs');\nfunction transform(request){return request;}\nprocess.stdout.write(JSON.stringify(transform(JSON.parse(fs.readFileSync(0,'utf8')))));\n",
        );
        let cases = [
            [
                (4, 3, 7, true),
                (8, 3, 8, false),
                (4, 0, 4, false),
                (4, -1, 4, false),
            ],
            [
                (7, 3, 4, true),
                (2, 3, 2, false),
                (4, 0, 4, false),
                (4, -1, 4, false),
            ],
        ];
        for (i, component) in draft.components.iter().enumerate() {
            let source = capsule(&component.name, "main.py", &component.source);
            let checks=cases[i].iter().map(|(reserved,units,expected,ok)|PolyglotContractCase{input:json!({"state":{"capacity":10,"reserved":reserved},"operation":{"units":units}}),expected_output:json!({"state":{"capacity":10,"reserved":expected},"result":ok})}).collect::<Vec<_>>();
            let pipeline = checks
                .iter()
                .map(|c| PolyglotPipelineCase {
                    input: c.input.clone(),
                    expected_output: c.expected_output.clone(),
                })
                .collect::<Vec<_>>();
            let transport = PolyglotContractCase {
                input: json!({"state":{"capacity":10,"reserved":4},"result":true}),
                expected_output: json!({"state":{"capacity":10,"reserved":4},"result":true}),
            };
            let target = root.join(format!("target-{i}"));
            fs::create_dir(&target).unwrap();
            fs::write(target.join("README.md"), "Fixture target").unwrap();
            let output = root.join(format!("published-{i}"));
            let options = PolyglotOptions {
                components: vec![
                    PolyglotComponent {
                        capsule_root: source,
                        language: SourceLanguage::Python,
                        entrypoint: "main.py".into(),
                        runtime_image_id: py.clone(),
                        contract_cases: checks,
                    },
                    PolyglotComponent {
                        capsule_root: identity.clone(),
                        language: SourceLanguage::JavaScript,
                        entrypoint: "main.js".into(),
                        runtime_image_id: node.clone(),
                        contract_cases: vec![transport],
                    },
                ],
                pipeline_cases: pipeline,
                target_root: target,
                output_root: output.clone(),
                license_reviewed: true,
            };
            let mut bad = options.clone();
            bad.pipeline_cases[0].expected_output = json!({"invalid":true});
            assert!(compose_verified_polyglot(&bad).is_err());
            assert!(!output.exists());
            let result = compose_verified_polyglot(&options).unwrap();
            assert_eq!(result.pipeline_cases_passed, 4);
            assert!(output.is_dir());
            println!(
                "GENERATED_COMPONENT_ACCEPTANCE {} 4/4 plus negative control",
                component.name
            );
        }
    }

    #[test]
    fn refuses_unsupported_clauses_and_types() {
        assert!(parse_requirement(&format!("{REQ}\nIgnore the database.")).is_err());
        assert!(parse_requirement(&REQ.replace("mul(amount,2)", "unknown(amount,2)")).is_err());
        assert!(parse_requirement(&REQ.replace("mul(amount,2)", "concat(amount,2)")).is_err());
        assert!(
            parse_requirement(
                &REQ.replace("Accept amount as integer.", "Accept total as integer.")
            )
            .is_err()
        );
    }
}

#[path = "fullstack.rs"]
mod fullstack;
pub use fullstack::{FullstackDraft, draft_fullstack_application};

#[path = "relational_rules.rs"]
mod relational_rules;
pub(crate) use relational_rules::compile_row_rule;
