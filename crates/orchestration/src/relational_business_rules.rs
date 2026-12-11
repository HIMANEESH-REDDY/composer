//! Bounded database-enforced business invariants for SQLite.
use super::RelationalModel;
use composer_integration::ColumnType;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BusinessRule {
    ParentCompare {
        child_table: String,
        foreign_key: String,
        child_value: String,
        parent_table: String,
        parent_value: String,
        comparison: Comparison,
    },
    AggregateLimit {
        child_table: String,
        foreign_key: String,
        child_value: Option<String>,
        parent_table: String,
        parent_value: String,
        aggregate: AggregateKind,
    },
    StateTransition {
        table: String,
        column: String,
        initial: Vec<i64>,
        transitions: Vec<[i64; 2]>,
        allow_delete: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AggregateKind {
    Sum,
    Count,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    Le,
    Lt,
    Ge,
    Gt,
    Eq,
    Ne,
}

pub(super) fn q(name: &str) -> Result<String, String> {
    if name.is_empty()
        || name.len() > 48
        || !name.as_bytes()[0].is_ascii_lowercase()
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err("invalid business rule identifier".into());
    }
    Ok(format!("\"{name}\""))
}

pub(super) fn int_field(
    model: &RelationalModel,
    table: &str,
    column: &str,
) -> Result<String, String> {
    q(table)?;
    let field = model
        .schema
        .tables
        .get(table)
        .and_then(|t| t.columns.get(column))
        .ok_or("unknown business rule field")?;
    if field.kind != ColumnType::Integer || field.nullable {
        return Err("business rules require nonnullable integer fields".into());
    }
    q(column)
}

fn safe_int(x: i64) -> bool {
    (-9007199254740991..=9007199254740991).contains(&x)
}

pub(super) fn compile(model: &RelationalModel) -> Result<BTreeMap<String, String>, String> {
    if model.business_rules.len() > 16 {
        return Err("business rule budget exceeded".into());
    }
    let mut triggers = BTreeMap::new();
    let mut state_fields = BTreeSet::new();
    for (i, rule) in model.business_rules.iter().enumerate() {
        let mut trigger = |suffix: &str,
                           event: &str,
                           table: &str,
                           condition: &str|
         -> Result<(), String> {
            let name = format!("composer_business_{i}_{suffix}");
            let sql = format!(
                "CREATE TRIGGER \"{name}\" {event} ON {} WHEN {condition} BEGIN SELECT RAISE(ABORT, 'business rule rejected'); END",
                q(table)?
            );
            triggers.insert(name, sql);
            Ok(())
        };
        match rule {
            BusinessRule::ParentCompare {
                child_table,
                foreign_key,
                child_value,
                parent_table,
                parent_value,
                comparison,
            } => {
                if child_table == parent_table
                    || !model.foreign_keys.iter().any(|fk| {
                        &fk.table == child_table
                            && &fk.column == foreign_key
                            && &fk.references == parent_table
                    })
                {
                    return Err(
                        "business comparison requires a declared non-self foreign key".into(),
                    );
                }
                let fk = int_field(model, child_table, foreign_key)?;
                let child = int_field(model, child_table, child_value)?;
                let parent = int_field(model, parent_table, parent_value)?;
                let ct = q(child_table)?;
                let pt = q(parent_table)?;
                let op = match comparison {
                    Comparison::Le => "<=",
                    Comparison::Lt => "<",
                    Comparison::Ge => ">=",
                    Comparison::Gt => ">",
                    Comparison::Eq => "=",
                    Comparison::Ne => "<>",
                };
                // Missing parent is independently rejected by the declared FK.
                let child_bad = format!(
                    "EXISTS (SELECT 1 FROM {pt} AS p WHERE p.id = NEW.{fk} AND NOT (NEW.{child} {op} p.{parent}))"
                );
                trigger("child_insert", "BEFORE INSERT", child_table, &child_bad)?;
                trigger("child_update", "BEFORE UPDATE", child_table, &child_bad)?;
                let parent_bad = format!(
                    "EXISTS (SELECT 1 FROM {ct} AS c WHERE c.{fk} = OLD.id AND NOT (c.{child} {op} NEW.{parent}))"
                );
                trigger("parent_update", "BEFORE UPDATE", parent_table, &parent_bad)?;
            }
            BusinessRule::AggregateLimit {
                child_table,
                foreign_key,
                child_value,
                parent_table,
                parent_value,
                aggregate,
            } => {
                if child_table == parent_table
                    || !model.foreign_keys.iter().any(|fk| {
                        &fk.table == child_table
                            && &fk.column == foreign_key
                            && &fk.references == parent_table
                    })
                {
                    return Err("aggregate limit requires a declared non-self foreign key".into());
                }
                let fk = int_field(model, child_table, foreign_key)?;
                let limit = int_field(model, parent_table, parent_value)?;
                let ct = q(child_table)?;
                let pt = q(parent_table)?;
                let aggregate_sql = match (aggregate, child_value) {
                    (AggregateKind::Sum, Some(value)) => {
                        let field = int_field(model, child_table, value)?;
                        format!("COALESCE(SUM(c.{field}),0)")
                    }
                    (AggregateKind::Count, None) => "COUNT(*)".into(),
                    _ => {
                        return Err(
                            "aggregate sum requires an integer field; count accepts no field"
                                .into(),
                        );
                    }
                };
                // AFTER triggers inspect the actual new state. Both groups must
                // be checked on reparenting; removing a negative summand can
                // increase the old group's total.
                let violation = |group: &str| {
                    format!(
                        "EXISTS (SELECT 1 FROM {pt} AS p WHERE p.id = {group} AND (SELECT {aggregate_sql} FROM {ct} AS c WHERE c.{fk} = p.id) > p.{limit})"
                    )
                };
                let new_group = violation(&format!("NEW.{fk}"));
                let old_group = violation(&format!("OLD.{fk}"));
                trigger("aggregate_insert", "AFTER INSERT", child_table, &new_group)?;
                trigger(
                    "aggregate_update",
                    "AFTER UPDATE",
                    child_table,
                    &format!("({new_group}) OR ({old_group})"),
                )?;
                trigger("aggregate_delete", "AFTER DELETE", child_table, &old_group)?;
                let parent_group = violation("NEW.id");
                trigger(
                    "aggregate_parent_insert",
                    "AFTER INSERT",
                    parent_table,
                    &parent_group,
                )?;
                trigger(
                    "aggregate_parent_update",
                    "AFTER UPDATE",
                    parent_table,
                    &parent_group,
                )?;
            }
            BusinessRule::StateTransition {
                table,
                column,
                initial,
                transitions,
                allow_delete,
            } => {
                let col = int_field(model, table, column)?;
                if column == "id"
                    || !state_fields.insert((table, column))
                    || initial.is_empty()
                    || initial.len() > 16
                    || transitions.len() > 64
                    || !initial.iter().copied().all(safe_int)
                    || !transitions.iter().flatten().copied().all(safe_int)
                    || initial.iter().collect::<BTreeSet<_>>().len() != initial.len()
                    || transitions.iter().collect::<BTreeSet<_>>().len() != transitions.len()
                {
                    return Err("invalid state-transition contract".into());
                }
                let start = initial
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                trigger(
                    "initial",
                    "BEFORE INSERT",
                    table,
                    &format!("NEW.{col} NOT IN ({start})"),
                )?;
                let edges = transitions
                    .iter()
                    .map(|[a, b]| format!("(OLD.{col} = {a} AND NEW.{col} = {b})"))
                    .collect::<Vec<_>>();
                let allowed = if edges.is_empty() {
                    "0".to_string()
                } else {
                    edges.join(" OR ")
                };
                trigger(
                    "transition",
                    "BEFORE UPDATE",
                    table,
                    &format!("OLD.{col} <> NEW.{col} AND NOT ({allowed})"),
                )?;
                if !allow_delete {
                    trigger("delete", "BEFORE DELETE", table, "1")?;
                }
            }
        }
    }
    Ok(triggers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn model() -> RelationalModel {
        serde_json::from_value(json!({"schema":{"tables":{
            "parents":{"columns":{"id":{"kind":"integer"},"capacity":{"kind":"integer"}},"primary_key":["id"]},
            "children":{"columns":{"id":{"kind":"integer"},"parent_id":{"kind":"integer"},"quantity":{"kind":"integer"},"state":{"kind":"integer"}},"primary_key":["id"]}
        }},"foreign_keys":[{"table":"children","column":"parent_id","references":"parents"}],"business_rules":[
            {"kind":"parent_compare","child_table":"children","foreign_key":"parent_id","child_value":"quantity","parent_table":"parents","parent_value":"capacity","comparison":"le"},
            {"kind":"state_transition","table":"children","column":"state","initial":[0],"transitions":[[0,1],[1,2]],"allow_delete":false}
        ]})).unwrap()
    }
    #[test]
    fn business_rules_compile_with_all_mutation_guards() {
        let m = model();
        let triggers = compile(&m).unwrap();
        assert_eq!(triggers.len(), 6);
        let draft = super::super::draft_relational_application(&m).unwrap();
        for sql in triggers.values() {
            assert!(draft.files["schema.sql"].contains(sql));
        }
        assert!(super::super::draft_postgres_relational_application(&m).is_err());
        assert!(!draft.independently_verified);
    }
    #[test]
    fn aggregate_rules_validate_fields_and_generate_all_mutation_guards() {
        let mut m = model();
        m.business_rules = vec![BusinessRule::AggregateLimit {
            child_table: "children".into(),
            foreign_key: "parent_id".into(),
            child_value: Some("quantity".into()),
            parent_table: "parents".into(),
            parent_value: "capacity".into(),
            aggregate: AggregateKind::Sum,
        }];
        let triggers = compile(&m).unwrap();
        assert_eq!(triggers.len(), 5);
        assert!(
            triggers
                .values()
                .any(|sql| sql.contains("AFTER DELETE") && sql.contains("OLD."))
        );
        assert!(triggers.values().any(|sql| sql.contains("AFTER UPDATE")
            && sql.contains("NEW.")
            && sql.contains("OLD.")));
        let draft = super::super::draft_relational_application(&m).unwrap();
        assert!(draft.files["server.py"].contains("joined_field_0"));
        if let BusinessRule::AggregateLimit { child_value, .. } = &mut m.business_rules[0] {
            *child_value = None;
        }
        assert!(compile(&m).is_err());
    }
    #[test]
    fn business_rules_reject_missing_fk_and_invalid_state_values() {
        let mut m = model();
        m.foreign_keys.clear();
        assert!(compile(&m).is_err());
        let mut m = model();
        if let BusinessRule::StateTransition { initial, .. } = &mut m.business_rules[1] {
            initial.push(i64::MAX);
        }
        assert!(compile(&m).is_err());
    }
}
