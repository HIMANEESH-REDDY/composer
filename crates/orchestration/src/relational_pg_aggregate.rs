//! Experimental PostgreSQL lowering. Do not promote without live contention
//! and direct-DML acceptance. One private writer row serializes all mutations.
use super::AggregateKind;
use super::business::{int_field, q};
use super::{BusinessRule, RelationalModel};
use serde_json::{Value, json};

pub(super) fn compile(model: &RelationalModel) -> Result<(Vec<String>, Value), String> {
    // Reuse all existing typed schema, relationship and field validation.
    super::business::compile(model)?;
    if model.business_rules.is_empty() {
        return Err("aggregate candidate requires at least one aggregate rule".into());
    }
    let mut checks = String::new();
    for rule in &model.business_rules {
        let BusinessRule::AggregateLimit {
            child_table,
            foreign_key,
            child_value,
            parent_table,
            parent_value,
            aggregate,
        } = rule
        else {
            return Err("PostgreSQL candidate admits aggregate rules only".into());
        };
        let ct = q(child_table)?;
        let pt = q(parent_table)?;
        let fk = int_field(model, child_table, foreign_key)?;
        let limit = int_field(model, parent_table, parent_value)?;
        let expr = match (aggregate, child_value) {
            (AggregateKind::Sum, Some(value)) => format!(
                "COALESCE(SUM(c.{}), 0)",
                int_field(model, child_table, value)?
            ),
            (AggregateKind::Count, None) => "COUNT(*)".into(),
            _ => return Err("invalid aggregate contract".into()),
        };
        // PostgreSQL SUM(bigint) returns numeric, avoiding bigint overflow.
        checks.push_str(&format!("IF EXISTS (SELECT 1 FROM public.{pt} p WHERE (SELECT {expr} FROM public.{ct} c WHERE c.{fk} = p.id) > p.{limit}) THEN RAISE EXCEPTION 'business rule rejected' USING ERRCODE = '23514'; END IF;\n"));
    }
    let lock_body = "BEGIN\nUPDATE composer_business.writer_guard SET epoch = NOT epoch WHERE singleton;\nIF NOT FOUND THEN RAISE EXCEPTION 'missing writer guard'; END IF;\nRETURN NULL;\nEND;";
    let check_body = format!("BEGIN\n{checks}RETURN NULL;\nEND;");
    let mut ddl = vec![
        "CREATE SCHEMA composer_business;".into(),
        "REVOKE ALL ON SCHEMA composer_business FROM PUBLIC;".into(),
        "CREATE TABLE composer_business.writer_guard (singleton boolean PRIMARY KEY CHECK (singleton), epoch boolean NOT NULL);".into(),
        "INSERT INTO composer_business.writer_guard VALUES (TRUE,FALSE);".into(),
        "REVOKE ALL ON TABLE composer_business.writer_guard FROM PUBLIC;".into(),
    ];
    for (name, body) in [
        ("lock_writer", lock_body),
        ("check_rules", check_body.as_str()),
    ] {
        ddl.push(format!("CREATE FUNCTION composer_business.{name}() RETURNS trigger LANGUAGE plpgsql VOLATILE SECURITY DEFINER SET search_path = pg_catalog AS $composer$\n{body}\n$composer$;"));
        ddl.push(format!(
            "REVOKE ALL ON FUNCTION composer_business.{name}() FROM PUBLIC;"
        ));
    }
    // BEFORE statement obtains a transactional write lock before domain writes.
    // The volatile AFTER function observes a fresh READ COMMITTED snapshot.
    // A concurrent update of the guard row under stronger isolation aborts
    // rather than silently admitting a stale snapshot. No automatic retry.
    for table in model.schema.tables.keys() {
        let table = q(table)?;
        for (name, timing, function) in [
            ("composer_business_lock", "BEFORE", "lock_writer"),
            ("composer_business_check", "AFTER", "check_rules"),
        ] {
            ddl.push(format!("CREATE TRIGGER {name} {timing} INSERT OR UPDATE OR DELETE OR TRUNCATE ON public.{table} FOR EACH STATEMENT EXECUTE FUNCTION composer_business.{function}();"));
            ddl.push(format!(
                "ALTER TABLE public.{table} ENABLE ALWAYS TRIGGER {name};"
            ));
        }
    }
    Ok((
        ddl,
        json!({"lock_writer":format!("\n{lock_body}\n"),"check_rules":format!("\n{check_body}\n")}),
    ))
}
