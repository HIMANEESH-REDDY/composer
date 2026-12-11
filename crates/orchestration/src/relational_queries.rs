use super::RelationalModel;
use composer_integration::{ApiBindings, ApiScalar, append_list_binding};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Fixed page and equality-filter routes; one-hop joins along declared FKs only.
pub(super) fn append_queries(
    model: &RelationalModel,
    bindings: &mut ApiBindings,
    routes: &mut BTreeMap<String, Value>,
) -> Result<(), String> {
    for (table, def) in &model.schema.tables {
        let row = def
            .columns
            .iter()
            .map(|(k, c)| Ok((k.clone(), super::scalar(c.kind)?)))
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        let mut add = |suffix: &str,
                       filter: Option<&str>,
                       join: Option<(&str, &str)>|
         -> Result<(), String> {
            let mut req = BTreeMap::from([
                ("limit".into(), ApiScalar::Integer),
                ("offset".into(), ApiScalar::Integer),
            ]);
            if let Some(f) = filter {
                req.insert("match_value".into(), row[f]);
            }
            let mut out = row.clone();
            let mut aliases = BTreeMap::new();
            if let Some((_, parent)) = join {
                for (k, c) in &model.schema.tables[parent].columns {
                    let preferred = format!("parent_{k}");
                    let key = if preferred.len() <= 48 && !out.contains_key(&preferred) {
                        preferred
                    } else {
                        (0..64)
                            .map(|i| format!("joined_field_{i}"))
                            .find(|candidate| !out.contains_key(candidate))
                            .ok_or("join alias budget exceeded")?
                    };
                    out.insert(key.clone(), super::scalar(c.kind)?);
                    aliases.insert(k.clone(), key);
                }
            }
            let name = format!("{table}_{suffix}");
            let path = format!("/api/{table}/{suffix}");
            append_list_binding(bindings, &name, &path, &req, &out)?;
            routes.insert(
                path,
                json!({"table":table,"operation":suffix,"query":true,"filter":filter,
                "join":join.map(|(column,parent)|json!({"column":column,"parent":parent,"aliases":aliases})),
                "request":req,"response":out,"name":name}),
            );
            Ok(())
        };
        add("page", None, None)?;
        for k in def.columns.keys() {
            add(&format!("by_{k}"), Some(k), None)?;
        }
        for fk in model.foreign_keys.iter().filter(|fk| &fk.table == table) {
            add(
                &format!("join_{}", fk.column),
                None,
                Some((&fk.column, &fk.references)),
            )?;
        }
    }
    Ok(())
}
