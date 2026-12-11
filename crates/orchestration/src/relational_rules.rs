//! Row-local boolean invariants lowered from the existing typed expression IR.
use super::{Field, expression};
use crate::reference_contract::{Binary, Expr, Unary};
use composer_integration::{ColumnType, Table};

/// Only comparison and boolean operators are admitted. Arithmetic, text
/// collation, lists and functions are deliberately excluded from SQL lowering
/// because their database semantics can differ from the reference interpreter.
pub(crate) fn compile_row_rule(table: &Table, rule: &str) -> Result<String, String> {
    if rule.is_empty() || rule.len() > 1024 {
        return Err("invalid row rule size".into());
    }
    let fields = table
        .columns
        .iter()
        .map(|(name, col)| {
            let ty = match col.kind {
                ColumnType::Integer => "i64",
                ColumnType::Boolean => "bool",
                ColumnType::Text => "String",
                _ => return Err("unsupported row-rule column type".to_string()),
            };
            if col.nullable {
                return Err("nullable row-rule columns unsupported".into());
            }
            Ok(Field {
                name: name.clone(),
                ty: ty.into(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let value = expression(rule, &fields, "bool")?;
    let e: Expr = serde_json::from_value(value).map_err(|_| "invalid typed row rule")?;
    fn lower(e: &Expr, fields: &[Field]) -> Result<String, String> {
        match e {
            Expr::Input { index } => {
                let f = fields.get(*index).ok_or("invalid rule input")?;
                if !matches!(f.ty.as_str(), "i64" | "bool")
                    || !f
                        .name
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_lowercase)
                    || !f
                        .name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                {
                    return Err("row rules support integer and boolean fields only".into());
                }
                Ok(format!("\"{}\"", f.name))
            }
            Expr::Integer { value } if (-9007199254740991..=9007199254740991).contains(value) => {
                Ok(value.to_string())
            }
            Expr::Boolean { value } => Ok(if *value { "TRUE" } else { "FALSE" }.into()),
            Expr::Unary {
                op: Unary::Not,
                value,
            } => Ok(format!("(NOT {})", lower(value, fields)?)),
            Expr::Binary { op, left, right } => {
                let token = match op {
                    Binary::Eq => "=",
                    Binary::Ne => "<>",
                    Binary::Lt => "<",
                    Binary::Le => "<=",
                    Binary::Gt => ">",
                    Binary::Ge => ">=",
                    Binary::And => "AND",
                    Binary::Or => "OR",
                    _ => return Err("unsupported row-rule operator".into()),
                };
                Ok(format!(
                    "({} {} {})",
                    lower(left, fields)?,
                    token,
                    lower(right, fields)?
                ))
            }
            _ => Err("unsupported row-rule expression".into()),
        }
    }
    lower(&e, &fields)
}
