//! Typed relational insert acceptance using the existing disposable PostgreSQL runtime.
use super::*;
use crate::{
    ColumnType, DatabaseSchema, SchemaMigrationRequest, SqlDialect, compile_schema_migration,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelationalPostgresParticipant {
    pub image_id: String,
    pub schema: DatabaseSchema,
    pub table: String,
    pub row: BTreeMap<String, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelationalPostgresTransaction {
    pub first: RelationalPostgresParticipant,
    pub second: RelationalPostgresParticipant,
}
fn invalid(message: &str) -> PolyglotError {
    PolyglotError::InvalidOutput(message.into())
}
fn quote_identifier(s: &str) -> Result<String, PolyglotError> {
    if s.len() > 63
        || !s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        || !s
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(invalid("invalid relational identifier"));
    }
    Ok(format!("\"{s}\""))
}
fn plan(p: &RelationalPostgresParticipant) -> Result<(String, String), PolyglotError> {
    if p.schema.tables.len() != 1 {
        return Err(invalid("one table per participant required"));
    }
    let ddl = compile_schema_migration(&SchemaMigrationRequest {
        dialect: SqlDialect::Postgres,
        current: DatabaseSchema::default(),
        desired: p.schema.clone(),
    })
    .map_err(PolyglotError::InvalidOutput)?;
    let table = p
        .schema
        .tables
        .get(&p.table)
        .ok_or_else(|| invalid("unknown insert table"))?;
    if table.primary_key != ["id"]
        || table.columns.len() > 16
        || !table
            .columns
            .get("id")
            .is_some_and(|c| c.kind == ColumnType::Integer)
        || p.row.len() != table.columns.len()
    {
        return Err(invalid("invalid typed insert shape"));
    }
    let mut names = Vec::new();
    let mut values = Vec::new();
    for (name, c) in &table.columns {
        if c.nullable {
            return Err(invalid("nullable transaction column unsupported"));
        }
        let v = p
            .row
            .get(name)
            .ok_or_else(|| invalid("missing record column"))?;
        let value = match c.kind {
            ColumnType::Integer => v
                .as_i64()
                .filter(|x| (-9007199254740991..=9007199254740991).contains(x))
                .map(|x| x.to_string()),
            ColumnType::Boolean => v.as_bool().map(|b| b.to_string()),
            ColumnType::Text => v
                .as_str()
                .filter(|x| x.len() <= 256 && !x.contains('\0'))
                .map(|x| {
                    let hex = x
                        .as_bytes()
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>();
                    format!("convert_from(decode('{hex}','hex'),'UTF8')")
                }),
            _ => None,
        }
        .ok_or_else(|| invalid("invalid record value"))?;
        names.push(quote_identifier(name)?);
        values.push(value);
    }
    let insert = format!(
        "INSERT INTO public.{} ({}) VALUES ({});",
        quote_identifier(&p.table)?,
        names.join(","),
        values.join(",")
    );
    Ok((ddl.transactional_sql, insert))
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ParticipantDecision {
    name: String,
    container_id: String,
    gid: String,
    table: String,
    row: BTreeMap<String, Value>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    version: u8,
    action: String,
    participants: Vec<ParticipantDecision>,
}
fn observe(name: &str, table: &str) -> Result<Value, PolyglotError> {
    let sql = format!(
        "SELECT COALESCE(jsonb_agg(to_jsonb(t) ORDER BY t.id),'[]'::jsonb) FROM (SELECT * FROM public.{} ORDER BY id LIMIT 2) t;",
        quote_identifier(table)?
    );
    Ok(serde_json::from_str(&DisposablePostgres::query_named(
        name, &sql,
    )?)?)
}
fn recover(path: &Path) -> Result<Value, PolyglotError> {
    let bytes = fs::read(path)?;
    if bytes.len() > 65536 {
        return Err(invalid("relational journal exceeds bound"));
    }
    let envelope: Value = serde_json::from_slice(&bytes)?;
    let record: Decision = serde_json::from_value(envelope["decision"].clone())?;
    use sha2::{Digest, Sha256};
    if envelope["sha256"] != format!("{:x}", Sha256::digest(serde_json::to_vec(&record)?))
        || record.version != 1
        || record.action != "commit"
        || record.participants.len() != 2
        || record.participants[0].name == record.participants[1].name
        || record.participants[0].gid == record.participants[1].gid
    {
        return Err(invalid("invalid relational commit journal"));
    }
    // Validate both identities before replaying either participant.
    for p in &record.participants {
        if DisposablePostgres::container_id(&p.name)? != p.container_id {
            return Err(invalid("participant identity changed"));
        }
        quote_identifier(&p.table)?;
        DisposablePostgres::prepared_count_named(&p.name, &p.gid)?;
    }
    let mut replayed = 0;
    for p in &record.participants {
        let before = json!([]);
        let after = json!([p.row]);
        replayed += usize::from(recover_prepared_participant(
            &p.name,
            &p.gid,
            &before,
            &after,
            || observe(&p.name, &p.table),
        )?);
    }
    Ok(json!({"participants_verified":2,"commits_replayed":replayed}))
}

/// Acceptance only: two compiler-typed inserts, on isolated temporary PostgreSQL
/// instances. Reuses the existing prepared-transaction recovery primitive.
pub fn verify_relational_postgres_transaction(
    c: &RelationalPostgresTransaction,
    journal_root: &Path,
) -> Result<Value, PolyglotError> {
    let plans = [plan(&c.first)?, plan(&c.second)?];
    let network = PrivateServiceNetwork::create()?;
    let a = DisposablePostgres::start_as(&c.first.image_id, &network, "composer-db")?;
    let b = DisposablePostgres::start_as(&c.second.image_id, &network, "composer-db-secondary")?;
    let mut record = Decision {
        version: 1,
        action: "commit".into(),
        participants: Vec::new(),
    };
    for ((db, p), (ddl, insert)) in [(&a, &c.first), (&b, &c.second)].into_iter().zip(plans) {
        db.query("DROP TABLE public.state;")?;
        db.query(&ddl)?;
        check_schema_catalog(&db.query(SCHEMA_CATALOG)?, &p.schema)?;
        let gid = Uuid::new_v4().simple().to_string();
        record.participants.push(ParticipantDecision {
            name: db.name.clone(),
            container_id: DisposablePostgres::container_id(&db.name)?,
            gid: gid.clone(),
            table: p.table.clone(),
            row: p.row.clone(),
        });
        db.query(&format!("BEGIN; {insert} PREPARE TRANSACTION '{gid}';"))?;
        if db.prepared_count(&gid)? != 1 || observe(&db.name, &p.table)? != json!([]) {
            return Err(invalid("prepared rows are not isolated"));
        }
    }
    use sha2::{Digest, Sha256};
    let envelope = json!({"sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&record)?)),"decision":record});
    let bytes = serde_json::to_vec(&envelope)?;
    let path = sync_commit_journal(journal_root, &bytes, 65536)?;
    // Deliberate interruption after first participant commit. Only replay
    // performs the second commit. The disposable participants are cleaned up.
    a.query(&format!("COMMIT PREPARED '{}'", record.participants[0].gid))?;
    let recovery = recover(&path)?;
    let again = recover(&path)?;
    if recovery["commits_replayed"] != 1 || again["commits_replayed"] != 0 {
        return Err(invalid("unexpected relational replay result"));
    }
    a.remove()?;
    b.remove()?;
    network.remove()?;
    Ok(
        json!({"scope":"typed relational inserts on two disposable PostgreSQL participants; no HTTP integration","recovery":recovery,"idempotent_replay":again,"durable_decision":true}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(image: &str) -> RelationalPostgresTransaction {
        serde_json::from_value(json!({"first":{"image_id":image,"schema":{"tables":{"orders":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}},"table":"orders","row":{"id":1,"label":"O'Reilly"}},
        "second":{"image_id":image,"schema":{"tables":{"receipts":{"columns":{"id":{"kind":"integer"},"paid":{"kind":"boolean"}},"primary_key":["id"]}}},"table":"receipts","row":{"id":2,"paid":true}}})).unwrap()
    }
    #[test]
    fn typed_plan_rejects_invalid_data() {
        let mut c = fixture("unused");
        let (_, sql) = plan(&c.first).unwrap();
        assert!(sql.contains("convert_from(decode("));
        assert!(!sql.contains("O'Reilly"));
        c.second.row.insert("paid".into(), json!(1));
        assert!(plan(&c.second).is_err());
    }
    #[test]
    #[ignore = "requires two isolated local PostgreSQL instances"]
    fn live_relational_postgres_two_phase() {
        let c = fixture(&std::env::var("COMPOSER_POSTGRES_IMAGE_ID").unwrap());
        let path = std::env::temp_dir().join(format!(
            "composer-relational-2pc-{}",
            Uuid::new_v4().simple()
        ));
        let result = verify_relational_postgres_transaction(&c, &path);
        if path.exists() {
            fs::remove_dir_all(path).unwrap();
        }
        let p = result.unwrap();
        assert_eq!(p["recovery"]["commits_replayed"], 1);
        assert_eq!(p["idempotent_replay"]["commits_replayed"], 0);
    }
}
