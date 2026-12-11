//! Bounded HTTP/SQLite construction from the existing controlled requirement compiler.
use super::{draft_application_sources, parse_requirement, py_string};
use composer_integration::{
    ApiEndpoint, ApiMethod, ApiScalar, Column, ColumnType, DatabaseSchema, SchemaMigrationRequest,
    SqlDialect, Table, compile_api_bindings, compile_schema_migration,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct FullstackDraft {
    pub files: BTreeMap<String, String>,
    pub execution_authorized: bool,
    pub independently_verified: bool,
    pub assurance: &'static str,
}

fn scalar(ty: &str) -> Result<(ApiScalar, ColumnType), String> {
    match ty {
        "i64" => Ok((ApiScalar::Integer, ColumnType::Integer)),
        "String" => Ok((ApiScalar::Text, ColumnType::Text)),
        "bool" => Ok((ApiScalar::Boolean, ColumnType::Boolean)),
        _ => Err("HTTP/SQLite construction supports scalar state and operations only".into()),
    }
}

fn valid_initial(value: &Value, kind: &str) -> bool {
    match kind {
        "i64" => value
            .as_i64()
            .is_some_and(|v| (-9007199254740991..=9007199254740991).contains(&v)),
        "String" => value.as_str().is_some_and(|v| v.len() <= 256),
        "bool" => value.is_boolean(),
        _ => false,
    }
}

/// Uses the same parsed architecture and deterministic component source as
/// draft_application_sources. Independent acceptance is deliberately not an input.
pub fn draft_fullstack_application(
    requirement: &str,
    initial: &Value,
) -> Result<FullstackDraft, String> {
    let layout = parse_requirement(requirement)?;
    let object = initial
        .as_object()
        .ok_or("initial state must be an object")?;
    if object.len() != layout.state_fields.len()
        || layout.state_fields.iter().any(|f| {
            matches!(f.name.as_str(), "composer_id" | "result")
                || !object.get(&f.name).is_some_and(|v| valid_initial(v, &f.ty))
        })
    {
        return Err("invalid initial state or reserved state field".into());
    }
    let mut columns = BTreeMap::from([(
        "composer_id".into(),
        Column {
            kind: ColumnType::Integer,
            nullable: false,
        },
    )]);
    let mut response = BTreeMap::new();
    for f in &layout.state_fields {
        let (api, db) = scalar(&f.ty)?;
        columns.insert(
            f.name.clone(),
            Column {
                kind: db,
                nullable: false,
            },
        );
        response.insert(f.name.clone(), api);
    }
    let mut endpoints = Vec::new();
    let mut routes = BTreeMap::new();
    for (i, c) in layout.components.iter().enumerate() {
        if !c.database_additions.is_empty() {
            return Err("separate row effects require coordinated transaction support".into());
        }
        let request = c
            .operation_fields
            .iter()
            .map(|f| Ok((f.name.clone(), scalar(&f.ty)?.0)))
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        let mut result = response.clone();
        result.insert("result".into(), scalar(&c.result_type)?.0);
        let path = format!("/api/{}", c.name);
        endpoints.push(ApiEndpoint {
            name: c.name.clone(),
            path: path.clone(),
            method: ApiMethod::Post,
            request,
            response: result,
        });
        routes.insert(
            path,
            json!({"index":i,"fields":c.operation_fields,"result_type":c.result_type}),
        );
    }
    let bindings = compile_api_bindings(&endpoints)?;
    let schema = DatabaseSchema {
        tables: BTreeMap::from([(
            "application_state".into(),
            Table {
                columns,
                primary_key: vec!["composer_id".into()],
            },
        )]),
    };
    let migration = compile_schema_migration(&SchemaMigrationRequest {
        dialect: SqlDialect::Sqlite,
        current: DatabaseSchema::default(),
        desired: schema.clone(),
    })?;
    let config = json!({"fields":layout.state_fields,"initial":initial,"routes":routes,"schema":schema,"ddl":migration.transactional_sql});
    let draft = draft_application_sources(requirement)?;
    let mut files = BTreeMap::new();
    let mut server = include_str!("fullstack_runtime.py").to_owned();
    server.push_str(&format!(
        "\nCONFIG = json.loads({})\n",
        py_string(&config.to_string())
    ));
    let mut handlers = Vec::new();
    for (i, c) in draft.components.into_iter().enumerate() {
        files.insert(format!("component_{i}.py"), c.source);
        server.push_str(&format!(
            "from component_{i} import transform as transform_{i}\n"
        ));
        handlers.push(format!("transform_{i}"));
    }
    server.push_str(&format!(
        "HANDLERS = [{}]\nif __name__ == '__main__':\n    main()\n",
        handlers.join(", ")
    ));
    files.insert("server.py".into(), server);
    files.insert("client.mts".into(), bindings.typescript);
    files.insert(
        "openapi.json".into(),
        serde_json::to_string_pretty(&bindings.openapi).map_err(|e| e.to_string())?,
    );
    files.insert("schema.sql".into(), migration.transactional_sql);
    files.insert(
        "schema.json".into(),
        serde_json::to_string_pretty(&schema).map_err(|e| e.to_string())?,
    );
    Ok(FullstackDraft {
        files,
        execution_authorized: false,
        independently_verified: false,
        assurance: "bounded controlled requirement HTTP/SQLite draft; independent runtime verification required",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const REQ: &str = "State count as integer.\nComponent add_count.\nAccept amount as integer.\nResult as integer.\nUpdate count to add(count,amount).\nReturn add(count,amount).\nEnd.\nComponent read_count.\nResult as integer.\nReturn count.\nEnd.";
    #[test]
    fn infers_and_connects_contracts() {
        let d = draft_fullstack_application(REQ, &json!({"count":0})).unwrap();
        assert!(!d.independently_verified && !d.execution_authorized);
        assert!(d.files["schema.sql"].contains("\"count\" INTEGER NOT NULL"));
        assert!(d.files["client.mts"].contains("call_add_count"));
        assert!(d.files["server.py"].contains("from component_1 import transform"));
        assert_eq!(
            d.files,
            draft_fullstack_application(REQ, &json!({"count":0}))
                .unwrap()
                .files
        );
    }
    #[test]
    fn rejects_unsupported_and_invalid_initial_state() {
        assert!(draft_fullstack_application(REQ, &json!({"count":9007199254740992i64})).is_err());
        assert!(draft_fullstack_application(REQ, &json!({"count":true})).is_err());
        assert!(
            draft_fullstack_application(
                &REQ.replace(
                    "Return count.",
                    "Add to row count the value 1.\nReturn count."
                ),
                &json!({"count":0})
            )
            .is_err()
        );
    }
}
