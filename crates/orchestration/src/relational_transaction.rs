//! Bridge reviewed generated relational models to the shared PostgreSQL verifier.
use crate::{RelationalModel, draft_relational_application};
use composer_integration::{
    RelationalPostgresParticipant, RelationalPostgresTransaction,
    verify_relational_postgres_transaction,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratedRelationalParticipant {
    pub model: RelationalModel,
    pub image_id: String,
    pub table: String,
    pub record: BTreeMap<String, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratedRelationalTransaction {
    pub first: GeneratedRelationalParticipant,
    pub second: GeneratedRelationalParticipant,
}
fn lower(p: &GeneratedRelationalParticipant) -> Result<RelationalPostgresParticipant, String> {
    let draft = draft_relational_application(&p.model)?;
    if p.model.schema.tables.len() != 1
        || !p.model.foreign_keys.is_empty()
        || !p.model.row_rules.is_empty()
        || !p.model.business_rules.is_empty()
        || !draft.files.contains_key("server.py")
    {
        return Err("bounded PostgreSQL acceptance requires one generated table per participant, no foreign keys".into());
    }
    Ok(RelationalPostgresParticipant {
        image_id: p.image_id.clone(),
        schema: p.model.schema.clone(),
        table: p.table.clone(),
        row: p.record.clone(),
    })
}
pub fn verify_generated_relational_transaction(
    c: &GeneratedRelationalTransaction,
    journal_root: &Path,
) -> Result<Value, String> {
    let contract = RelationalPostgresTransaction {
        first: lower(&c.first)?,
        second: lower(&c.second)?,
    };
    verify_relational_postgres_transaction(&contract, journal_root).map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lowers_generated_model_without_executing_http() {
        let p:GeneratedRelationalParticipant=serde_json::from_value(serde_json::json!({"model":{"schema":{"tables":{"items":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}}},"image_id":"unused","table":"items","record":{"id":1,"label":"test"}})).unwrap();
        let c = lower(&p).unwrap();
        assert_eq!(c.schema, p.model.schema);
        assert_eq!(c.row, p.record);
    }
}
