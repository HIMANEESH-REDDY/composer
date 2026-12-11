//! Opt-in read-only, row-local integer projections for the SQLite compiler.
use super::*;
use composer_integration::{ApiBindings, append_list_binding};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputedOperation {
    Add,
    Subtract,
    Multiply,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputedField {
    pub table: String,
    pub name: String,
    pub left: String,
    pub operation: ComputedOperation,
    pub right: String,
}
/// Separate model contract: existing relational consumers reject these extra fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputedRelationalModel {
    pub schema: DatabaseSchema,
    #[serde(default)]
    pub foreign_keys: Vec<ForeignKey>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub row_rules: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub business_rules: Vec<BusinessRule>,
    pub computed_fields: Vec<ComputedField>,
}
impl ComputedRelationalModel {
    pub(crate) fn from_model(model: &RelationalModel, fields: Vec<ComputedField>) -> Self {
        Self {
            schema: model.schema.clone(),
            foreign_keys: model.foreign_keys.clone(),
            row_rules: model.row_rules.clone(),
            business_rules: model.business_rules.clone(),
            computed_fields: fields,
        }
    }
    fn base(&self) -> RelationalModel {
        RelationalModel {
            schema: self.schema.clone(),
            foreign_keys: self.foreign_keys.clone(),
            row_rules: self.row_rules.clone(),
            business_rules: self.business_rules.clone(),
        }
    }
}
pub fn draft_computed_relational_application(
    model: &ComputedRelationalModel,
) -> Result<crate::FullstackDraft, String> {
    if model.computed_fields.is_empty() {
        return Err("computed projection requires at least one field".into());
    }
    draft_relational_application_with_dialect(&model.base(), false, false, &model.computed_fields)
}
pub(super) fn append_computed(
    model: &RelationalModel,
    fields: &[ComputedField],
    bindings: &mut ApiBindings,
    routes: &mut BTreeMap<String, Value>,
) -> Result<(), String> {
    if fields.len() > 16 {
        return Err("computed field budget exceeded".into());
    }
    let mut groups: BTreeMap<&str, Vec<&ComputedField>> = BTreeMap::new();
    let mut names = BTreeSet::new();
    for field in fields {
        let table = model
            .schema
            .tables
            .get(&field.table)
            .ok_or("unknown computed table")?;
        if table.columns.contains_key(&field.name)
            || !names.insert((&field.table, &field.name))
            || ![&field.left, &field.right].iter().all(|n| {
                table
                    .columns
                    .get(*n)
                    .is_some_and(|c| c.kind == ColumnType::Integer && !c.nullable)
            })
        {
            return Err(
                "computed field requires unique non-stored name and stored integer operands".into(),
            );
        }
        groups.entry(&field.table).or_default().push(field);
    }
    for (table, fields) in groups {
        if fields.len() > 8 {
            return Err("computed per-table budget exceeded".into());
        }
        let mut response = model.schema.tables[table]
            .columns
            .iter()
            .map(|(n, c)| Ok((n.clone(), scalar(c.kind)?)))
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        for f in &fields {
            response.insert(f.name.clone(), ApiScalar::Integer);
        }
        let request = BTreeMap::from([
            ("limit".into(), ApiScalar::Integer),
            ("offset".into(), ApiScalar::Integer),
        ]);
        let name = format!("{table}_computed");
        let path = format!("/api/{table}/computed");
        append_list_binding(bindings, &name, &path, &request, &response)?;
        routes.insert(path,json!({"table":table,"operation":"computed","query":true,"filter":null,"join":null,"computed_fields":fields,"request":request,"response":response,"name":name}));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> ComputedRelationalModel {
        serde_json::from_value(json!({"schema":{"tables":{"measurements":{"columns":{"id":{"kind":"integer"},"width":{"kind":"integer"},"height":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}},"computed_fields":[{"table":"measurements","name":"area","left":"width","operation":"multiply","right":"height"}]})).unwrap()
    }
    #[test]
    fn computed_fields_are_read_only_typed_projections() {
        let m = fixture();
        let d = draft_computed_relational_application(&m).unwrap();
        assert!(!d.files["schema.sql"].contains("area"));
        assert!(d.files["client.mts"].contains("call_measurements_computed"));
        let v: Value = serde_json::from_str(&d.files["openapi.json"]).unwrap();
        assert_eq!(
            v["paths"]["/api/measurements/computed"]["post"]["responses"]["200"]["content"]["application/json"]
                ["schema"]["items"]["properties"]["area"]["type"],
            "integer"
        );
        assert!(v["paths"]["/api/measurements/create"]["post"]["requestBody"]["content"]["application/json"]["schema"]["properties"].get("area").is_none());
        assert!(serde_json::from_str::<RelationalModel>(&d.files["schema.json"]).is_err());
    }
    #[test]
    fn computed_fields_reject_collisions_and_invalid_operands() {
        for (name, left) in [
            ("width", "width"),
            ("area", "label"),
            ("area", "missing"),
            ("area", "area"),
            ("bad;sql", "width"),
        ] {
            let mut m = fixture();
            m.computed_fields[0].name = name.into();
            m.computed_fields[0].left = left.into();
            assert!(draft_computed_relational_application(&m).is_err());
        }
        let mut m = fixture();
        m.computed_fields.push(m.computed_fields[0].clone());
        assert!(draft_computed_relational_application(&m).is_err());
        assert!(serde_json::from_value::<ComputedOperation>(json!("eval")).is_err());
    }
}
