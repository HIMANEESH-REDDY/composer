//! Infer a bounded logical application layout; reuse the application contract
//! extractor and verifier, never grant execution or invent source bindings.
use crate::contract_draft::{clean, identifier};
use crate::reference_contract::scalar_type;
use crate::{CompositionModel, ExtractedApplicationModel, extract_application_model};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const SYSTEM: &str = "Infer the logical typed layout of the requested stateful application. Return JSON with state_fields, components, uncertainties. Each state field has name and ty. Each component has name, operation_fields (name and ty), updates (array of name and description), result_type, result (description), database_additions (array of name and description of signed additive row deltas). Use exact field and component names stated in the requirement; use one component per named operation. Supported types: i64, bool, String, Vec<i64>. At most 4 state fields, 2-8 components, 4 total state+operation fields per component. Each effect must describe a primitive operation over the pre-update snapshot. All descriptions, including result, must be nonempty short sentences, never a number or a type name. For a component without extra arguments use operation_fields: []. For no database effects use database_additions: []. Do not invent code, paths, runtime images, credentials, expected outputs, or test cases. If unsupported or ambiguous, use nonempty uncertainties. Otherwise uncertainties is [].";

pub(crate) fn schema() -> Value {
    let field = json!({"type":"object","additionalProperties":false,"required":["name","ty"],"properties":{"name":{"type":"string"},"ty":{"enum":["i64","bool","String","Vec<i64>"]}}});
    let effect = json!({"type":"object","additionalProperties":false,"required":["name","description"],"properties":{"name":{"type":"string"},"description":{"type":"string"}}});
    json!({"type":"object","additionalProperties":false,"required":["state_fields","components","uncertainties"],"properties":{
        "state_fields":{"type":"array","maxItems":4,"items":field},
        "components":{"type":"array","maxItems":8,"items":{"type":"object","additionalProperties":false,"required":["name","operation_fields","updates","result_type","result","database_additions"],"properties":{
            "name":{"type":"string"},"operation_fields":{"type":"array","maxItems":3,"items":field},"updates":{"type":"array","maxItems":4,"items":effect},
            "result_type":{"enum":["i64","bool","String","Vec<i64>"]},"result":{"type":"string"},"database_additions":{"type":"array","maxItems":4,"items":effect}}}},
        "uncertainties":{"type":"array","maxItems":8,"items":{"type":"string"}}}})
}
pub(crate) const HEADER_SYSTEM: &str = "Infer shared persistent logical state fields and the names of application components from the requirement. Return only JSON: state_fields (array of name and ty), components (array of exact component name strings), uncertainties (array of strings). State fields are not operation arguments or results. Use types i64, bool, String, Vec<i64>. 1-4 state fields, 2-8 distinct components. If unsupported, return empty fields and components and nonempty uncertainties.";
pub(crate) const COMPONENT_SYSTEM: &str = "Infer the behavior of the named component only. Return operation_fields (extra event arguments, each name and ty; NEVER repeat shared state fields), updates (one entry for EACH shared state field in the supplied order; null means unchanged, otherwise a short description of its new value), result_type, result (description of returned value), database_additions (array of name and description of signed additive database row deltas; empty if no database), uncertainties. All descriptions read pre-update state and event arguments. Types i64, bool, String, Vec<i64>. Return JSON only. Do not add any extra fields, code, samples or expected outcomes.";

pub(crate) fn header_schema() -> Value {
    let field = json!({"type":"object","additionalProperties":false,"required":["name","ty"],"properties":{"name":{"type":"string"},"ty":{"enum":["i64","bool","String","Vec<i64>"]}}});
    json!({"type":"object","additionalProperties":false,"required":["state_fields","components","uncertainties"],"properties":{"state_fields":{"type":"array","maxItems":4,"items":field},"components":{"type":"array","maxItems":8,"items":{"type":"string"}},"uncertainties":{"type":"array","maxItems":8,"items":{"type":"string"}}}})
}
pub(crate) fn component_schema() -> Value {
    let mut schema = schema()["properties"]["components"]["items"].clone();
    let props = schema["properties"].as_object_mut().expect("static schema");
    props.remove("name");
    props.insert(
        "updates".into(),
        json!({"type":"array","maxItems":4,"items":{"anyOf":[{"type":"string"},{"type":"null"}]}}),
    );
    props.insert(
        "uncertainties".into(),
        json!({"type":"array","maxItems":8,"items":{"type":"string"}}),
    );
    schema["required"] = json!([
        "operation_fields",
        "updates",
        "result_type",
        "result",
        "database_additions",
        "uncertainties"
    ]);
    schema
}
pub(crate) fn component_schema_for(input: &Value) -> Value {
    let mut schema = component_schema();
    if let Some(fields) = input["state_fields"].as_array() {
        let n = fields.len().clamp(1, 4);
        schema["properties"]["updates"]["minItems"] = json!(n);
        schema["properties"]["updates"]["maxItems"] = json!(n);
        schema["properties"]["operation_fields"]["maxItems"] = json!(4 - n);
    }
    schema["properties"]["result"]["minLength"] = json!(1);
    schema
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    state_fields: Vec<Field>,
    components: Vec<String>,
    uncertainties: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComponentDraft {
    operation_fields: Vec<Field>,
    updates: Vec<Option<String>>,
    result_type: String,
    result: String,
    database_additions: Vec<Effect>,
    uncertainties: Vec<String>,
}

fn structural_retry<T: serde::de::DeserializeOwned>(
    model: &dyn CompositionModel,
    system: &str,
    base: Value,
    validate: impl Fn(&T) -> Result<(), String>,
) -> Result<T, String> {
    let mut error = None;
    for _ in 0..3 {
        let mut input = base.clone();
        if let Some(ref e) = error {
            input["structural_validation_feedback"] = json!(e);
        }
        let raw = model.complete(system, &input)?;
        let checked = if raw.len() > 32768 {
            Err("proposal exceeds bound".into())
        } else {
            serde_json::from_str::<T>(&raw)
                .map_err(|_| "invalid proposal schema".to_string())
                .and_then(|v| {
                    validate(&v)?;
                    Ok(v)
                })
        };
        match checked {
            Ok(v) => return Ok(v),
            Err(e) => error = Some(e),
        }
    }
    Err(format!(
        "staged structural inference failed: {}",
        error.unwrap_or_default()
    ))
}
fn staged_layout(model: &dyn CompositionModel, requirement: &str) -> Result<Layout, String> {
    let h: Header = structural_retry(
        model,
        HEADER_SYSTEM,
        json!({"requirement":requirement}),
        |h: &Header| {
            if h.uncertainties.len() > 8 || h.uncertainties.iter().any(|u| !clean(u, 512)) {
                return Err("invalid uncertainties".into());
            }
            if !h.uncertainties.is_empty() {
                if h.state_fields.is_empty() && h.components.is_empty() {
                    return Ok(());
                }
                return Err("uncertain header must be empty".into());
            }
            if !(1..=4).contains(&h.state_fields.len()) || !(2..=8).contains(&h.components.len()) {
                return Err("header requires 1-4 state fields and 2-8 components".into());
            }
            fields(&h.state_fields)?;
            let mut names = BTreeSet::new();
            if h.components
                .iter()
                .any(|n| !identifier(n) || !names.insert(n))
            {
                return Err("invalid or duplicate component names".into());
            }
            Ok(())
        },
    )?;
    if !h.uncertainties.is_empty() {
        return Ok(Layout {
            state_fields: vec![],
            components: vec![],
            uncertainties: h.uncertainties,
        });
    }
    let state_names = fields(&h.state_fields)?;
    let mut components = Vec::new();
    for name in &h.components {
        let d: ComponentDraft = structural_retry(
            model,
            COMPONENT_SYSTEM,
            json!({"requirement":requirement,"component":name,"state_fields":h.state_fields}),
            |d: &ComponentDraft| {
                if !d.uncertainties.is_empty() {
                    return Err("component proposal reports uncertainty".into());
                }
                if !supported(&d.result_type) {
                    return Err("component result type is not supported".into());
                }
                if !clean(&d.result, 512) {
                    return Err("component result description is empty or invalid".into());
                }
                if d.updates.len() != h.state_fields.len() {
                    return Err(format!(
                        "updates must have exactly {} entries, not {}",
                        h.state_fields.len(),
                        d.updates.len()
                    ));
                }
                if d.operation_fields.len() + h.state_fields.len() > 4 {
                    return Err("too many operation fields".into());
                }
                if d.database_additions.len() > 4 {
                    return Err("too many database additions".into());
                }
                if !fields(&d.operation_fields)?.is_disjoint(&state_names) {
                    return Err("operation fields must exclude all shared state fields".into());
                }
                if d.updates.iter().flatten().any(|v| !clean(v, 512)) {
                    return Err("update descriptions must be nonempty".into());
                }
                effects(&d.database_additions)?;
                Ok(())
            },
        )?;
        let updates = h
            .state_fields
            .iter()
            .zip(d.updates)
            .filter_map(|(f, d)| {
                d.map(|description| Effect {
                    name: f.name.clone(),
                    description,
                })
            })
            .collect();
        components.push(Component {
            name: name.clone(),
            operation_fields: d.operation_fields,
            updates,
            result_type: d.result_type,
            result: d.result,
            database_additions: d.database_additions,
        });
    }
    let layout = Layout {
        state_fields: h.state_fields,
        components,
        uncertainties: vec![],
    };
    validate(&layout)?;
    Ok(layout)
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Field {
    name: String,
    ty: String,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Effect {
    name: String,
    description: String,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Component {
    name: String,
    operation_fields: Vec<Field>,
    updates: Vec<Effect>,
    result_type: String,
    result: String,
    database_additions: Vec<Effect>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    state_fields: Vec<Field>,
    components: Vec<Component>,
    uncertainties: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    requirement: String,
    traces: Vec<NamedTrace>,
    calibration: Vec<NamedCalibration>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedTrace {
    initial_state: Value,
    transitions: Vec<NamedStep>,
    database: Option<NamedDatabase>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedStep {
    component: String,
    operation: Value,
    expected_state: Value,
    expected_result: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedDatabase {
    python_image_id: String,
    expected_rows: BTreeMap<String, i64>,
    #[serde(default)]
    persistent_sessions: Vec<NamedSession>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedSession {
    component: String,
    requests: Vec<NamedRequest>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedRequest {
    state: Value,
    operation: Value,
    expected_state: Value,
    expected_result: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedCalibration {
    component: String,
    samples: Vec<crate::application_reference::CalibrationSample>,
}
#[derive(Debug, Serialize)]
pub struct InferredApplicationLayout {
    pub requirement: String,
    pub layout: Value,
    pub unresolved: bool,
    pub inference_mode: &'static str,
    pub evidence_sha256: Option<String>,
    pub extracted: Option<ExtractedApplicationModel>,
    pub execution_authorized: bool,
    pub independently_verified: bool,
    pub assurance: &'static str,
}

fn supported(ty: &str) -> bool {
    matches!(ty, "i64" | "bool" | "String" | "Vec<i64>") && scalar_type(ty).is_ok()
}
fn fields(fields: &[Field]) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    for f in fields {
        if !identifier(&f.name) || !supported(&f.ty) || !names.insert(f.name.clone()) {
            return Err("invalid or duplicate inferred field".into());
        }
    }
    Ok(names)
}
fn effects(items: &[Effect]) -> Result<BTreeMap<String, String>, String> {
    let mut result = BTreeMap::new();
    for effect in items {
        if !identifier(&effect.name)
            || !clean(&effect.description, 512)
            || result
                .insert(effect.name.clone(), effect.description.clone())
                .is_some()
        {
            return Err("invalid or duplicate inferred effect".into());
        }
    }
    Ok(result)
}
fn validate(layout: &Layout) -> Result<(), String> {
    if layout.uncertainties.len() > 8 || layout.uncertainties.iter().any(|u| !clean(u, 512)) {
        return Err("invalid layout uncertainties".into());
    }
    if !layout.uncertainties.is_empty() {
        if !layout.state_fields.is_empty() || !layout.components.is_empty() {
            return Err("uncertain layout must not propose partial bindings".into());
        }
        return Ok(());
    }
    if !(1..=4).contains(&layout.state_fields.len()) || !(2..=8).contains(&layout.components.len())
    {
        return Err("inferred layout exceeds supported bounds".into());
    }
    let state = fields(&layout.state_fields)?;
    let mut names = BTreeSet::new();
    let mut count = 0;
    for c in &layout.components {
        if !identifier(&c.name) {
            return Err("component name must be a valid identifier".into());
        }
        if !names.insert(&c.name) {
            return Err("component names must be unique".into());
        }
        if !supported(&c.result_type) {
            return Err("component result_type must be i64, bool, String or Vec<i64>".into());
        }
        if !clean(&c.result, 512) {
            return Err(
                "component result must be a nonempty behavior description of at most 512 bytes"
                    .into(),
            );
        }
        if c.operation_fields.len() + state.len() > 4 {
            return Err("combined state and operation field count exceeds four".into());
        }
        if c.database_additions.len() > 4 || c.updates.len() > state.len() {
            return Err("component has too many database or state updates".into());
        }
        let operation = fields(&c.operation_fields)?;
        if !state.is_disjoint(&operation) {
            return Err("state and operation field names overlap".into());
        }
        if effects(&c.updates)?.keys().any(|k| !state.contains(k)) {
            return Err("inferred update targets unknown state field".into());
        }
        effects(&c.database_additions)?;
        count += 1 + c.updates.len() + c.database_additions.len();
    }
    if count > 24 {
        return Err("inferred effect budget exceeded".into());
    }
    Ok(())
}

// Explicit alternative to requirement-only inference. Infer types from
// independent calibration observations, never from the acceptance trace.
// Only names, types, effect labels and surviving candidate IDs reach the
// model; raw calibration values and acceptance observations stay local.
fn observed_type(value: &Value) -> Result<&'static str, String> {
    match value {
        Value::Bool(_) => Ok("bool"),
        Value::Number(n) if n.as_i64().is_some() => Ok("i64"),
        Value::String(v) if v.len() <= 256 => Ok("String"),
        Value::Array(v) if v.len() <= 32 && v.iter().all(|x| x.as_i64().is_some()) => {
            Ok("Vec<i64>")
        }
        _ => Err("calibration contains an unsupported logical value type".into()),
    }
}
fn observed_fields(value: &Value) -> Result<Vec<Field>, String> {
    let map = value
        .as_object()
        .ok_or("calibration state and operations must be objects")?;
    if map.len() > 4 {
        return Err("calibration field bound exceeded".into());
    }
    let mut fields = Vec::new();
    for (name, value) in map {
        if !identifier(name) {
            return Err("invalid calibration field name".into());
        }
        fields.push(Field {
            name: name.clone(),
            ty: observed_type(value)?.into(),
        });
    }
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(fields)
}
fn match_fields(value: &Value, expected: &[Field]) -> Result<(), String> {
    let actual = observed_fields(value)?;
    if actual.len() != expected.len()
        || actual
            .iter()
            .zip(expected)
            .any(|(a, b)| a.name != b.name || a.ty != b.ty)
    {
        return Err("inconsistent calibration object schema".into());
    }
    Ok(())
}
fn calibration_layout(e: &Evidence) -> Result<Layout, String> {
    if !(2..=8).contains(&e.calibration.len()) {
        return Err("calibration requires 2-8 named components".into());
    }
    let first = e
        .calibration
        .first()
        .and_then(|c| c.samples.first())
        .ok_or("missing calibration sample")?;
    let state_fields = observed_fields(&first.state)?;
    if state_fields.is_empty() {
        return Err("calibration requires shared state".into());
    }
    let mut components = Vec::new();
    for c in &e.calibration {
        if !(3..=12).contains(&c.samples.len()) {
            return Err("calibration requires 3-12 samples per component".into());
        }
        let first = &c.samples[0];
        let operation_fields = observed_fields(&first.operation)?;
        let result_type = observed_type(&first.expected_result)?.to_string();
        for sample in &c.samples {
            match_fields(&sample.state, &state_fields)?;
            match_fields(&sample.expected_state, &state_fields)?;
            match_fields(&sample.operation, &operation_fields)?;
            if observed_type(&sample.expected_result)? != result_type
                || sample
                    .expected_database_additions
                    .keys()
                    .ne(first.expected_database_additions.keys())
            {
                return Err("inconsistent calibration output schema".into());
            }
        }
        // Include every state field, even if observed unchanged. The existing
        // calibrated expression gate must distinguish the identity operation.
        let updates = state_fields
            .iter()
            .map(|f| Effect {
                name: f.name.clone(),
                description: format!(
                    "Compute the next value of {} for component {} according to the requirement",
                    f.name, c.component
                ),
            })
            .collect();
        let database_additions = first
            .expected_database_additions
            .keys()
            .map(|name| Effect {
                name: name.clone(),
                description: format!(
                    "Compute the signed additive delta for database row {name} for component {}",
                    c.component
                ),
            })
            .collect();
        components.push(Component {
            name: c.component.clone(),
            operation_fields,
            updates,
            result_type,
            result: format!(
                "Compute the result of component {} according to the requirement",
                c.component
            ),
            database_additions,
        });
    }
    let layout = Layout {
        state_fields,
        components,
        uncertainties: vec![],
    };
    validate(&layout)?;
    Ok(layout)
}
pub fn infer_calibrated_application_layout(
    model: &dyn CompositionModel,
    requirement: &str,
    evidence: &[u8],
) -> Result<InferredApplicationLayout, String> {
    infer_inner(model, requirement, Some(evidence), false, true)
}

pub fn infer_application_layout(
    model: &dyn CompositionModel,
    requirement: &str,
    evidence: Option<&[u8]>,
) -> Result<InferredApplicationLayout, String> {
    infer_inner(model, requirement, evidence, false, false)
}
pub fn infer_staged_application_layout(
    model: &dyn CompositionModel,
    requirement: &str,
    evidence: Option<&[u8]>,
) -> Result<InferredApplicationLayout, String> {
    infer_inner(model, requirement, evidence, true, false)
}
fn infer_inner(
    model: &dyn CompositionModel,
    requirement: &str,
    evidence: Option<&[u8]>,
    staged: bool,
    calibrated: bool,
) -> Result<InferredApplicationLayout, String> {
    if !clean(requirement, 4096) || evidence.is_some_and(|b| b.len() > 262144) {
        return Err("invalid requirement or evidence bound".into());
    }
    // Evidence is parsed locally, but not included in any layout-model prompt.
    let observed = evidence
        .map(|b| serde_json::from_slice::<Evidence>(b).map_err(|_| "invalid named evidence schema"))
        .transpose()?;
    if observed
        .as_ref()
        .is_some_and(|e| e.requirement != requirement)
    {
        return Err("named evidence requirement differs".into());
    }
    // Retry malformed *structure* only. Neither calibration nor holdout
    // failures are ever fed back to the proposer.
    let layout = if calibrated {
        calibration_layout(observed.as_ref().ok_or("calibration evidence required")?)?
    } else if staged {
        staged_layout(model, requirement)?
    } else {
        let mut failure = None;
        let mut accepted = None;
        for _ in 0..3 {
            let input = match &failure {
                None => json!({"requirement":requirement}),
                Some(error) => {
                    json!({"requirement":requirement,"structural_validation_feedback":error})
                }
            };
            let raw = model.complete(SYSTEM, &input)?;
            let proposal = if raw.len() > 32768 {
                Err("layout proposal exceeds bound".into())
            } else {
                serde_json::from_str::<Layout>(&raw)
                    .map_err(|_| "invalid inferred layout schema".to_string())
                    .and_then(|layout| {
                        validate(&layout)?;
                        Ok(layout)
                    })
            };
            match proposal {
                Ok(layout) => {
                    accepted = Some(layout);
                    break;
                }
                Err(error) => failure = Some(error),
            }
        }
        accepted.ok_or_else(|| {
            format!(
                "layout inference rejected after structural retries: {}",
                failure.unwrap_or_default()
            )
        })?
    };
    let unresolved = !layout.uncertainties.is_empty();
    let extracted = if let Some(e) = observed {
        if unresolved {
            return Err("layout unresolved; acceptance not attempted".into());
        }
        if e.calibration.len() != layout.components.len() || !(1..=4).contains(&e.traces.len()) {
            return Err(
                "named evidence requires separate calibration for every component and 1-4 traces"
                    .into(),
            );
        }
        let route = |name: &str| {
            layout
                .components
                .iter()
                .position(|c| c.name == name)
                .ok_or("unknown observed component name".to_string())
        };
        let mut rules = Vec::new();
        for (i, c) in layout.components.iter().enumerate() {
            rules.push(json!({"group_index":i,"component_index":0,"operation_fields":c.operation_fields,"updates":effects(&c.updates)?,"result_type":c.result_type,"result":c.result,"database_additions":effects(&c.database_additions)?}));
        }
        let mut traces = Vec::new();
        let mut acceptance = Vec::new();
        let mut covered = BTreeSet::new();
        for t in e.traces {
            let mut calls = Vec::new();
            let mut checks = Vec::new();
            for step in t.transitions {
                let i = route(&step.component)?;
                covered.insert(i);
                let call = json!({"group_index":i,"component_index":0,"operation":step.operation});
                let mut check = call.clone();
                check["expected_state"] = step.expected_state;
                check["expected_result"] = step.expected_result;
                calls.push(call);
                checks.push(check);
            }
            let (db, oracle_db) = if let Some(d) = &t.database {
                let mut sessions = Vec::new();
                let mut oracle_sessions = Vec::new();
                for session in &d.persistent_sessions {
                    let i = route(&session.component)?;
                    covered.insert(i);
                    let requests = session
                        .requests
                        .iter()
                        .map(|r| json!({"state":r.state,"operation":r.operation}))
                        .collect::<Vec<_>>();
                    let oracle_requests=session.requests.iter().enumerate().map(|(j,r)|json!({"input":{"state":r.state,"operation":r.operation},"expected_output":{"state":r.expected_state,"result":r.expected_result,"session_count":j+1}})).collect::<Vec<_>>();
                    sessions.push(json!({"group_index":i,"component_index":0,"requests":requests}));
                    oracle_sessions.push(
                        json!({"group_index":i,"component_index":0,"requests":oracle_requests}),
                    );
                }
                (
                    Some(
                        json!({"python_image_id":d.python_image_id,"persistent_sessions":sessions}),
                    ),
                    Some(
                        json!({"python_image_id":d.python_image_id,"expected_rows":d.expected_rows,"persistent_sessions":oracle_sessions}),
                    ),
                )
            } else {
                (None, None)
            };
            traces.push(json!({"initial_state":t.initial_state,"transitions":calls,"database":db}));
            acceptance.push(
                json!({"initial_state":t.initial_state,"transitions":checks,"database":oracle_db}),
            );
        }
        if covered.len() != layout.components.len() {
            return Err("holdout does not cover every inferred component".into());
        }
        let mut calibration = Vec::new();
        for c in e.calibration {
            calibration.push(
                json!({"group_index":route(&c.component)?,"component_index":0,"samples":c.samples}),
            );
        }
        let request = json!({"requirement":requirement,"group_sizes":vec![1;layout.components.len()],"state_fields":layout.state_fields,"rules":rules,"traces":traces,"acceptance":acceptance,"calibration":calibration});
        Some(extract_application_model(
            model,
            &serde_json::to_vec(&request).map_err(|_| "request serialization failed")?,
        )?)
    } else {
        None
    };
    Ok(InferredApplicationLayout {
        requirement: requirement.into(),
        layout: serde_json::to_value(&layout).map_err(|_| "layout serialization failed")?,
        unresolved,
        inference_mode: if calibrated {
            "calibration_grounded"
        } else if staged {
            "staged_model"
        } else {
            "single_model"
        },
        evidence_sha256: evidence.map(|b| format!("{:x}", Sha256::digest(b))),
        extracted,
        execution_authorized: false,
        independently_verified: false,
        assurance: "inferred_logical_layout_advisory_finite_evidence_not_execution_proof",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn layout() -> Value {
        json!({"state_fields":[{"name":"stock","ty":"i64"}],"components":[
            {"name":"receive","operation_fields":[{"name":"quantity","ty":"i64"}],"updates":[{"name":"stock","description":"add quantity to stock"}],"result_type":"i64","result":"return stock plus quantity","database_additions":[]},
            {"name":"ship","operation_fields":[{"name":"quantity","ty":"i64"}],"updates":[{"name":"stock","description":"subtract quantity from stock"}],"result_type":"i64","result":"return stock minus quantity","database_additions":[]}],"uncertainties":[]})
    }
    struct Mock(Value);
    impl CompositionModel for Mock {
        fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
            if system == SYSTEM {
                assert!(input.as_object().unwrap().len() <= 2);
                assert!(input.get("acceptance").is_none() && input.get("calibration").is_none());
                return Ok(self.0.to_string());
            }
            assert_eq!(system, crate::spec_extract::CATALOG_SYSTEM);
            assert!(input.get("acceptance").is_none() && input.get("calibration").is_none());
            let c = input["candidates"].as_array().unwrap();
            assert_eq!(c.len(), 1);
            Ok(json!({"choice":c[0]["id"],"uncertainties":[]}).to_string())
        }
    }
    #[test]
    fn stage_schema_pins_exact_state_slot_count() {
        let s = component_schema_for(&json!({"state_fields":[{"name":"a"},{"name":"b"}]}));
        assert_eq!(s["properties"]["updates"]["minItems"], 2);
        assert_eq!(s["properties"]["updates"]["maxItems"], 2);
        assert_eq!(s["properties"]["operation_fields"]["maxItems"], 2);
    }
    #[test]
    fn named_persistent_requests_map_to_existing_verifier_contract() {
        let e = json!({"requirement":"inventory","traces":[{"initial_state":{"stock":10},"transitions":[
            {"component":"receive","operation":{"quantity":7},"expected_state":{"stock":17},"expected_result":17},
            {"component":"ship","operation":{"quantity":3},"expected_state":{"stock":14},"expected_result":14},
            {"component":"receive","operation":{"quantity":2},"expected_state":{"stock":16},"expected_result":16}],
            "database":{"python_image_id":format!("sha256:{}","a".repeat(64)),"expected_rows":{},
            "persistent_sessions":[
              {"component":"receive","requests":[{"state":{"stock":50},"operation":{"quantity":2},"expected_state":{"stock":52},"expected_result":52},{"state":{"stock":52},"operation":{"quantity":1},"expected_state":{"stock":53},"expected_result":53}]},
              {"component":"ship","requests":[{"state":{"stock":40},"operation":{"quantity":3},"expected_state":{"stock":37},"expected_result":37},{"state":{"stock":37},"operation":{"quantity":5},"expected_state":{"stock":32},"expected_result":32}]}]}}],
            "calibration":[{"component":"receive","samples":([(5,2,7),(20,4,24),(1,5,6)].into_iter().map(|(s,q,n)|json!({"state":{"stock":s},"operation":{"quantity":q},"expected_state":{"stock":n},"expected_result":n,"expected_database_additions":{}})).collect::<Vec<_>>())},
            {"component":"ship","samples":([(25,4,21),(30,2,28),(8,7,1)].into_iter().map(|(s,q,n)|json!({"state":{"stock":s},"operation":{"quantity":q},"expected_state":{"stock":n},"expected_result":n,"expected_database_additions":{}})).collect::<Vec<_>>())}]});
        let r = infer_application_layout(
            &Mock(layout()),
            "inventory",
            Some(&serde_json::to_vec(&e).unwrap()),
        )
        .unwrap();
        let r = r.extracted.unwrap();
        assert_eq!(r.contract.persistent_requests_derived, 4);
        assert!(r.evidence_matches);
        assert!(!r.execution_authorized);
    }
    #[test]
    fn staged_inference_uses_positional_state_updates_and_no_observations() {
        struct Staged;
        impl CompositionModel for Staged {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                assert!(input.get("traces").is_none() && input.get("calibration").is_none());
                if system == HEADER_SYSTEM {
                    return Ok(json!({"state_fields":[{"name":"stock","ty":"i64"}],"components":["receive","ship"],"uncertainties":[]}).to_string());
                }
                assert_eq!(system, COMPONENT_SYSTEM);
                let op = if input["component"] == "receive" {
                    "add"
                } else {
                    "subtract"
                };
                Ok(json!({"operation_fields":[{"name":"quantity","ty":"i64"}],"updates":[format!("{op} quantity")],"result_type":"i64","result":format!("{op} quantity"),"database_additions":[],"uncertainties":[]}).to_string())
            }
        }
        let r = infer_staged_application_layout(&Staged, "inventory", None).unwrap();
        assert_eq!(r.layout["components"][0]["updates"][0]["name"], "stock");
        assert!(!r.execution_authorized);
    }
    #[test]
    fn layout_only_never_authorizes_execution() {
        let r = infer_application_layout(&Mock(layout()), "inventory", None).unwrap();
        assert!(!r.execution_authorized && !r.independently_verified && r.extracted.is_none());
        let mut bad = layout();
        bad["components"][1]["name"] = json!("receive");
        assert!(infer_application_layout(&Mock(bad), "inventory", None).is_err());
    }
    #[test]
    fn malformed_structure_retried_without_evidence() {
        struct Retry(std::cell::Cell<usize>);
        impl CompositionModel for Retry {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                assert_eq!(system, SYSTEM);
                let n = self.0.get();
                self.0.set(n + 1);
                assert!(input.get("calibration").is_none() && input.get("traces").is_none());
                if n == 0 {
                    let mut bad = layout();
                    bad["components"][0]["result"] = json!("");
                    Ok(bad.to_string())
                } else {
                    assert!(
                        input["structural_validation_feedback"]
                            .as_str()
                            .unwrap()
                            .contains("result")
                    );
                    Ok(layout().to_string())
                }
            }
        }
        let r = Retry(std::cell::Cell::new(0));
        assert!(infer_application_layout(&r, "inventory", None).is_ok());
        assert_eq!(r.0.get(), 2);
    }
    #[test]
    fn inferred_routes_feed_existing_contract_extractor() {
        let req = "inventory";
        let evidence = json!({"requirement":req,"traces":[{"initial_state":{"stock":10},"transitions":[
            {"component":"receive","operation":{"quantity":7},"expected_state":{"stock":17},"expected_result":17},
            {"component":"ship","operation":{"quantity":3},"expected_state":{"stock":14},"expected_result":14},
            {"component":"receive","operation":{"quantity":2},"expected_state":{"stock":16},"expected_result":16}]}],
            "calibration":[{"component":"receive","samples":([(5,2,7),(20,4,24),(1,5,6)].into_iter().map(|(s,q,n)|json!({"state":{"stock":s},"operation":{"quantity":q},"expected_state":{"stock":n},"expected_result":n,"expected_database_additions":{}})).collect::<Vec<_>>())},
            {"component":"ship","samples":([(25,4,21),(30,2,28),(8,7,1)].into_iter().map(|(s,q,n)|json!({"state":{"stock":s},"operation":{"quantity":q},"expected_state":{"stock":n},"expected_result":n,"expected_database_additions":{}})).collect::<Vec<_>>())}]});
        let r = infer_application_layout(
            &Mock(layout()),
            req,
            Some(&serde_json::to_vec(&evidence).unwrap()),
        )
        .unwrap();
        assert!(r.extracted.unwrap().evidence_matches);
        let r = infer_calibrated_application_layout(
            &Mock(layout()),
            req,
            &serde_json::to_vec(&evidence).unwrap(),
        )
        .unwrap();
        assert_eq!(r.inference_mode, "calibration_grounded");
        assert!(r.extracted.unwrap().evidence_matches);
        let mut inconsistent = evidence.clone();
        inconsistent["calibration"][0]["samples"][0]["operation"]["quantity"] = json!("bad");
        assert!(
            infer_calibrated_application_layout(
                &Mock(layout()),
                req,
                &serde_json::to_vec(&inconsistent).unwrap()
            )
            .unwrap_err()
            .contains("inconsistent calibration object schema")
        );
        let mut bad = evidence;
        bad["traces"][0]["transitions"][0]["component"] = json!("unknown");
        assert!(
            infer_application_layout(
                &Mock(layout()),
                req,
                Some(&serde_json::to_vec(&bad).unwrap())
            )
            .is_err()
        );
    }
}
