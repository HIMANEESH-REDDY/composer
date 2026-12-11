//! Relational CRUD construction from an explicit typed application model.
use composer_integration::{
    ApiEndpoint, ApiMethod, ApiScalar, ColumnType, DatabaseSchema, SchemaMigrationRequest,
    SqlDialect, compile_api_bindings, compile_schema_migration,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignKey {
    pub table: String,
    pub column: String,
    pub references: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelationalModel {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub business_rules: Vec<BusinessRule>,
    pub schema: DatabaseSchema,
    #[serde(default)]
    pub foreign_keys: Vec<ForeignKey>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub row_rules: BTreeMap<String, Vec<String>>,
}
#[path = "relational_business_rules.rs"]
mod business;
#[path = "relational_pg_aggregate.rs"]
mod pg_aggregate;
pub use business::{AggregateKind, BusinessRule, Comparison};
fn scalar(kind: ColumnType) -> Result<ApiScalar, String> {
    match kind {
        ColumnType::Integer => Ok(ApiScalar::Integer),
        ColumnType::Text => Ok(ApiScalar::Text),
        ColumnType::Boolean => Ok(ApiScalar::Boolean),
        _ => Err("unsupported CRUD column type".into()),
    }
}
pub fn draft_relational_application(
    model: &RelationalModel,
) -> Result<crate::FullstackDraft, String> {
    draft_relational_application_with_dialect(model, false, false, &[])
}
/// Generate the same typed API and UI backed by a provisioned PostgreSQL schema.
pub fn draft_postgres_relational_application(
    model: &RelationalModel,
) -> Result<crate::FullstackDraft, String> {
    draft_relational_application_with_dialect(model, true, false, &[])
}
/// Experimental draft only; ordinary PostgreSQL construction remains fail-closed.
pub fn draft_postgres_aggregate_candidate(
    model: &RelationalModel,
) -> Result<crate::FullstackDraft, String> {
    draft_relational_application_with_dialect(model, true, true, &[])
}
fn draft_relational_application_with_dialect(
    model: &RelationalModel,
    postgres: bool,
    aggregate_candidate: bool,
    computed_fields: &[computed::ComputedField],
) -> Result<crate::FullstackDraft, String> {
    if postgres && !computed_fields.is_empty() {
        return Err("computed projections are SQLite-only".into());
    }
    if !(1..=8).contains(&model.schema.tables.len()) || model.foreign_keys.len() > 32 {
        return Err("relational model exceeds limits".into());
    }
    let migration = compile_schema_migration(&SchemaMigrationRequest {
        dialect: if postgres {
            SqlDialect::Postgres
        } else {
            SqlDialect::Sqlite
        },
        current: DatabaseSchema::default(),
        desired: model.schema.clone(),
    })?;
    let mut endpoints = Vec::new();
    let mut routes = BTreeMap::new();
    let mut keys = BTreeSet::new();
    for (table, def) in &model.schema.tables {
        if def.primary_key != ["id"]
            || def.columns.len() > 16
            || !def
                .columns
                .get("id")
                .is_some_and(|c| c.kind == ColumnType::Integer && !c.nullable)
            || def.columns.values().any(|c| c.nullable)
        {
            return Err(
                "CRUD requires nonnullable scalar fields and integer id primary key".into(),
            );
        }
        let row = def
            .columns
            .iter()
            .map(|(n, c)| Ok((n.clone(), scalar(c.kind)?)))
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        let id = BTreeMap::from([("id".into(), ApiScalar::Integer)]);
        for op in ["create", "read", "update", "delete"] {
            let name = format!("{table}_{op}");
            let segment = if op == "delete" { "remove" } else { op };
            let path = format!("/api/{table}/{segment}");
            let request = if matches!(op, "create" | "update") {
                row.clone()
            } else {
                id.clone()
            };
            let response = if op == "delete" {
                BTreeMap::from([
                    ("id".into(), ApiScalar::Integer),
                    ("deleted".into(), ApiScalar::Boolean),
                ])
            } else {
                row.clone()
            };
            routes.insert(path.clone(),json!({"table":table,"operation":op,"request":request,"response":response,"name":name}));
            endpoints.push(ApiEndpoint {
                name,
                path,
                method: ApiMethod::Post,
                request,
                response,
            });
        }
    }
    for fk in &model.foreign_keys {
        let src = model
            .schema
            .tables
            .get(&fk.table)
            .ok_or("unknown foreign-key table")?;
        if !model.schema.tables.contains_key(&fk.references)
            || fk.column == "id"
            || !src
                .columns
                .get(&fk.column)
                .is_some_and(|c| c.kind == ColumnType::Integer)
            || !keys.insert((&fk.table, &fk.column))
        {
            return Err("invalid foreign key".into());
        }
    }
    let mut rules = BTreeMap::new();
    if model.row_rules.values().map(Vec::len).sum::<usize>() > 32 {
        return Err("row-rule budget exceeded".into());
    }
    for (name, expressions) in &model.row_rules {
        let table = model
            .schema
            .tables
            .get(name)
            .ok_or("unknown row-rule table")?;
        if expressions.is_empty() || expressions.len() > 8 {
            return Err("row-rule table budget exceeded".into());
        }
        let compiled = expressions
            .iter()
            .map(|r| crate::requirement_compile::compile_row_rule(table, r))
            .collect::<Result<Vec<_>, _>>()?;
        rules.insert(name.clone(), compiled);
    }
    if postgres && !aggregate_candidate && !model.business_rules.is_empty() {
        return Err(
            "business triggers require SQLite; PostgreSQL concurrency validation pending".into(),
        );
    }
    let (pg_statements, pg_business) = if aggregate_candidate {
        pg_aggregate::compile(model)?
    } else {
        (Vec::new(), serde_json::Value::Null)
    };
    let business_triggers = if postgres {
        BTreeMap::new()
    } else {
        business::compile(model)?
    };
    // Reuse compiler-validated identifiers and its deterministic CREATE TABLE output.
    // Constraints are generated only from typed references, never raw caller SQL.
    let mut statements = Vec::new();
    if postgres {
        statements.extend(migration.statements.iter().cloned());
        for (table, checks) in &rules {
            for (i, check) in checks.iter().enumerate() {
                statements.push(format!("ALTER TABLE public.\"{table}\" ADD CONSTRAINT \"composer_rule_{i}\" CHECK ({check});"));
            }
        }
        for fk in &model.foreign_keys {
            statements.push(format!("ALTER TABLE public.\"{}\" ADD FOREIGN KEY (\"{}\") REFERENCES public.\"{}\" (\"id\") ON DELETE RESTRICT;", fk.table,fk.column,fk.references));
        }
    } else {
        for (table, sql) in model.schema.tables.keys().zip(migration.statements.iter()) {
            let prefix = sql
                .strip_suffix(") STRICT;")
                .ok_or("unexpected schema compiler output")?;
            let mut statement = prefix.to_owned();
            for fk in model.foreign_keys.iter().filter(|fk| &fk.table == table) {
                statement.push_str(&format!(
                    ", FOREIGN KEY (\"{}\") REFERENCES \"{}\" (\"id\") ON DELETE RESTRICT",
                    fk.column, fk.references
                ));
            }
            if let Some(checks) = rules.get(table) {
                for (i, check) in checks.iter().enumerate() {
                    statement.push_str(&format!(
                        ", CONSTRAINT \"composer_rule_{i}\" CHECK ({check})"
                    ));
                }
            }
            statement.push_str(") STRICT;");
            statements.push(statement);
        }
    }
    statements.extend(business_triggers.values().map(|sql| format!("{sql};")));
    statements.extend(pg_statements);
    let ddl = format!("BEGIN;\n{}\nCOMMIT;\n", statements.join("\n"));
    let mut bindings = compile_api_bindings(&endpoints)?;
    queries::append_queries(model, &mut bindings, &mut routes)?;
    computed::append_computed(model, computed_fields, &mut bindings, &mut routes)?;
    if !postgres && !model.business_rules.is_empty() {
        routes.insert("/api/transaction/batch".into(), json!({"batch":true}));
        bindings.openapi["paths"]["/api/transaction/batch"] = json!({"post":{"operationId":"transaction_batch","summary":"Atomic ordered SQLite mutations","requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"array","minItems":1,"maxItems":16,"items":{"type":"object","required":["path","request"],"additionalProperties":false,"properties":{"path":{"type":"string"},"request":{"type":"object"}}}}}}},"responses":{"200":{"description":"Committed mutations"},"409":{"description":"Constraint rejected; entire batch rolled back"}}}});
    }
    if postgres {
        routes.insert("/api/transaction/batch".into(), json!({"batch":true}));
        for action in ["prepare", "status", "commit", "abort"] {
            routes.insert(
                format!("/api/transaction/{action}"),
                json!({"control":action}),
            );
        }
        bindings.openapi["paths"]["/api/transaction/batch"] = json!({"post":{"operationId":"transaction_batch","summary":"Atomically execute 1-16 mutation operations in one PostgreSQL database","requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"array","minItems":1,"maxItems":16,"items":{"type":"object","required":["path","request"],"additionalProperties":false,"properties":{"path":{"type":"string"},"request":{"type":"object"}}}}}}},"responses":{"200":{"description":"Committed mutation results","content":{"application/json":{"schema":{"type":"array","items":{"type":"object"}}}}},"409":{"description":"Constraint rejected; entire batch rolled back"}}}});
    }
    let config = json!({"schema":model.schema,"foreign_keys":model.foreign_keys,"routes":routes,"ddl":ddl,"business_triggers":business_triggers,"pg_business":pg_business});
    let mut files = BTreeMap::new();
    let server = format!(
        "{}\nCONFIG = json.loads({})\nif __name__ == '__main__':\n    main()\n",
        format_args!(
            "{}\n{}",
            include_str!("relational_runtime.py"),
            if postgres {
                concat!(
                    include_str!("relational_pg_runtime.py"),
                    "\n",
                    include_str!("relational_pg_control.py")
                )
            } else {
                ""
            }
        ),
        serde_json::to_string(&config.to_string()).map_err(|e| e.to_string())?
    );
    // JSON string escaping uses surrogate pairs for supplementary chars; config is ASCII identifiers and types.
    files.insert("server.py".into(), server);
    files.insert("schema.sql".into(), ddl);
    if postgres {
        files.insert("transaction-control.sql".into(), "BEGIN;\nCREATE SCHEMA composer_tx;\nCREATE TABLE composer_tx.receipts(gid text PRIMARY KEY, digest text NOT NULL);\nREVOKE ALL ON SCHEMA composer_tx FROM PUBLIC;\nCOMMIT;\n".into());
    }
    files.insert(
        "schema.json".into(),
        if computed_fields.is_empty() {
            serde_json::to_string_pretty(model)
        } else {
            serde_json::to_string_pretty(&computed::ComputedRelationalModel::from_model(
                model,
                computed_fields.to_vec(),
            ))
        }
        .map_err(|e| e.to_string())?,
    );
    files.insert("client.mts".into(), bindings.typescript);
    files.insert(
        "openapi.json".into(),
        serde_json::to_string_pretty(&bindings.openapi).map_err(|e| e.to_string())?,
    );
    files.insert(
        "index.html".into(),
        include_str!("relational_ui.html").into(),
    );
    files.insert("ui.js".into(), include_str!("relational_ui.js").into());
    Ok(crate::FullstackDraft {
        files,
        execution_authorized: false,
        independently_verified: false,
        assurance: "typed relational CRUD draft; requires independent acceptance",
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn model() -> RelationalModel {
        serde_json::from_value(json!({"schema":{"tables":{"authors":{"columns":{"id":{"kind":"integer"},"name":{"kind":"text"}},"primary_key":["id"]},"books":{"columns":{"id":{"kind":"integer"},"author_id":{"kind":"integer"}},"primary_key":["id"]}}},"foreign_keys":[{"table":"books","column":"author_id","references":"authors"}]})).unwrap()
    }
    #[test]
    fn generates_crud_and_foreign_keys() {
        let d = draft_relational_application(&model()).unwrap();
        assert!(
            d.files["schema.sql"].contains("FOREIGN KEY (\"author_id\") REFERENCES \"authors\"")
        );
        assert!(d.files["client.mts"].contains("call_books_update"));
        assert!(d.files.contains_key("index.html"));
        assert!(!d.independently_verified);
    }
    #[test]
    fn rejects_invalid_foreign_keys() {
        let mut m = model();
        m.foreign_keys[0].references = "missing".into();
        assert!(draft_relational_application(&m).is_err());
    }
}

#[path = "relational_queries.rs"]
mod queries;

#[derive(Debug, serde::Serialize)]
pub struct InferredRelationalDraft {
    pub model: RelationalModel,
    pub draft: crate::FullstackDraft,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    tables: Vec<ProposedTable>,
    foreign_keys: Vec<ForeignKey>,
    #[serde(default)]
    row_rules: Vec<ProposedRule>,
    #[serde(default)]
    business_rules: Vec<BusinessRule>,
    uncertainties: Vec<String>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposedRule {
    table: String,
    expression: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposedTable {
    name: String,
    columns: Vec<ProposedColumn>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposedColumn {
    name: String,
    kind: ColumnType,
}
pub(crate) const RELATIONAL_SYSTEM: &str = "Translate the user's requirement into a relational CRUD schema. Output JSON with tables, foreign_keys, row_rules, business_rules, uncertainties. Copy exact lowercase table and column names. Column kinds: integer, text, boolean. Each table has integer id. A foreign key names the table containing the reference column, that column, and the target table. Supported operations: CRUD, equality filtering, joins, pagination. For each requested invariant within one row, emit {table,expression}. Expression syntax: eq(a,b), ne(a,b), lt(a,b), le(a,b), gt(a,b), ge(a,b), and(a,b), or(a,b), not(a). Operands are column names, integers, true or false. Translate each independent constraint separately; do not omit a constraint after adding another on the same field. Nonnegative => ge(units,0); positive => gt(units,0); at most capacity => le(units,capacity); strictly below capacity => lt(units,capacity). Inclusive ranges require both bounds. For a conditional invariant, encode IF A THEN B as or(not(A),B); for alternatives use or(A,B), not two separate rules. Use true and false for boolean fields, not integer substitutes. A rule must reference existing columns of its own table. For cross-table comparisons via a declared foreign key, use business_rules entries {kind:parent_compare,child_table,foreign_key,child_value,parent_table,parent_value,comparison} with comparison le,lt,ge,gt,eq,ne (child versus parent). For explicitly specified integer state transitions use {kind:state_transition,table,column,initial:[integer],transitions:[[old,new]],allow_delete:boolean}; unchanged states are allowed. Do not invent initial states or deletion policy: report ambiguity. For an upper bound on the total or count of children of each parent, use {kind:aggregate_limit,child_table,foreign_key,child_value,parent_table,parent_value,aggregate} where aggregate is sum or count. For sum, child_value is an integer column; for count, child_value is null. The total of an empty group is zero. Use a declared foreign key. Report other aggregates, uniqueness, temporal requirements, or external side effects as unsupported in uncertainties. When business_rules is nonempty the SQLite runtime supports atomic ordered batches of 1 to 16 CRUD mutations; every intermediate mutation must satisfy all constraints. Never promise arbitrary transactional workflows or external effects. Use business_rules:[] when not requested. Before returning, compare every requested constraint with the proposed rules and check comparison direction, strictness, conditions, and omissions. Include every stated invariant, and only stated invariants. Use empty arrays when no relationships or rules are requested. Start with uncertainties=[]; add an uncertainty ONLY for an actual clause in the user's requirement that cannot be represented, quoting that clause and explaining why. Do not list general limitations, instructions, or features the user did not request. Explicit exclusions are not requests. On retry, inspect the original requirement and correct the previous proposal; do not copy previous validation errors into uncertainties. Output JSON only.";
// The model sometimes echoes an explicitly excluded feature as an uncertainty.
// Only exact standalone exclusions of known out-of-scope features are recognized.
// Never remove a positive request or a partial/fuzzy match from uncertainty.
fn explicit_scope_exclusions(requirement: &str) -> BTreeSet<String> {
    requirement
        .split(['.', ';', '\n'])
        .filter_map(|clause| {
            let normalized = clause
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            let features = normalized.strip_prefix("no ")?;
            let allowed = [
                "authentication",
                "authorization",
                "payments",
                "notifications",
                "deployment",
                "other features",
            ];
            if features.split(" or ").all(|f| allowed.contains(&f)) {
                Some(normalized)
            } else {
                None
            }
        })
        .collect()
}

fn echoed_exclusion(uncertainty: &str, exclusions: &BTreeSet<String>) -> bool {
    let normalized = uncertainty
        .trim()
        .trim_end_matches('.')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    exclusions.contains(&normalized)
}

pub fn draft_inferred_relational(
    model: &dyn crate::CompositionModel,
    requirement: &str,
) -> Result<InferredRelationalDraft, String> {
    draft_inferred_relational_with_feedback(model, requirement, None)
}

/// Retry after an independent execution failure without exposing oracle data.
pub fn draft_inferred_relational_with_feedback(
    model: &dyn crate::CompositionModel,
    requirement: &str,
    previous_model: Option<serde_json::Value>,
) -> Result<InferredRelationalDraft, String> {
    if requirement.trim().is_empty() || requirement.len() > 8192 {
        return Err("invalid relational requirement".into());
    }
    let exclusions = explicit_scope_exclusions(requirement);
    let mut error = if previous_model.is_some() {
        "Independent execution rejected the previous draft. Re-read the original requirement; check missing or extra constraints, transition edges, foreign-key direction, and strictness. Do not weaken a requested rule.".to_string()
    } else {
        String::new()
    };
    let mut previous = previous_model.unwrap_or(serde_json::Value::Null);
    for _ in 0..3 {
        let raw = model.complete(
            RELATIONAL_SYSTEM,
            &json!({"requirement":requirement,"previous_validation_error":error,"previous_proposal":previous,"retry_instruction":"Re-evaluate the actual requirement. If an uncertainty is only a general limitation, remove it from your proposal. Keep any unresolved requested feature."}),
        )?;
        previous = if raw.len() <= 12000 {
            serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null)
        } else {
            serde_json::Value::Null
        };
        let attempt = (|| {
            if raw.len() > 65536 {
                return Err("proposal exceeds bounds".into());
            }
            let p: Proposal =
                serde_json::from_str(&raw).map_err(|_| "invalid relational proposal JSON")?;
            let uncertainties = p
                .uncertainties
                .iter()
                .filter(|u| !echoed_exclusion(u, &exclusions))
                .collect::<Vec<_>>();
            if !uncertainties.is_empty() {
                return Err(format!(
                    "model reported unsupported or uncertain requirements: {}",
                    uncertainties
                        .iter()
                        .take(4)
                        .map(|x| x.chars().take(160).collect::<String>())
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
            let mut tables = BTreeMap::new();
            for t in p.tables {
                let mut columns = BTreeMap::new();
                for c in t.columns {
                    if columns
                        .insert(
                            c.name,
                            composer_integration::Column {
                                kind: c.kind,
                                nullable: false,
                            },
                        )
                        .is_some()
                    {
                        return Err("duplicate column".into());
                    }
                }
                if tables
                    .insert(
                        t.name,
                        composer_integration::Table {
                            columns,
                            primary_key: vec!["id".into()],
                        },
                    )
                    .is_some()
                {
                    return Err("duplicate table".into());
                }
            }
            let mut row_rules: BTreeMap<String, Vec<String>> = BTreeMap::new();
            if p.row_rules.len() > 32 {
                return Err("row-rule proposal exceeds bound".into());
            }
            for rule in p.row_rules {
                let expressions = row_rules.entry(rule.table).or_default();
                if expressions.contains(&rule.expression) {
                    return Err("duplicate inferred rule".into());
                }
                expressions.push(rule.expression);
            }
            let mut inferred = RelationalModel {
                schema: DatabaseSchema { tables },
                foreign_keys: p.foreign_keys,
                row_rules,
                business_rules: p.business_rules,
            };
            if let Some(e) = relational_link_error(&inferred) {
                // Validate table structure independently before asking for a link repair.
                let mut tables_only = inferred.clone();
                tables_only.foreign_keys.clear();
                tables_only.business_rules.clear();
                draft_relational_application(&tables_only)?;
                repair_relational_links(model, requirement, &mut inferred, &e)?;
            }
            let draft = draft_relational_application(&inferred)?;
            Ok(InferredRelationalDraft {
                model: inferred,
                draft,
            })
        })();
        match attempt {
            Ok(d) => return Ok(d),
            Err(e) => error = e,
        }
    }
    Err(error)
}
#[cfg(test)]
mod inference_tests {
    use super::*;
    struct Model(&'static str);
    impl crate::CompositionModel for Model {
        fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
            assert!(input.get("requirement").is_some());
            assert!(input.get("expected").is_none());
            Ok(self.0.into())
        }
    }
    #[test]
    fn excludes_only_exact_negative_scope_clauses() {
        let exclusions = explicit_scope_exclusions("Track assets. No payments or other features.");
        assert!(echoed_exclusion(
            "No payments or other features",
            &exclusions
        ));
        assert!(!echoed_exclusion("payments", &exclusions));
        assert!(!echoed_exclusion("No payments", &exclusions));
        assert!(!echoed_exclusion("unsupported authentication", &exclusions));
        assert!(
            explicit_scope_exclusions("No payments unless approved. Add authentication.")
                .is_empty()
        );
        assert!(explicit_scope_exclusions("No authentication is available yet; add it").is_empty());
        let raw = r#"{"tables":[{"name":"assets","columns":[{"name":"id","kind":"integer"}]}],"foreign_keys":[],"uncertainties":["No payments or other features"]}"#;
        assert!(
            draft_inferred_relational(&Model(raw), "Track assets. No payments or other features.")
                .is_ok()
        );
        assert!(draft_inferred_relational(&Model(raw), "Track assets and payments.").is_err());
    }

    #[test]
    fn validates_model_proposal_without_executing() {
        let d=draft_inferred_relational(&Model(r#"{"tables":[{"name":"tools","columns":[{"name":"id","kind":"integer"},{"name":"label","kind":"text"}]}],"foreign_keys":[],"uncertainties":[]}"#),"Track tools").unwrap();
        assert!(d.model.schema.tables.contains_key("tools"));
        assert!(!d.draft.independently_verified);
        assert!(
            draft_inferred_relational(
                &Model(r#"{"tables":[],"foreign_keys":[],"uncertainties":["unsupported"]}"#),
                "Do unsupported work"
            )
            .is_err()
        );
    }
}

#[path = "relational_evolution.rs"]
mod evolution;
pub use evolution::{RelationalEvolution, RelationalEvolutionPlan, compile_relational_evolution};

pub(crate) fn relational_proposal_schema() -> serde_json::Value {
    let identifier = json!({"type":"string","pattern":"^[a-z][a-z0-9_]{0,47}$"});
    json!({"type":"object","additionalProperties":false,"required":["tables","foreign_keys","uncertainties","row_rules","business_rules"],
    "properties":{
        "tables":{"type":"array","minItems":0,"maxItems":8,"items":{"type":"object","additionalProperties":false,
            "required":["name","columns"],"properties":{"name":identifier.clone(),"columns":{"type":"array","minItems":1,"maxItems":16,
                "items":{"type":"object","additionalProperties":false,"required":["name","kind"],"properties":{"name":identifier.clone(),"kind":{"enum":["integer","text","boolean"]}}}}}}},
        "row_rules":{"type":"array","maxItems":32,"items":{"type":"object","additionalProperties":false,"required":["table","expression"],"properties":{"table":identifier.clone(),"expression":{"type":"string","maxLength":1024}}}},
        "business_rules":{"type":"array","maxItems":16,"items":{"oneOf":[
            {"type":"object","additionalProperties":false,"required":["kind","child_table","foreign_key","child_value","parent_table","parent_value","comparison"],"properties":{"kind":{"const":"parent_compare"},"child_table":identifier.clone(),"foreign_key":identifier.clone(),"child_value":identifier.clone(),"parent_table":identifier.clone(),"parent_value":identifier.clone(),"comparison":{"enum":["le","lt","ge","gt","eq","ne"]}}},
            {"type":"object","additionalProperties":false,"required":["kind","child_table","foreign_key","child_value","parent_table","parent_value","aggregate"],"properties":{"kind":{"const":"aggregate_limit"},"child_table":identifier.clone(),"foreign_key":identifier.clone(),"child_value":{"anyOf":[identifier.clone(),{"type":"null"}]},"parent_table":identifier.clone(),"parent_value":identifier.clone(),"aggregate":{"enum":["sum","count"]}}},
            {"type":"object","additionalProperties":false,"required":["kind","table","column","initial","transitions","allow_delete"],"properties":{"kind":{"const":"state_transition"},"table":identifier.clone(),"column":identifier.clone(),"initial":{"type":"array","minItems":1,"maxItems":16,"items":{"type":"integer"}},"transitions":{"type":"array","maxItems":64,"items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer"}}},"allow_delete":{"type":"boolean"}}}
        ]}},
        "foreign_keys":{"type":"array","maxItems":32,"items":{"type":"object","additionalProperties":false,"required":["table","column","references"],"properties":{"table":identifier.clone(),"column":identifier.clone(),"references":identifier}}},
        "uncertainties":{"type":"array","description":"Empty when all requested clauses are representable. Only actual unsupported or ambiguous requested clauses, never general limitations.","maxItems":8,"items":{"type":"string","maxLength":256}}
    }})
}
#[cfg(test)]
#[test]
fn relational_proposal_schema_matches_deserializer() {
    let schema = relational_proposal_schema();
    assert_eq!(
        schema["required"],
        json!([
            "tables",
            "foreign_keys",
            "uncertainties",
            "row_rules",
            "business_rules"
        ])
    );
    assert_eq!(
        schema["properties"]["tables"]["items"]["properties"]["columns"]["items"]["properties"]["kind"]
            ["enum"],
        json!(["integer", "text", "boolean"])
    );
}

// Only structurally valid relationships are candidates; choosing among them
// remains semantic model work. The acceptance oracle is never an input.
pub(crate) const RELATIONAL_LINK_SYSTEM: &str = "Choose foreign key relationships for the supplied validated tables, using only candidate ids from candidates. A candidate identifies source_table.source_column referencing target_table.id. Include exactly the relationships requested, not merely similar names. Do not add relationships for plain integer fields. Return selected_candidate_ids (array) and uncertainties (array); use empty uncertainties if the request is supported. If any requested relationship is absent from candidates or ambiguous, report it as uncertain. Never invent identifiers.";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkProposal {
    selected_candidate_ids: Vec<String>,
    uncertainties: Vec<String>,
}

pub(crate) fn relational_link_schema(input: &serde_json::Value) -> serde_json::Value {
    let ids = input["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["id"].as_str())
        .collect::<Vec<_>>();
    let choices = if ids.is_empty() {
        json!({"type":"string"})
    } else {
        json!({"enum":ids})
    };
    json!({"type":"object","additionalProperties":false,"required":["selected_candidate_ids","uncertainties"],
        "properties":{"selected_candidate_ids":{"type":"array","maxItems":32,"items":choices},
            "uncertainties":{"type":"array","description":"Empty when all requested clauses are representable. Only actual unsupported or ambiguous requested clauses, never general limitations.","maxItems":8,"items":{"type":"string","maxLength":256}}}})
}

fn relational_link_error(model: &RelationalModel) -> Option<String> {
    let mut seen = BTreeSet::new();
    for f in &model.foreign_keys {
        let Some(table) = model.schema.tables.get(&f.table) else {
            return Some(format!("unknown foreign key source table: {}", f.table));
        };
        if !model.schema.tables.contains_key(&f.references) || f.table == f.references {
            return Some(format!(
                "invalid foreign key target: {}.{} references {}.id",
                f.table, f.column, f.references
            ));
        }
        if f.column == "id"
            || !table
                .columns
                .get(&f.column)
                .is_some_and(|c| c.kind == ColumnType::Integer && !c.nullable)
        {
            return Some(format!(
                "foreign key source must be an existing non-id integer column: {}.{}",
                f.table, f.column
            ));
        }
        if !seen.insert((&f.table, &f.column)) {
            return Some(format!(
                "duplicate foreign key source: {}.{}",
                f.table, f.column
            ));
        }
    }
    None
}

fn repair_relational_links(
    provider: &dyn crate::CompositionModel,
    requirement: &str,
    model: &mut RelationalModel,
    validation_error: &str,
) -> Result<(), String> {
    let mut candidates = Vec::new();
    let mut links = BTreeMap::new();
    for (table, t) in &model.schema.tables {
        for (column, c) in &t.columns {
            if column == "id" || c.kind != ColumnType::Integer || c.nullable {
                continue;
            }
            for target in model.schema.tables.keys().filter(|n| *n != table) {
                if candidates.len() >= 128 {
                    return Err("relationship candidate budget exceeded".into());
                }
                let id = format!("link_{}", candidates.len());
                candidates.push(json!({"id":id,"source_table":table,"source_column":column,"target_table":target}));
                links.insert(
                    id,
                    ForeignKey {
                        table: table.clone(),
                        column: column.clone(),
                        references: target.clone(),
                    },
                );
            }
        }
    }
    if candidates.is_empty() {
        return Err("no valid relationship candidates".into());
    }
    let response=provider.complete(RELATIONAL_LINK_SYSTEM,&json!({
        "requirement":requirement,"validated_tables":model.schema.tables,"candidates":candidates,
        "previous_invalid_relationships":model.foreign_keys,"previous_validation_error":validation_error
    }))?;
    if response.len() > 65536 {
        return Err("link response exceeds bounds".into());
    }
    let p: LinkProposal =
        serde_json::from_str(&response).map_err(|_| "invalid relationship selection JSON")?;
    if !p.uncertainties.is_empty()
        || p.selected_candidate_ids.is_empty()
        || p.selected_candidate_ids.len() > 32
    {
        return Err("relationship selection uncertain or empty".into());
    }
    let mut selected = BTreeSet::new();
    let mut foreign_keys = Vec::new();
    for id in p.selected_candidate_ids {
        if !selected.insert(id.clone()) {
            return Err("duplicate relationship selection".into());
        }
        foreign_keys.push(links.remove(&id).ok_or("unknown relationship candidate")?);
    }
    model.foreign_keys = foreign_keys;
    if let Some(e) = relational_link_error(model) {
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn repairs_only_reviewable_relationship_candidates() {
    struct RepairModel;
    impl crate::CompositionModel for RepairModel {
        fn complete(&self, system: &str, input: &serde_json::Value) -> Result<String, String> {
            if system == RELATIONAL_LINK_SYSTEM {
                assert!(
                    input["previous_validation_error"]
                        .as_str()
                        .unwrap()
                        .contains("source")
                );
                let schema = relational_link_schema(input);
                let id = input["candidates"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|c| c["source_column"] == "owner_id" && c["target_table"] == "owners")
                    .unwrap()["id"]
                    .clone();
                assert!(
                    schema["properties"]["selected_candidate_ids"]["items"]["enum"]
                        .as_array()
                        .unwrap()
                        .contains(&id)
                );
                return Ok(json!({"selected_candidate_ids":[id],"uncertainties":[]}).to_string());
            }
            Ok(r#"{"tables":[{"name":"owners","columns":[{"name":"id","kind":"integer"}]},{"name":"assets","columns":[{"name":"id","kind":"integer"},{"name":"owner_id","kind":"integer"}]}],"foreign_keys":[{"table":"owners","column":"owner_id","references":"assets"}],"uncertainties":[]}"#.into())
        }
    }
    let draft =
        draft_inferred_relational(&RepairModel, "Store assets belonging to owners").unwrap();
    assert_eq!(draft.model.foreign_keys[0].table, "assets");
    assert_eq!(draft.model.foreign_keys[0].references, "owners");
    assert!(!draft.draft.independently_verified);
}

#[cfg(test)]
#[test]
fn inferred_row_rules_compile_and_reject_invalid_expressions() {
    struct RuleModel(&'static str);
    impl crate::CompositionModel for RuleModel {
        fn complete(&self, _: &str, input: &serde_json::Value) -> Result<String, String> {
            assert!(input.get("expected").is_none());
            Ok(json!({"tables":[{"name":"items","columns":[{"name":"id","kind":"integer"},{"name":"count","kind":"integer"}]}],"foreign_keys":[],"uncertainties":[],"row_rules":[{"table":"items","expression":self.0}]}).to_string())
        }
    }
    let d = draft_inferred_relational(
        &RuleModel("ge(count,0)"),
        "Track items with nonnegative count",
    )
    .unwrap();
    assert_eq!(d.model.row_rules["items"], vec!["ge(count,0)"]);
    assert!(d.draft.files["schema.sql"].contains("CHECK"));
    assert!(draft_inferred_relational(&RuleModel("ge(missing,0)"), "Track items").is_err());
    assert!(draft_inferred_relational(&RuleModel("add(count,1)"), "Track items").is_err());
}

#[path = "relational_evidence.rs"]
pub(crate) mod evidence;

#[path = "relational_typed_declarations.rs"]
pub(crate) mod typed_declarations;

#[path = "relational_computed.rs"]
pub(crate) mod computed;
