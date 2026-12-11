//! Compile a bounded, caller-supplied formal model into advisory application
//! contracts. The existing verifier remains the only execution authority.
use crate::reference_contract::{
    Expr, Scalar, Type, evaluate, expression_type, parse_scalar, scalar_type,
};
use composer_integration::{
    ApplicationConcurrentCall, ApplicationServiceSession, ApplicationSqliteContract,
    ApplicationStateTrace, ApplicationStateTransition, PolyglotContractCase,
    validate_application_state_traces,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    group_sizes: Vec<usize>,
    state_fields: Vec<Field>,
    rules: Vec<Rule>,
    traces: Vec<Trace>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Field {
    name: String,
    ty: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    group_index: usize,
    component_index: usize,
    #[serde(default)]
    concurrent: bool,
    operation_fields: Vec<Field>,
    updates: BTreeMap<String, Expr>,
    result_type: String,
    result: Expr,
    #[serde(default)]
    database_additions: BTreeMap<String, Expr>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Trace {
    initial_state: Value,
    transitions: Vec<Call>,
    database: Option<Database>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Call {
    group_index: usize,
    component_index: usize,
    operation: Value,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Concurrent {
    group_index: usize,
    component_index: usize,
    state: Value,
    operation: Value,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Database {
    python_image_id: String,
    #[serde(default)]
    concurrent_calls: Vec<Concurrent>,
    #[serde(default)]
    persistent_sessions: Vec<Session>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Session {
    group_index: usize,
    component_index: usize,
    requests: Vec<SessionRequest>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SessionRequest {
    state: Value,
    operation: Value,
    #[serde(default)]
    concurrent: bool,
}

#[derive(Debug, Serialize)]
pub struct ApplicationContractDraft {
    pub model_sha256: String,
    pub state_traces: Vec<ApplicationStateTrace>,
    pub transitions_derived: usize,
    pub concurrent_calls_derived: usize,
    pub persistent_requests_derived: usize,
    pub database_contracts_derived: usize,
    pub execution_authorized: bool,
    pub independently_verified: bool,
    pub assurance: &'static str,
}

fn key_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}
fn fields_valid(fields: &[Field]) -> Result<Vec<Type>, String> {
    let mut names = BTreeSet::new();
    fields
        .iter()
        .map(|f| {
            if !key_ok(&f.name) || !names.insert(&f.name) || f.ty == "&str" {
                return Err("invalid or duplicate application field".into());
            }
            scalar_type(&f.ty)
        })
        .collect()
}
fn typed_value(value: &Value, ty: &str) -> Result<Scalar, String> {
    let text = match scalar_type(ty)? {
        Type::Text => value.as_str().ok_or("expected JSON string")?.to_owned(),
        Type::Boolean if value.is_boolean() => value.to_string(),
        Type::Integer if value.is_i64() || value.is_u64() => value.to_string(),
        Type::List if value.is_array() => value.to_string(),
        _ => return Err("JSON value differs from declared type".into()),
    };
    parse_scalar(&text, ty)
}
fn json_value(value: Scalar, ty: &str) -> Result<Value, String> {
    let text = value.text();
    if parse_scalar(&text, ty)? != value {
        return Err("result exceeds declared field type".into());
    }
    if scalar_type(ty)? == Type::Text {
        Ok(json!(text))
    } else {
        serde_json::from_str(&text).map_err(|_| "invalid result JSON".into())
    }
}
fn read_fields(value: &Value, fields: &[Field]) -> Result<Vec<Scalar>, String> {
    let obj = value.as_object().ok_or("expected exact JSON object")?;
    if obj.len() != fields.len() {
        return Err("application object field count differs".into());
    }
    fields
        .iter()
        .map(|f| typed_value(obj.get(&f.name).ok_or("missing application field")?, &f.ty))
        .collect()
}
fn verify_type(expr: &Expr, types: &[Type], expected: Type) -> Result<(), String> {
    if expression_type(expr, types, 0, &mut 0)? != expected {
        return Err("application expression type mismatch".into());
    }
    Ok(())
}
fn run_rule(
    rule: &Rule,
    fields: &[Field],
    state: &Value,
    operation: &Value,
    rows: Option<&mut BTreeMap<String, i64>>,
) -> Result<(Value, Value), String> {
    let mut inputs = read_fields(state, fields)?;
    inputs.extend(read_fields(operation, &rule.operation_fields)?);
    let mut next = state.as_object().ok_or("expected state object")?.clone();
    // All assignments observe the pre-transition snapshot, never partial writes.
    for (field, expr) in &rule.updates {
        let ty = &fields
            .iter()
            .find(|f| f.name == *field)
            .ok_or("unknown updated field")?
            .ty;
        next.insert(field.clone(), json_value(evaluate(expr, &inputs)?, ty)?);
    }
    let result = json_value(evaluate(&rule.result, &inputs)?, &rule.result_type)?;
    if !rule.database_additions.is_empty() {
        let rows = rows.ok_or("database effects require a disposable database contract")?;
        for (key, expr) in &rule.database_additions {
            let Scalar::Integer(delta) = evaluate(expr, &inputs)? else {
                return Err("database delta must be integer".into());
            };
            let delta = i64::try_from(delta).map_err(|_| "database delta exceeds i64")?;
            let row = rows.entry(key.clone()).or_default();
            *row = row.checked_add(delta).ok_or("database row overflow")?;
            if rows.len() > 256 {
                return Err("database row bound exceeded".into());
            }
        }
    }
    Ok((Value::Object(next), result))
}

// Check the extremes of every possible interleaving before summing effects.
// This conservative bound also rejects overflow in an order that the fixture
// might not actually schedule. No worker reads another worker's delta.
fn merge_concurrent_deltas(
    rows: &mut BTreeMap<String, i64>,
    deltas: &[BTreeMap<String, i64>],
) -> Result<(), String> {
    let mut extrema = BTreeMap::<String, (i128, i128)>::new();
    for delta in deltas {
        for (key, value) in delta {
            let (lo, hi) = extrema.entry(key.clone()).or_default();
            if *value < 0 {
                *lo += i128::from(*value);
            } else {
                *hi += i128::from(*value);
            }
        }
    }
    for (key, (lo, hi)) in extrema {
        let base = i128::from(*rows.get(&key).unwrap_or(&0));
        if i64::try_from(base + lo).is_err() || i64::try_from(base + hi).is_err() {
            return Err("database row may overflow under concurrent interleaving".into());
        }
        rows.insert(
            key,
            i64::try_from(base + lo + hi).map_err(|_| "database row overflow")?,
        );
    }
    if rows.len() > 256 {
        return Err("database row bound exceeded".into());
    }
    Ok(())
}

pub fn derive_application_contract(bytes: &[u8]) -> Result<ApplicationContractDraft, String> {
    if bytes.len() > 131072 {
        return Err("application specification exceeds byte bound".into());
    }
    let m: Model =
        serde_json::from_slice(bytes).map_err(|_| "invalid application specification schema")?;
    if !(2..=16).contains(&m.group_sizes.len())
        || m.group_sizes.iter().any(|n| !(1..=8).contains(n))
        || m.group_sizes.iter().sum::<usize>() > 16
        || !(1..=8).contains(&m.state_fields.len())
        || !(1..=32).contains(&m.rules.len())
        || !(1..=4).contains(&m.traces.len())
    {
        return Err("application specification exceeds structural bounds".into());
    }
    let state_types = fields_valid(&m.state_fields)?;
    let mut rules = BTreeMap::new();
    for r in &m.rules {
        if m.group_sizes
            .get(r.group_index)
            .is_none_or(|n| r.component_index >= *n)
            || r.operation_fields.len() + m.state_fields.len() > 8
            || r.database_additions.len() > 16
            || r.updates.len() > m.state_fields.len()
            || rules
                .insert((r.group_index, r.component_index, r.concurrent), r)
                .is_some()
        {
            return Err("invalid or duplicate application rule".into());
        }
        let mut types = state_types.clone();
        types.extend(fields_valid(&r.operation_fields)?);
        for (field, expr) in &r.updates {
            let i = m
                .state_fields
                .iter()
                .position(|f| f.name == *field)
                .ok_or("unknown updated state field")?;
            verify_type(expr, &types, state_types[i])?;
        }
        verify_type(&r.result, &types, scalar_type(&r.result_type)?)?;
        for (key, expr) in &r.database_additions {
            if !key_ok(key) {
                return Err("invalid database key".into());
            }
            verify_type(expr, &types, Type::Integer)?;
        }
    }
    let mut derived = Vec::new();
    let (mut steps, mut calls, mut databases, mut requests) = (0, 0, 0, 0);
    for t in &m.traces {
        if !(2..=16).contains(&t.transitions.len()) {
            return Err("invalid trace length".into());
        }
        read_fields(&t.initial_state, &m.state_fields)?;
        let mut state = t.initial_state.clone();
        let mut transitions = Vec::new();
        let mut rows = BTreeMap::new();
        for call in &t.transitions {
            let r = rules
                .get(&(call.group_index, call.component_index, false))
                .ok_or("missing sequential route rule")?;
            let (next, result) = run_rule(
                r,
                &m.state_fields,
                &state,
                &call.operation,
                t.database.as_ref().map(|_| &mut rows),
            )?;
            transitions.push(ApplicationStateTransition {
                group_index: call.group_index,
                component_index: call.component_index,
                operation: call.operation.clone(),
                expected_state: next.clone(),
                expected_result: result,
            });
            state = next;
            steps += 1;
        }
        let database = if let Some(db) = &t.database {
            if !matches!(db.concurrent_calls.len(), 0 | 2) {
                return Err("database batch requires zero or two calls".into());
            }
            if !db.persistent_sessions.is_empty()
                && (!db.concurrent_calls.is_empty() || db.persistent_sessions.len() != 2)
            {
                return Err(
                    "persistent mode requires two sessions and no one-shot concurrent calls".into(),
                );
            }
            let mut concurrent_calls = Vec::new();
            let mut concurrent_deltas = Vec::new();
            // Each request has an explicit immutable snapshot. Only additive
            // database effects commute; no assumptions about other effects.
            for call in &db.concurrent_calls {
                let r = rules
                    .get(&(call.group_index, call.component_index, true))
                    .ok_or("missing concurrent route rule")?;
                let mut delta = BTreeMap::new();
                let (next, result) = run_rule(
                    r,
                    &m.state_fields,
                    &call.state,
                    &call.operation,
                    Some(&mut delta),
                )?;
                concurrent_deltas.push(delta);
                concurrent_calls.push(ApplicationConcurrentCall {
                    group_index: call.group_index,
                    component_index: call.component_index,
                    input: json!({"state":call.state,"operation":call.operation}),
                    expected_output: json!({"state":next,"result":result}),
                });
                calls += 1;
            }
            let mut persistent_sessions = Vec::new();
            for session in &db.persistent_sessions {
                if !(2..=4).contains(&session.requests.len()) {
                    return Err("persistent session requires 2-4 requests".into());
                }
                let mut cases = Vec::new();
                for (index, request) in session.requests.iter().enumerate() {
                    let rule = rules
                        .get(&(
                            session.group_index,
                            session.component_index,
                            request.concurrent,
                        ))
                        .ok_or("missing session route rule")?;
                    let mut delta = BTreeMap::new();
                    let (next, result) = run_rule(
                        rule,
                        &m.state_fields,
                        &request.state,
                        &request.operation,
                        Some(&mut delta),
                    )?;
                    concurrent_deltas.push(delta);
                    cases.push(PolyglotContractCase {
                        input:json!({"state":request.state,"operation":request.operation}),
                        expected_output:json!({"state":next,"result":result,"session_count":index+1}),
                    });
                    requests += 1;
                }
                persistent_sessions.push(ApplicationServiceSession {
                    group_index: session.group_index,
                    component_index: session.component_index,
                    requests: cases,
                });
            }
            merge_concurrent_deltas(&mut rows, &concurrent_deltas)?;
            databases += 1;
            Some(ApplicationSqliteContract {
                python_image_id: db.python_image_id.clone(),
                expected_rows: rows,
                concurrent_calls,
                persistent_sessions,
                service_request_waves: Vec::new(),
                private_service_network: false,
                postgres: None,
            })
        } else {
            None
        };
        if steps + calls + requests > 32 {
            return Err("application transition budget exceeded".into());
        }
        derived.push(ApplicationStateTrace {
            initial_state: t.initial_state.clone(),
            transitions,
            database,
        });
    }
    validate_application_state_traces(&m.group_sizes, &derived).map_err(|e| e.to_string())?;
    Ok(ApplicationContractDraft {
        model_sha256: format!("{:x}", Sha256::digest(bytes)),
        state_traces: derived,
        transitions_derived: steps,
        concurrent_calls_derived: calls,
        persistent_requests_derived: requests,
        database_contracts_derived: databases,
        execution_authorized: false,
        independently_verified: false,
        assurance: "caller_formal_model_derived_draft_not_independent_application_verification",
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelRequest {
    requirement: String,
    group_sizes: Vec<usize>,
    state_fields: Vec<Field>,
    rules: Vec<RuleIntent>,
    traces: Vec<Trace>,
    acceptance: Vec<ApplicationStateTrace>,
    #[serde(default)]
    calibration: Vec<RouteCalibration>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RouteCalibration {
    group_index: usize,
    component_index: usize,
    #[serde(default)]
    concurrent: bool,
    samples: Vec<CalibrationSample>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CalibrationSample {
    pub(crate) state: Value,
    pub(crate) operation: Value,
    pub(crate) expected_state: Value,
    pub(crate) expected_result: Value,
    pub(crate) expected_database_additions: BTreeMap<String, i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleIntent {
    group_index: usize,
    component_index: usize,
    #[serde(default)]
    concurrent: bool,
    operation_fields: Vec<Field>,
    updates: BTreeMap<String, String>,
    result_type: String,
    result: String,
    #[serde(default)]
    database_additions: BTreeMap<String, String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpressionChoice {
    choice: Option<String>,
    uncertainties: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct ExtractedApplicationModel {
    pub formal_model: Value,
    pub contract: ApplicationContractDraft,
    pub acceptance_sha256: String,
    pub model_selections: usize,
    pub calibration_sha256: Option<String>,
    pub calibration_observations: usize,
    pub evidence_matches: bool,
    pub execution_authorized: bool,
    pub independently_verified: bool,
    pub assurance: &'static str,
}

fn canonical_primitive(expression: &Value) -> String {
    let mut e = expression.clone();
    if e["kind"] == "binary"
        && matches!(
            e["op"].as_str(),
            Some("add" | "mul" | "eq" | "ne" | "and" | "or")
        )
        && e["left"]["kind"] == "input"
        && e["right"]["kind"] == "input"
    {
        // Preserve lexicographic ordering of the serialized operands.
        let left_key = e["left"].to_string();
        let right_key = e["right"].to_string();
        if left_key > right_key {
            let left = e["left"].clone();
            e["left"] = e["right"].clone();
            e["right"] = left;
        }
    }
    e.to_string()
}

fn unique_calibrated_primitive(candidates: Vec<Value>) -> Result<Vec<Value>, String> {
    let mut distinct = BTreeMap::new();
    for c in candidates {
        distinct
            .entry(canonical_primitive(&c["expression"]))
            .or_insert(c);
    }
    if distinct.len() != 1 {
        return Err(format!(
            "application calibration leaves {} distinct expressions; provide discriminating independent observations",
            distinct.len()
        ));
    }
    Ok(distinct.into_values().collect())
}

/// Assemble a formal application model from natural-language effect descriptions
/// and a caller-owned typed layout. No model receives trace inputs or outputs.
/// No evidence-guided retries or candidate execution.
pub fn extract_application_model(
    model: &dyn crate::CompositionModel,
    bytes: &[u8],
) -> Result<ExtractedApplicationModel, String> {
    use crate::{
        contract_draft::clean,
        spec_extract::{CATALOG_SYSTEM, typed_catalog},
    };
    if bytes.len() > 262144 {
        return Err("application extraction input exceeds bound".into());
    }
    let request: ModelRequest =
        serde_json::from_slice(bytes).map_err(|_| "invalid application extraction schema")?;
    if !clean(&request.requirement, 4096)
        || !(2..=16).contains(&request.group_sizes.len())
        || request.group_sizes.iter().any(|n| !(1..=8).contains(n))
        || request.group_sizes.iter().sum::<usize>() > 16
        || !(1..=4).contains(&request.state_fields.len())
        || !(1..=16).contains(&request.rules.len())
        || !(1..=4).contains(&request.traces.len())
        || request.traces.len() != request.acceptance.len()
    {
        return Err("application extraction layout exceeds bounds".into());
    }
    validate_application_state_traces(&request.group_sizes, &request.acceptance)
        .map_err(|e| e.to_string())?;
    let state_types = fields_valid(&request.state_fields)?;
    let mut routes = BTreeSet::new();
    let mut effects = 0usize;
    // Preflight all names, types, and selection budgets before provider access.
    for rule in &request.rules {
        if request
            .group_sizes
            .get(rule.group_index)
            .is_none_or(|n| rule.component_index >= *n)
            || !routes.insert((rule.group_index, rule.component_index, rule.concurrent))
            || rule.operation_fields.len() + state_types.len() > 4
            || rule.updates.len() > state_types.len()
            || rule.database_additions.len() > 8
            || !clean(&rule.result, 512)
        {
            return Err("invalid application extraction route or result description".into());
        }
        fields_valid(&rule.operation_fields)?;
        scalar_type(&rule.result_type)?;
        for (name, description) in &rule.updates {
            if !request.state_fields.iter().any(|f| f.name == *name) || !clean(description, 512) {
                return Err("invalid state effect description".into());
            }
        }
        for (name, description) in &rule.database_additions {
            if !key_ok(name) || !clean(description, 512) {
                return Err("invalid database effect description".into());
            }
        }
        effects += 1 + rule.updates.len() + rule.database_additions.len();
    }
    if effects > 24 {
        return Err("application extraction exceeds 24 expression selections".into());
    }

    // Calibration is separate caller evidence, never inferred from the final
    // oracle. Reject any repeated route/state/operation observation.
    let key = |g: usize, c: usize, state: &Value, operation: &Value| {
        json!([g, c, state, operation]).to_string()
    };
    let mut holdout = BTreeSet::new();
    for trace in &request.acceptance {
        let mut state = &trace.initial_state;
        for step in &trace.transitions {
            holdout.insert(key(
                step.group_index,
                step.component_index,
                state,
                &step.operation,
            ));
            state = &step.expected_state;
        }
        if let Some(db) = &trace.database {
            for call in &db.concurrent_calls {
                holdout.insert(key(
                    call.group_index,
                    call.component_index,
                    &call.input["state"],
                    &call.input["operation"],
                ));
            }
            for session in &db.persistent_sessions {
                for call in &session.requests {
                    holdout.insert(key(
                        session.group_index,
                        session.component_index,
                        &call.input["state"],
                        &call.input["operation"],
                    ));
                }
            }
        }
    }
    let mut calibration = BTreeMap::new();
    let mut observations = 0usize;
    let mut used = BTreeSet::new();
    if !request.calibration.is_empty() {
        for sample_set in &request.calibration {
            let route = (
                sample_set.group_index,
                sample_set.component_index,
                sample_set.concurrent,
            );
            let rule = request
                .rules
                .iter()
                .find(|r| (r.group_index, r.component_index, r.concurrent) == route)
                .ok_or("unknown calibration route")?;
            if !(3..=12).contains(&sample_set.samples.len())
                || calibration.insert(route, &sample_set.samples).is_some()
            {
                return Err("invalid or duplicate calibration route".into());
            }
            for sample in &sample_set.samples {
                read_fields(&sample.state, &request.state_fields)?;
                read_fields(&sample.operation, &rule.operation_fields)?;
                read_fields(&sample.expected_state, &request.state_fields)?;
                typed_value(&sample.expected_result, &rule.result_type)?;
                if sample
                    .expected_database_additions
                    .keys()
                    .ne(rule.database_additions.keys())
                {
                    return Err("calibration database keys differ from declared effects".into());
                }
                let k = key(route.0, route.1, &sample.state, &sample.operation);
                if holdout.contains(&k) || !used.insert(k) {
                    return Err(
                        "calibration overlaps acceptance or duplicates an observation".into(),
                    );
                }
                observations += 1;
            }
        }
        if calibration.len() != request.rules.len() || observations > 96 {
            return Err(
                "calibration must cover every route within the 96 observation budget".into(),
            );
        }
    }
    // No candidate can modify routes, field names, input samples, or acceptance.
    let mut compiled_rules = Vec::new();
    let mut selections = 0usize;
    for rule in &request.rules {
        let mut types = state_types.clone();
        types.extend(fields_valid(&rule.operation_fields)?);
        let names = request
            .state_fields
            .iter()
            .chain(&rule.operation_fields)
            .enumerate()
            .map(|(i, f)| format!("input {i}: {} ({})", f.name, f.ty))
            .collect::<Vec<_>>()
            .join(", ");
        let samples = calibration.get(&(rule.group_index, rule.component_index, rule.concurrent));
        let mut choose = |effect: &str,
                          description: &str,
                          ty_name: &str,
                          kind: u8,
                          field: &str|
         -> Result<Value, String> {
            let mut candidates = typed_catalog(&types, scalar_type(ty_name)?, false, false)?;
            if let Some(samples) = samples {
                let filter = |candidates: Vec<Value>| -> Result<Vec<Value>, String> {
                    let mut compatible = Vec::new();
                    for candidate in candidates {
                        let expr: Expr = serde_json::from_value(candidate["expression"].clone())
                            .map_err(|_| "invalid internal expression")?;
                        let mut matches = true;
                        for sample in *samples {
                            let mut args = read_fields(&sample.state, &request.state_fields)?;
                            args.extend(read_fields(&sample.operation, &rule.operation_fields)?);
                            let expected = match kind {
                                0 => typed_value(&sample.expected_state[field], ty_name)?,
                                1 => typed_value(&sample.expected_result, ty_name)?,
                                _ => Scalar::Integer(i128::from(
                                    *sample
                                        .expected_database_additions
                                        .get(field)
                                        .ok_or("missing calibration row delta")?,
                                )),
                            };
                            if evaluate(&expr, &args).ok().as_ref() != Some(&expected) {
                                matches = false;
                                break;
                            }
                        }
                        if matches {
                            compatible.push(candidate);
                        }
                    }
                    Ok(compatible)
                };
                let mut compatible = filter(candidates)?;
                if compatible.is_empty() {
                    compatible =
                        filter(typed_catalog(&types, scalar_type(ty_name)?, true, false)?)?;
                }
                if compatible.is_empty() {
                    compatible = filter(crate::spec_extract::deep_catalog(
                        &types,
                        scalar_type(ty_name)?,
                        false,
                    )?)?;
                }
                candidates = unique_calibrated_primitive(compatible)?;
            }
            let descriptions = candidates
                .iter()
                .map(|c| json!({"id":c["id"],"behavior":c["behavior"]}))
                .collect::<Vec<_>>();
            let requirement = format!(
                "Application: {}. Route group {}, component {}, concurrent rule {}. Effect {}: {}. Inputs: {}.",
                request.requirement,
                rule.group_index,
                rule.component_index,
                rule.concurrent,
                effect,
                description,
                names
            );
            let raw=model.complete(CATALOG_SYSTEM,&json!({"requirement":requirement,"signature":names,"mode":"application_effect","candidates":descriptions}))?;
            if raw.len() > 32768 {
                return Err("application expression proposal exceeds bound".into());
            }
            let choice: ExpressionChoice = serde_json::from_str(&raw)
                .map_err(|_| "invalid application expression proposal")?;
            if !choice.uncertainties.is_empty() {
                return Err("application effect remains uncertain".into());
            }
            let id = choice.choice.ok_or("application effect unsupported")?;
            let c = candidates
                .iter()
                .find(|c| c["id"].as_str() == Some(id.as_str()))
                .ok_or("unknown application expression ID")?;
            selections += 1;
            Ok(c["expression"].clone())
        };
        let mut updates = BTreeMap::new();
        for (name, description) in &rule.updates {
            let i = request
                .state_fields
                .iter()
                .position(|f| f.name == *name)
                .ok_or("unknown state field")?;
            updates.insert(
                name.clone(),
                choose(
                    &format!("next state field {name}"),
                    description,
                    &request.state_fields[i].ty,
                    0,
                    name,
                )?,
            );
        }
        let result = choose("returned result", &rule.result, &rule.result_type, 1, "")?;
        let mut additions = BTreeMap::new();
        for (name, description) in &rule.database_additions {
            additions.insert(
                name.clone(),
                choose(
                    &format!("database row {name} additive delta"),
                    description,
                    "i64",
                    2,
                    name,
                )?,
            );
        }
        compiled_rules.push(json!({"group_index":rule.group_index,"component_index":rule.component_index,"concurrent":rule.concurrent,
            "operation_fields":rule.operation_fields,"updates":updates,"result_type":rule.result_type,"result":result,"database_additions":additions}));
    }
    let formal_model = json!({"group_sizes":request.group_sizes,"state_fields":request.state_fields,"rules":compiled_rules,"traces":request.traces});
    let contract = derive_application_contract(
        &serde_json::to_vec(&formal_model).map_err(|_| "formal model serialization failed")?,
    )?;
    let oracle =
        serde_json::to_value(&request.acceptance).map_err(|_| "acceptance serialization failed")?;
    if serde_json::to_value(&contract.state_traces).map_err(|_| "contract serialization failed")?
        != oracle
    {
        return Err("withheld application acceptance rejected the extracted formal model".into());
    }
    Ok(ExtractedApplicationModel {
        formal_model,
        contract,
        acceptance_sha256: format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&oracle).map_err(|_| "acceptance hash failed")?)
        ),
        model_selections: selections,
        calibration_sha256: if request.calibration.is_empty() {
            None
        } else {
            Some(format!(
                "{:x}",
                Sha256::digest(
                    serde_json::to_vec(&request.calibration)
                        .map_err(|_| "calibration hash failed")?
                )
            ))
        },
        calibration_observations: observations,
        evidence_matches: true,
        execution_authorized: false,
        independently_verified: false,
        assurance: "bounded_model_selected_application_effects_match_caller_evidence_only",
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    fn input(index: usize) -> Value {
        json!({"kind":"input","index":index})
    }
    fn integer(value: i64) -> Value {
        json!({"kind":"integer","value":value})
    }
    fn binary(op: &str, l: Value, r: Value) -> Value {
        json!({"kind":"binary","op":op,"left":l,"right":r})
    }
    fn rule(g: usize, c: usize, concurrent: bool) -> Value {
        let next = binary("add", input(0), input(1));
        let mut additions = json!({"value":input(1)});
        if concurrent {
            additions[if g == 1 { "python-ready" } else { "node-ready" }] = integer(1);
        }
        json!({"group_index":g,"component_index":c,"concurrent":concurrent,
            "operation_fields":if concurrent {json!([{"name":"delta","ty":"i64"},{"name":"concurrent","ty":"bool"}])}else{json!([{"name":"delta","ty":"i64"}])},
            "updates":{"value":next},"result_type":"i64","result":next,"database_additions":additions})
    }
    /// Matches the pre-existing independently authored live SQLite oracle;
    /// never derive or modify that oracle from this specification.
    pub(crate) fn concurrent_fixture_model(image: &str) -> Value {
        let calls = [(0, 0, 2), (1, 1, 3), (0, 1, 1), (1, 0, 3), (0, 0, -2)]
            .into_iter()
            .map(|(g, c, d)| json!({"group_index":g,"component_index":c,"operation":{"delta":d}}))
            .collect::<Vec<_>>();
        let concurrent=[(1,0),(0,1)].into_iter().map(|(g,c)|json!({"group_index":g,"component_index":c,"state":{"value":0},"operation":{"delta":3,"concurrent":true}})).collect::<Vec<_>>();
        json!({"group_sizes":[2,2],"state_fields":[{"name":"value","ty":"i64"}],
            "rules":[rule(0,0,false),rule(0,1,false),rule(1,0,false),rule(1,1,false),rule(1,0,true),rule(0,1,true)],
            "traces":[{"initial_state":{"value":0},"transitions":calls,"database":{"python_image_id":image,"concurrent_calls":concurrent}}]})
    }
    pub(crate) fn persistent_fixture_model(image: &str) -> Value {
        let mut model = concurrent_fixture_model(image);
        let db = &mut model["traces"][0]["database"];
        db["concurrent_calls"] = json!([]);
        db["persistent_sessions"]=json!([(1,0),(0,1)].into_iter().map(|(g,c)|json!({"group_index":g,"component_index":c,"requests":[
            {"state":{"value":0},"operation":{"delta":3,"concurrent":true},"concurrent":true},
            {"state":{"value":3},"operation":{"delta":2}}
        ]})).collect::<Vec<_>>());
        model
    }
    #[test]
    fn derives_two_persistent_sessions_and_per_worker_counts() {
        let image = format!("sha256:{}", "a".repeat(64));
        let r = derive_application_contract(
            &serde_json::to_vec(&persistent_fixture_model(&image)).unwrap(),
        )
        .unwrap();
        let db = r.state_traces[0].database.as_ref().unwrap();
        assert_eq!(r.persistent_requests_derived, 4);
        assert_eq!(db.expected_rows["value"], 17);
        assert_eq!(db.persistent_sessions.len(), 2);
        for session in &db.persistent_sessions {
            assert_eq!(
                session.requests[0].expected_output,
                json!({"state":{"value":3},"result":3,"session_count":1})
            );
            assert_eq!(
                session.requests[1].expected_output,
                json!({"state":{"value":5},"result":5,"session_count":2})
            );
        }
        assert!(!r.execution_authorized && !r.independently_verified);
        let mut rows = BTreeMap::from([("a".into(), i64::MAX)]);
        assert!(
            merge_concurrent_deltas(
                &mut rows,
                &[
                    BTreeMap::from([("a".into(), -1)]),
                    BTreeMap::from([("a".into(), 1)])
                ]
            )
            .is_err()
        );
    }
    #[test]
    fn model_selects_application_effects_without_receiving_oracle() {
        struct Pick(bool);
        impl crate::CompositionModel for Pick {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                assert_eq!(system, crate::spec_extract::CATALOG_SYSTEM);
                assert_eq!(input.as_object().unwrap().len(), 4);
                assert!(input.get("traces").is_none() && input.get("acceptance").is_none());
                let cs = input["candidates"].as_array().unwrap();
                assert!(cs.iter().all(|c| c.get("expression").is_none()));
                let id = if self.0 {
                    cs.iter()
                        .find(|c| c["behavior"].as_str() == Some("add: input 0, input 1"))
                        .unwrap()["id"]
                        .clone()
                } else {
                    cs[0]["id"].clone()
                };
                Ok(json!({"choice":id,"uncertainties":[]}).to_string())
            }
        }
        let rules=[0,1].into_iter().map(|g|json!({"group_index":g,"component_index":0,
            "operation_fields":[{"name":"delta","ty":"i64"}],"updates":{"value":"Add delta to current value"},
            "result_type":"i64","result":"Return current value plus delta"})).collect::<Vec<_>>();
        let operations = [(0, 2, 2), (1, 3, 5), (0, -1, 4)];
        let traces = vec![
            json!({"initial_state":{"value":0},"transitions":operations.iter().map(|(g,d,_)|json!({"group_index":g,"component_index":0,"operation":{"delta":d}})).collect::<Vec<_>>()}),
        ];
        let acceptance = vec![
            json!({"initial_state":{"value":0},"transitions":operations.iter().map(|(g,d,e)|json!({"group_index":g,"component_index":0,"operation":{"delta":d},"expected_state":{"value":e},"expected_result":e})).collect::<Vec<_>>()}),
        ];
        let bytes=serde_json::to_vec(&json!({"requirement":"Two components update a shared running value by addition","group_sizes":[1,1],"state_fields":[{"name":"value","ty":"i64"}],"rules":rules,"traces":traces,"acceptance":acceptance})).unwrap();
        let report = extract_application_model(&Pick(true), &bytes).unwrap();
        assert_eq!(report.model_selections, 4);
        assert!(
            report.evidence_matches
                && !report.execution_authorized
                && !report.independently_verified
        );
        assert!(
            extract_application_model(&Pick(false), &bytes)
                .unwrap_err()
                .contains("withheld application acceptance")
        );
        let mut calibrated: Value = serde_json::from_slice(&bytes).unwrap();
        calibrated["calibration"]=json!([0,1].into_iter().map(|g|json!({"group_index":g,"component_index":0,"samples":[
            {"state":{"value":8},"operation":{"delta":3},"expected_state":{"value":11},"expected_result":11,"expected_database_additions":{}},
            {"state":{"value":-2},"operation":{"delta":5},"expected_state":{"value":3},"expected_result":3,"expected_database_additions":{}},
            {"state":{"value":4},"operation":{"delta":-6},"expected_state":{"value":-2},"expected_result":-2,"expected_database_additions":{}}
        ]})).collect::<Vec<_>>());
        // Even a first-candidate proposer now selects a behavior-compatible expression.
        let r = extract_application_model(&Pick(false), &serde_json::to_vec(&calibrated).unwrap())
            .unwrap();
        assert_eq!(r.calibration_observations, 6);
        assert!(r.calibration_sha256.is_some());
        calibrated["calibration"][0]["samples"][0]["state"] = json!({"value":0});
        calibrated["calibration"][0]["samples"][0]["operation"] = json!({"delta":2});
        assert!(
            extract_application_model(&Pick(true), &serde_json::to_vec(&calibrated).unwrap())
                .unwrap_err()
                .contains("overlaps")
        );
    }
    #[test]
    fn calibration_refuses_inequivalent_expressions_even_when_samples_agree() {
        let candidates = vec![
            json!({"id":"a","expression":input(1)}),
            json!({"id":"b","expression":binary("rem",input(1),input(0))}),
        ];
        assert!(
            unique_calibrated_primitive(candidates)
                .unwrap_err()
                .contains("2 distinct")
        );
        let equivalent = vec![
            json!({"id":"a","expression":binary("add",input(0),input(1))}),
            json!({"id":"b","expression":binary("add",input(1),input(0))}),
        ];
        assert_eq!(unique_calibrated_primitive(equivalent).unwrap().len(), 1);
    }
    #[test]
    fn application_effects_expand_to_nested_catalog_only_when_primitive_fails() {
        struct Pick;
        impl crate::CompositionModel for Pick {
            fn complete(&self, _: &str, input: &Value) -> Result<String, String> {
                let cs = input["candidates"].as_array().unwrap();
                assert_eq!(cs.len(), 1);
                Ok(json!({"choice":cs[0]["id"],"uncertainties":[]}).to_string())
            }
        }
        let sample = |v: Vec<i64>, n: Vec<i64>| json!({"state":{"items":v},"operation":{},"expected_state":{"items":n},"expected_result":n,"expected_database_additions":{}});
        let rule = |g, desc| json!({"group_index":g,"component_index":0,"operation_fields":[],"updates":{"items":desc},"result_type":"Vec<i64>","result":desc});
        let req = json!({"requirement":"Sort descending then reverse list through two components","group_sizes":[1,1],"state_fields":[{"name":"items","ty":"Vec<i64>"}],
            "rules":[rule(0,"sort descending"),rule(1,"reverse order")],
            "calibration":[{"group_index":0,"component_index":0,"samples":[sample(vec![2,4,1],vec![4,2,1]),sample(vec![-7,5],vec![5,-7]),sample(vec![4,4,8],vec![8,4,4])]},
                           {"group_index":1,"component_index":0,"samples":[sample(vec![1,4,2],vec![2,4,1]),sample(vec![9,1],vec![1,9]),sample(vec![2,2,-3],vec![-3,2,2])]}],
            "traces":[{"initial_state":{"items":[3,1,2]},"transitions":[{"group_index":0,"component_index":0,"operation":{}},{"group_index":1,"component_index":0,"operation":{}},{"group_index":0,"component_index":0,"operation":{}}]}],
            "acceptance":[{"initial_state":{"items":[3,1,2]},"transitions":[{"group_index":0,"component_index":0,"operation":{},"expected_state":{"items":[3,2,1]},"expected_result":[3,2,1]},
            {"group_index":1,"component_index":0,"operation":{},"expected_state":{"items":[1,2,3]},"expected_result":[1,2,3]},
            {"group_index":0,"component_index":0,"operation":{},"expected_state":{"items":[3,2,1]},"expected_result":[3,2,1]}]}]});
        let r = extract_application_model(&Pick, &serde_json::to_vec(&req).unwrap()).unwrap();
        assert_eq!(
            r.formal_model["rules"][0]["updates"]["items"]["op"],
            "reverse"
        );
        assert_eq!(
            r.formal_model["rules"][0]["updates"]["items"]["value"]["op"],
            "sort"
        );
        assert!(r.evidence_matches && !r.execution_authorized);
    }
    #[test]
    fn derives_persisted_rows_and_concurrent_outputs() {
        let image = format!("sha256:{}", "a".repeat(64));
        let spec = concurrent_fixture_model(&image);
        let r = derive_application_contract(&serde_json::to_vec(&spec).unwrap()).unwrap();
        assert_eq!(
            (
                r.transitions_derived,
                r.concurrent_calls_derived,
                r.database_contracts_derived
            ),
            (5, 2, 1)
        );
        assert!(!r.execution_authorized && !r.independently_verified);
        let t = &r.state_traces[0];
        assert_eq!(t.transitions[4].expected_state, json!({"value":7}));
        let db = t.database.as_ref().unwrap();
        assert_eq!(
            db.expected_rows,
            BTreeMap::from([
                ("value".into(), 13),
                ("node-ready".into(), 1),
                ("python-ready".into(), 1)
            ])
        );
        assert_eq!(
            db.concurrent_calls[0].expected_output,
            json!({"state":{"value":3},"result":3})
        );
    }
    #[test]
    fn rejects_unknown_routes_bad_types_and_database_overflow() {
        let image = format!("sha256:{}", "a".repeat(64));
        for change in 0..4 {
            let mut spec = concurrent_fixture_model(&image);
            match change {
                0 => spec["traces"][0]["transitions"][0]["component_index"] = json!(9),
                1 => spec["rules"][0]["updates"]["value"] = json!({"kind":"boolean","value":true}),
                2 => spec["traces"][0]["transitions"][0]["operation"]["delta"] = json!("2"),
                _ => spec["rules"][0]["database_additions"]["value"] = integer(i64::MAX),
            }
            assert!(derive_application_contract(&serde_json::to_vec(&spec).unwrap()).is_err());
        }
    }
    #[test]
    fn nested_updates_read_the_same_pre_transition_snapshot() {
        let mut r = rule(0, 0, false);
        r["database_additions"] = json!({});
        r["updates"] = json!({"value":binary("mul",binary("add",input(0),input(2)),input(1)),"factor":input(0)});
        r["result"] = binary("add", input(0), input(1));
        let rule: Rule = serde_json::from_value(r).unwrap();
        let fields = vec![
            Field {
                name: "value".into(),
                ty: "i64".into(),
            },
            Field {
                name: "factor".into(),
                ty: "i64".into(),
            },
        ];
        let (state, result) = run_rule(
            &rule,
            &fields,
            &json!({"value":2,"factor":3}),
            &json!({"delta":4}),
            None,
        )
        .unwrap();
        assert_eq!(state, json!({"value":18,"factor":2}));
        assert_eq!(result, json!(5));
    }
}
