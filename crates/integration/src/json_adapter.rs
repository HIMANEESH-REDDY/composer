//! Deterministic typed JSON boundary adapter. No model-generated executable
//! expressions or unreviewed source are accepted.
use crate::ApiScalar;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JsonAdapterField {
    pub source: String,
    pub target: String,
    pub kind: ApiScalar,
}

fn field_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !matches!(s, "__proto__" | "constructor" | "prototype")
}

/// Generate a standalone Python JSON process adapter from an explicitly
/// reviewed bijective scalar-field mapping. The caller must still submit the
/// resulting source to the independent capsule and pipeline verifier.
pub fn compile_json_adapter(fields: &[JsonAdapterField]) -> Result<String, String> {
    if fields.is_empty() || fields.len() > 32 {
        return Err("adapter field count out of bounds".into());
    }
    let mut sources = BTreeSet::new();
    let mut targets = BTreeSet::new();
    let mut rows = Vec::new();
    for f in fields {
        if !field_name(&f.source)
            || !field_name(&f.target)
            || !sources.insert(&f.source)
            || !targets.insert(&f.target)
        {
            return Err("invalid or duplicate adapter field".into());
        }
        let kind = match f.kind {
            ApiScalar::Integer => "integer",
            ApiScalar::Boolean => "boolean",
            ApiScalar::Text => "text",
        };
        rows.push(format!("    ({:?}, {:?}, {:?}),", f.source, f.target, kind));
    }
    Ok(format!(
        r#"import json
import sys

FIELDS = [
{}
]

def unique_object(pairs):
    out = {{}}
    for key, value in pairs:
        if key in out:
            raise ValueError("duplicate field")
        out[key] = value
    return out

def adapt(value):
    if type(value) is not dict or set(value) != {{row[0] for row in FIELDS}}:
        raise ValueError("invalid input shape")
    out = {{}}
    for source, target, kind in FIELDS:
        item = value[source]
        if kind == "integer":
            valid = type(item) is int and -9007199254740991 <= item <= 9007199254740991
        elif kind == "boolean":
            valid = type(item) is bool
        else:
            valid = type(item) is str
        if not valid:
            raise ValueError("invalid scalar type")
        out[target] = item
    return out

def main():
    raw = sys.stdin.buffer.read(1048577)
    if len(raw) > 1048576:
        raise ValueError("input exceeds size limit")
    value = json.loads(raw, object_pairs_hook=unique_object)
    result = json.dumps(adapt(value), ensure_ascii=True, allow_nan=False, separators=(",", ":"))
    if len(result) > 1048576:
        raise ValueError("output exceeds size limit")
    print(result)

if __name__ == "__main__":
    main()
"#,
        rows.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adapter_rejects_duplicate_or_unsafe_names() {
        let field = JsonAdapterField {
            source: "amount".into(),
            target: "value".into(),
            kind: ApiScalar::Integer,
        };
        assert!(
            compile_json_adapter(std::slice::from_ref(&field))
                .unwrap()
                .contains("def adapt(value)")
        );
        assert!(compile_json_adapter(&[field.clone(), field.clone()]).is_err());
        let mut bad = field;
        bad.target = "a\nprint".into();
        assert!(compile_json_adapter(&[bad]).is_err());
    }
}
