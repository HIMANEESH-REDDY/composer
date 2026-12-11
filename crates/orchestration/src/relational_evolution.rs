//! Additive evolution of reviewed relational models. No destructive DDL.
use super::{RelationalModel, draft_relational_application};
use composer_integration::ColumnType;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelationalEvolution {
    pub current: RelationalModel,
    pub desired: RelationalModel,
    #[serde(default)]
    pub defaults: BTreeMap<String, BTreeMap<String, Value>>,
}
#[derive(Debug, Serialize)]
pub struct RelationalEvolutionPlan {
    pub statements: Vec<String>,
    pub current: RelationalModel,
    pub desired: RelationalModel,
    pub defaults: BTreeMap<String, BTreeMap<String, Value>>,
}
fn literal(value: &Value, kind: ColumnType) -> Result<String, String> {
    match kind {
        ColumnType::Integer => value
            .as_i64()
            .filter(|v| (-9007199254740991..=9007199254740991).contains(v))
            .map(|v| v.to_string()),
        ColumnType::Boolean => value
            .as_bool()
            .map(|v| if v { "1".into() } else { "0".into() }),
        ColumnType::Text => value
            .as_str()
            .filter(|v| v.len() <= 256 && !v.chars().any(char::is_control))
            .map(|v| format!("'{}'", v.replace('\'', "''"))),
        _ => None,
    }
    .ok_or_else(|| "invalid typed backfill default".into())
}
fn fk_set(model: &RelationalModel) -> BTreeSet<(&str, &str, &str)> {
    model
        .foreign_keys
        .iter()
        .map(|f| (f.table.as_str(), f.column.as_str(), f.references.as_str()))
        .collect()
}
pub fn compile_relational_evolution(
    request: &RelationalEvolution,
) -> Result<RelationalEvolutionPlan, String> {
    if !request.current.row_rules.is_empty()
        || !request.desired.row_rules.is_empty()
        || !request.current.business_rules.is_empty()
        || !request.desired.business_rules.is_empty()
    {
        return Err(
            "row-rule schema evolution requires independent constraint and data validation".into(),
        );
    }
    // Both models must independently pass the existing relational compiler.
    draft_relational_application(&request.current)?;
    let desired = draft_relational_application(&request.desired)?;
    let old = &request.current.schema.tables;
    let new = &request.desired.schema.tables;
    let old_fks = fk_set(&request.current);
    let new_fks = fk_set(&request.desired);
    if !old_fks.is_subset(&new_fks)
        || new_fks
            .difference(&old_fks)
            .any(|(t, _, _)| old.contains_key(*t))
    {
        return Err("foreign-key changes on existing tables require reviewed rebuild".into());
    }
    let mut used = BTreeSet::new();
    let mut statements = Vec::new();
    for (table, prev) in old {
        let next = new.get(table).ok_or("table removal rejected")?;
        if prev.primary_key != next.primary_key {
            return Err("key change rejected".into());
        }
        for (col, definition) in &prev.columns {
            if next.columns.get(col) != Some(definition) {
                return Err("column removal or change rejected".into());
            }
        }
        for (col, definition) in &next.columns {
            if prev.columns.contains_key(col) {
                continue;
            }
            let default = request
                .defaults
                .get(table)
                .and_then(|m| m.get(col))
                .ok_or("new required column needs typed default")?;
            let val = literal(default, definition.kind)?;
            let kind = match definition.kind {
                ColumnType::Text => "TEXT",
                ColumnType::Integer | ColumnType::Boolean => "INTEGER",
                _ => return Err("unsupported kind".into()),
            };
            let check = if definition.kind == ColumnType::Boolean {
                format!(" CHECK (\"{col}\" IN (0, 1))")
            } else {
                String::new()
            };
            statements.push(format!("ALTER TABLE main.\"{table}\" ADD COLUMN \"{col}\" {kind} NOT NULL DEFAULT {val}{check};"));
            used.insert((table.as_str(), col.as_str()));
        }
    }
    let supplied: BTreeSet<_> = request
        .defaults
        .iter()
        .flat_map(|(t, cols)| cols.keys().map(move |c| (t.as_str(), c.as_str())))
        .collect();
    if supplied != used {
        return Err("unused or unexpected defaults".into());
    }
    // Reuse exact compiler-produced CREATE TABLE statements, including FKs.
    for (table, _) in new.iter().filter(|(t, _)| !old.contains_key(*t)) {
        let prefix = format!("CREATE TABLE main.\"{table}\" (");
        let line = desired.files["schema.sql"]
            .lines()
            .find(|s| s.starts_with(&prefix))
            .ok_or("missing generated table DDL")?;
        statements.push(line.into());
    }
    Ok(RelationalEvolutionPlan {
        statements,
        current: request.current.clone(),
        desired: request.desired.clone(),
        defaults: request.defaults.clone(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn req() -> RelationalEvolution {
        serde_json::from_value(json!({"current":{"schema":{"tables":{"notes":{"columns":{"id":{"kind":"integer"}},"primary_key":["id"]}}}},"desired":{"schema":{"tables":{"notes":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}}},"defaults":{"notes":{"label":"O'Reilly"}}})).unwrap()
    }
    #[test]
    fn typed_defaults_and_no_drops() {
        let mut r = req();
        let p = compile_relational_evolution(&r).unwrap();
        assert!(p.statements[0].contains("DEFAULT 'O''Reilly'"));
        r.defaults.clear();
        assert!(compile_relational_evolution(&r).is_err());
        let mut r = req();
        std::mem::swap(&mut r.current, &mut r.desired);
        assert!(compile_relational_evolution(&r).is_err());
    }
}
