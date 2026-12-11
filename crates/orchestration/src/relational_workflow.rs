//! Bounded multi-entity workflow inference using the existing model provider
//! and atomic relational batch route. Proposals never authorize execution.
use crate::{CompositionModel, RelationalModel, draft_relational_application};
use composer_integration::ColumnType;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const SYSTEM: &str = "Infer an ordered atomic workflow for the supplied relational schema and requirement. Output JSON with steps and uncertainties. Each step has table, operation (create, update, remove), and fields: array of {name,source}. A source is either {kind:parameter,name:exact_input_parameter} or {kind:literal,value:integer,boolean or string}. Create and update must provide every column including id; remove provides only id. Use only declared tables and parameters with matching types. Use each supplied parameter at least once. Include every requested mutation and preserve the stated order. Do not add writes or invent IDs. No SQL, arbitrary code, network calls, computed expressions, read-dependent updates, branches, or loops. Report any unsupported or ambiguous actual requirement in uncertainties. At least two distinct tables, 2 to 16 steps. Return JSON only.";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowPlan {
    pub steps: Vec<WorkflowStep>,
    pub uncertainties: Vec<String>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowStep {
    pub table: String,
    pub operation: Mutation,
    pub fields: Vec<WorkflowField>,
}
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mutation {
    Create,
    Update,
    Remove,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowField {
    pub name: String,
    pub source: Source,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    Parameter { name: String },
    Literal { value: Value },
}
#[derive(Debug, Serialize)]
pub struct WorkflowDraft {
    pub plan: WorkflowPlan,
    pub batch: Value,
    pub execution_authorized: bool,
    pub independently_verified: bool,
}

fn value_matches(value: &Value, kind: ColumnType) -> bool {
    match kind {
        ColumnType::Integer => value
            .as_i64()
            .is_some_and(|n| (-9007199254740991..=9007199254740991).contains(&n)),
        ColumnType::Boolean => value.is_boolean(),
        ColumnType::Text => value.as_str().is_some_and(|s| s.len() <= 256),
        _ => false,
    }
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
fn validate_parameters(
    types: &BTreeMap<String, ColumnType>,
    inputs: &BTreeMap<String, Value>,
) -> Result<(), String> {
    if types.len() > 32
        || types.len() != inputs.len()
        || types.iter().any(|(name, kind)| {
            !identifier(name) || !inputs.get(name).is_some_and(|v| value_matches(v, *kind))
        })
    {
        return Err("invalid workflow input contract".into());
    }
    Ok(())
}

/// Lower only typed data into the existing ordered batch endpoint. No execution.
pub fn compile_workflow(
    model: &RelationalModel,
    plan: &WorkflowPlan,
    types: &BTreeMap<String, ColumnType>,
    inputs: &BTreeMap<String, Value>,
) -> Result<Value, String> {
    draft_relational_application(model)?;
    if model.business_rules.is_empty() {
        return Err(
            "workflow candidate requires an atomic SQLite business-rule application".into(),
        );
    }
    validate_parameters(types, inputs)?;
    if !plan.uncertainties.is_empty() || !(2..=16).contains(&plan.steps.len()) {
        return Err("unsupported or unbounded workflow".into());
    }
    let mut used = BTreeSet::new();
    let mut tables = BTreeSet::new();
    let mut batch = Vec::new();
    for step in &plan.steps {
        let table = model
            .schema
            .tables
            .get(&step.table)
            .ok_or("unknown workflow table")?;
        let op = match step.operation {
            Mutation::Create => "create",
            Mutation::Update => "update",
            Mutation::Remove => "remove",
        };
        let required: BTreeSet<_> = table
            .columns
            .keys()
            .filter(|name| op != "remove" || name.as_str() == "id")
            .cloned()
            .collect();
        let mut body = BTreeMap::new();
        if required.len() != step.fields.len() {
            return Err("workflow fields must exactly match the mutation shape".into());
        }
        for field in &step.fields {
            if !required.contains(&field.name) || body.contains_key(&field.name) {
                return Err("unknown or duplicate workflow field".into());
            }
            let kind = table.columns[&field.name].kind;
            let value = match &field.source {
                Source::Parameter { name } => {
                    if types.get(name) != Some(&kind) {
                        return Err("workflow parameter type mismatch".into());
                    }
                    used.insert(name.clone());
                    inputs
                        .get(name)
                        .ok_or("missing workflow parameter")?
                        .clone()
                }
                Source::Literal { value } => value.clone(),
            };
            if !value_matches(&value, kind) {
                return Err("workflow literal type or bounds rejected".into());
            }
            body.insert(field.name.clone(), value);
        }
        tables.insert(step.table.clone());
        batch.push(json!({"path":format!("/api/{}/{op}",step.table),"request":body}));
    }
    if tables.len() < 2 || used != types.keys().cloned().collect() {
        return Err("workflow must span multiple entities and use all inputs".into());
    }
    Ok(json!(batch))
}

pub fn infer_workflow(
    provider: &dyn CompositionModel,
    model: &RelationalModel,
    requirement: &str,
    types: &BTreeMap<String, ColumnType>,
    inputs: &BTreeMap<String, Value>,
) -> Result<WorkflowDraft, String> {
    if requirement.trim().is_empty() || requirement.len() > 8192 {
        return Err("invalid workflow requirement".into());
    }
    draft_relational_application(model)?;
    validate_parameters(types, inputs)?;
    let mut error = String::new();
    let mut previous = Value::Null;
    for _ in 0..3 {
        // Concrete input values and independent expectations are not given to the model.
        let raw = provider.complete(SYSTEM,&json!({"requirement":requirement,"model":model,"parameter_types":types,"previous_validation_error":error,"previous_proposal":previous}))?;
        if raw.len() > 65536 {
            return Err("workflow proposal exceeds bounds".into());
        }
        previous = serde_json::from_str(&raw).unwrap_or(Value::Null);
        let attempt = (|| {
            let plan: WorkflowPlan =
                serde_json::from_str(&raw).map_err(|_| "invalid workflow JSON")?;
            let batch = compile_workflow(model, &plan, types, inputs)?;
            Ok::<_, String>(WorkflowDraft {
                plan,
                batch,
                execution_authorized: false,
                independently_verified: false,
            })
        })();
        match attempt {
            Ok(draft) => return Ok(draft),
            Err(e) => error = e,
        }
    }
    Err(error)
}

pub(crate) fn schema() -> Value {
    let name = json!({"type":"string","pattern":"^[a-z][a-z0-9_]{0,47}$"});
    let source = json!({"oneOf":[
        {"type":"object","additionalProperties":false,"required":["kind","name"],"properties":{"kind":{"const":"parameter"},"name":name.clone()}},
        {"type":"object","additionalProperties":false,"required":["kind","value"],"properties":{"kind":{"const":"literal"},"value":{"type":["integer","boolean","string"]}}}
    ]});
    let field = json!({"type":"object","additionalProperties":false,"required":["name","source"],"properties":{"name":name.clone(),"source":source}});
    let step = json!({"type":"object","additionalProperties":false,"required":["table","operation","fields"],"properties":{
        "table":name,"operation":{"enum":["create","update","remove"]},
        "fields":{"type":"array","minItems":1,"maxItems":16,"items":field}
    }});
    json!({"type":"object","additionalProperties":false,"required":["steps","uncertainties"],"properties":{
        "uncertainties":{"type":"array","maxItems":8,"items":{"type":"string","maxLength":256}},
        "steps":{"type":"array","minItems":2,"maxItems":16,"items":step}
    }})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> RelationalModel {
        serde_json::from_value(json!({"schema":{"tables":{
            "projects":{"columns":{"id":{"kind":"integer"},"capacity":{"kind":"integer"}},"primary_key":["id"]},
            "tasks":{"columns":{"id":{"kind":"integer"},"project_id":{"kind":"integer"},"amount":{"kind":"integer"}},"primary_key":["id"]}
        }},"foreign_keys":[{"table":"tasks","column":"project_id","references":"projects"}],"business_rules":[
            {"kind":"aggregate_limit","child_table":"tasks","foreign_key":"project_id","child_value":"amount","parent_table":"projects","parent_value":"capacity","aggregate":"sum"}
        ]})).unwrap()
    }
    fn proposal() -> Value {
        json!({"steps":[
            {"table":"projects","operation":"create","fields":[
                {"name":"id","source":{"kind":"parameter","name":"project"}},
                {"name":"capacity","source":{"kind":"literal","value":10}}]},
            {"table":"tasks","operation":"create","fields":[
                {"name":"id","source":{"kind":"parameter","name":"task"}},
                {"name":"project_id","source":{"kind":"parameter","name":"project"}},
                {"name":"amount","source":{"kind":"parameter","name":"amount"}}]}
        ],"uncertainties":[]})
    }
    struct Provider;
    impl CompositionModel for Provider {
        fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
            assert_eq!(system, SYSTEM);
            assert!(input.get("inputs").is_none() && input.get("oracle").is_none());
            Ok(proposal().to_string())
        }
    }
    #[test]
    fn workflow_draft_lowers_typed_multi_entity_mutations() {
        let types = BTreeMap::from([
            ("project".into(), ColumnType::Integer),
            ("task".into(), ColumnType::Integer),
            ("amount".into(), ColumnType::Integer),
        ]);
        let inputs = BTreeMap::from([
            ("project".into(), json!(3)),
            ("task".into(), json!(7)),
            ("amount".into(), json!(5)),
        ]);
        let d = infer_workflow(
            &Provider,
            &fixture(),
            "create project and associated task",
            &types,
            &inputs,
        )
        .unwrap();
        assert_eq!(
            d.batch,
            json!([{"path":"/api/projects/create","request":{"id":3,"capacity":10}},{"path":"/api/tasks/create","request":{"id":7,"project_id":3,"amount":5}}])
        );
        assert!(!d.execution_authorized && !d.independently_verified);
        let mut p: WorkflowPlan = serde_json::from_value(proposal()).unwrap();
        p.steps[1].fields[2].source = Source::Literal {
            value: json!("invalid"),
        };
        assert!(compile_workflow(&fixture(), &p, &types, &inputs).is_err());
        p.steps[1].fields[2].source = Source::Literal { value: json!(5) };
        assert!(compile_workflow(&fixture(), &p, &types, &inputs).is_err());
    }
}
