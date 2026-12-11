//! Deterministic, additive schema compiler. No model-supplied SQL is executed.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnType {
    Integer,
    Text,
    Boolean,
    Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub kind: ColumnType,
    #[serde(default)]
    pub nullable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub columns: BTreeMap<String, Column>,
    pub primary_key: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseSchema {
    pub tables: BTreeMap<String, Table>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SqlDialect {
    Postgres,
    Sqlite,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchemaMigrationRequest {
    pub dialect: SqlDialect,
    pub current: DatabaseSchema,
    pub desired: DatabaseSchema,
}

#[derive(Debug, Clone, Serialize)]
pub struct SchemaMigration {
    pub statements: Vec<String>,
    pub transactional_sql: String,
}

fn identifier(name: &str) -> Result<String, String> {
    let mut bytes = name.bytes();
    if name.len() > 63
        || !bytes.next().is_some_and(|c| c.is_ascii_lowercase())
        || !bytes.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        || name.starts_with("sqlite_")
        || name.starts_with("pg_")
    {
        return Err(format!("invalid schema identifier: {name:?}"));
    }
    Ok(format!("\"{name}\""))
}

fn validate(schema: &DatabaseSchema) -> Result<(), String> {
    if schema.tables.len() > 32 {
        return Err("too many tables".into());
    }
    for (name, table) in &schema.tables {
        identifier(name)?;
        if table.columns.is_empty()
            || table.columns.len() > 64
            || table.primary_key.is_empty()
            || table.primary_key.len() > 8
        {
            return Err(format!("invalid column/key count in {name}"));
        }
        for col in table.columns.keys() {
            identifier(col)?;
        }
        let mut seen = std::collections::BTreeSet::new();
        for key in &table.primary_key {
            if !seen.insert(key) || !table.columns.get(key).is_some_and(|c| !c.nullable) {
                return Err(format!("invalid primary key in {name}"));
            }
        }
    }
    Ok(())
}

fn definition(name: &str, col: &Column, dialect: SqlDialect) -> Result<String, String> {
    let kind = match (dialect, col.kind) {
        (SqlDialect::Postgres, ColumnType::Integer) => "BIGINT",
        (SqlDialect::Sqlite, ColumnType::Integer) => "INTEGER",
        (_, ColumnType::Text) => "TEXT",
        (SqlDialect::Postgres, ColumnType::Boolean) => "BOOLEAN",
        (SqlDialect::Sqlite, ColumnType::Boolean) => "INTEGER",
        (SqlDialect::Postgres, ColumnType::Bytes) => "BYTEA",
        (SqlDialect::Sqlite, ColumnType::Bytes) => "BLOB",
    };
    let name = identifier(name)?;
    let check = if matches!(
        (dialect, col.kind),
        (SqlDialect::Sqlite, ColumnType::Boolean)
    ) {
        format!(" CHECK ({name} IN (0, 1))")
    } else {
        String::new()
    };
    Ok(format!(
        "{name} {kind}{}{check}",
        if col.nullable { "" } else { " NOT NULL" }
    ))
}

fn table_name(name: &str, dialect: SqlDialect) -> Result<String, String> {
    let name = identifier(name)?;
    Ok(match dialect {
        SqlDialect::Postgres => format!("\"public\".{name}"),
        SqlDialect::Sqlite => format!("main.{name}"),
    })
}

/// Generates transactional DDL, but does not apply it or assert database state.
/// Rejects drops, renames, type/nullability changes and required new columns.
pub fn compile_schema_migration(
    request: &SchemaMigrationRequest,
) -> Result<SchemaMigration, String> {
    validate(&request.current)?;
    validate(&request.desired)?;
    let dialect = request.dialect;
    let mut statements = Vec::new();
    for (name, old) in &request.current.tables {
        let new = request
            .desired
            .tables
            .get(name)
            .ok_or_else(|| format!("table removal rejected: {name}"))?;
        if old.primary_key != new.primary_key {
            return Err(format!("primary key change rejected: {name}"));
        }
        for (col, def) in &old.columns {
            if new.columns.get(col) != Some(def) {
                return Err(format!("column removal/change rejected: {name}.{col}"));
            }
        }
    }
    for (name, table) in &request.desired.tables {
        let target = table_name(name, dialect)?;
        if let Some(old) = request.current.tables.get(name) {
            for (col, def) in &table.columns {
                if !old.columns.contains_key(col) {
                    if !def.nullable {
                        return Err(format!(
                            "required new column needs a reviewed backfill: {name}.{col}"
                        ));
                    }
                    statements.push(format!(
                        "ALTER TABLE {target} ADD COLUMN {};",
                        definition(col, def, dialect)?
                    ));
                }
            }
        } else {
            let mut defs = table
                .columns
                .iter()
                .map(|(n, c)| definition(n, c, dialect))
                .collect::<Result<Vec<_>, _>>()?;
            let keys = table
                .primary_key
                .iter()
                .map(|n| identifier(n))
                .collect::<Result<Vec<_>, _>>()?;
            defs.push(format!("PRIMARY KEY ({})", keys.join(", ")));
            let strict = if matches!(dialect, SqlDialect::Sqlite) {
                " STRICT"
            } else {
                ""
            };
            statements.push(format!(
                "CREATE TABLE {target} ({}){strict};",
                defs.join(", ")
            ));
        }
    }
    let transactional_sql = if statements.is_empty() {
        String::new()
    } else {
        format!("BEGIN;\n{}\nCOMMIT;\n", statements.join("\n"))
    };
    Ok(SchemaMigration {
        statements,
        transactional_sql,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> SchemaMigrationRequest {
        serde_json::from_value(serde_json::json!({
            "dialect":"postgres", "current":{"tables":{}},
            "desired":{"tables":{"items":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text","nullable":true}},"primary_key":["id"]}}}
        })).unwrap()
    }
    #[test]
    fn deterministic_create_and_noop() {
        let mut r = request();
        let p = compile_schema_migration(&r).unwrap();
        assert_eq!(
            p.statements,
            vec![
                "CREATE TABLE \"public\".\"items\" (\"id\" BIGINT NOT NULL, \"label\" TEXT, PRIMARY KEY (\"id\"));"
            ]
        );
        r.current = r.desired.clone();
        assert!(compile_schema_migration(&r).unwrap().statements.is_empty());
    }
    #[test]
    fn additive_only() {
        let mut r = request();
        r.current = r.desired.clone();
        r.desired.tables.get_mut("items").unwrap().columns.insert(
            "active".into(),
            Column {
                kind: ColumnType::Boolean,
                nullable: true,
            },
        );
        assert_eq!(
            compile_schema_migration(&r).unwrap().statements,
            vec!["ALTER TABLE \"public\".\"items\" ADD COLUMN \"active\" BOOLEAN;"]
        );
        r.desired
            .tables
            .get_mut("items")
            .unwrap()
            .columns
            .get_mut("active")
            .unwrap()
            .nullable = false;
        assert!(compile_schema_migration(&r).is_err());
        r.desired = DatabaseSchema::default();
        assert!(compile_schema_migration(&r).is_err());
    }
    #[test]
    fn rejects_untrusted_identifiers_and_invalid_keys() {
        let mut r = request();
        let table = r.desired.tables.remove("items").unwrap();
        r.desired.tables.insert("items;drop table".into(), table);
        assert!(compile_schema_migration(&r).is_err());
        let mut r = request();
        r.desired.tables.get_mut("items").unwrap().primary_key = vec!["label".into()];
        assert!(compile_schema_migration(&r).is_err());
    }
    #[test]
    fn sqlite_strict_boolean() {
        let mut r = request();
        r.dialect = SqlDialect::Sqlite;
        r.desired.tables.get_mut("items").unwrap().columns.insert(
            "active".into(),
            Column {
                kind: ColumnType::Boolean,
                nullable: true,
            },
        );
        let sql = compile_schema_migration(&r).unwrap().transactional_sql;
        assert!(sql.contains("CHECK (\"active\" IN (0, 1))"));
        assert!(sql.contains(" STRICT;"));
    }
}
