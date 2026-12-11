//! Bounded structured values across an ownership-neutral byte ABI.
use crate::NativeAbiDraft;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WireSchema {
    I64,
    F64,
    Boolean,
    Text,
    Array { items: Box<WireSchema> },
    Record { fields: Vec<WireField> },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireField {
    pub name: String,
    pub schema: WireSchema,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructuredNativeAbiSpec {
    pub header: String,
    pub function: String,
    pub parameters: Vec<WireSchema>,
    pub result: WireSchema,
}
fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn cpp_type(s: &WireSchema, depth: usize, count: &mut usize) -> Result<String, String> {
    *count += 1;
    if depth > 8 || *count > 128 {
        return Err("schema exceeds bounds".into());
    }
    Ok(match s {
        WireSchema::I64 => "int64_t".into(),
        WireSchema::F64 => "double".into(),
        WireSchema::Boolean => "bool".into(),
        WireSchema::Text => "std::string".into(),
        WireSchema::Array { items } => {
            format!("std::vector<{}>", cpp_type(items, depth + 1, count)?)
        }
        WireSchema::Record { fields } => {
            let mut seen = BTreeSet::new();
            if !(1..=16).contains(&fields.len())
                || fields.iter().any(|f| {
                    !ident(&f.name)
                        || !seen.insert(&f.name)
                        || matches!(f.name.as_str(), "constructor" | "prototype")
                })
            {
                return Err("invalid record fields".into());
            }
            let types = fields
                .iter()
                .map(|f| cpp_type(&f.schema, depth + 1, count))
                .collect::<Result<Vec<_>, _>>()?;
            format!("std::tuple<{}>", types.join(", "))
        }
    })
}
/// Structured arguments are borrowed only within the synchronous C++ call.
/// The result is returned by value and serialized into caller-owned memory.
/// This is not an adapter for arbitrary compiler-specific struct layouts.
pub fn compile_structured_native_abi(
    s: &StructuredNativeAbiSpec,
) -> Result<NativeAbiDraft, String> {
    if !(1..=4).contains(&s.parameters.len())
        || !ident(&s.function)
        || s.function.starts_with("composer_")
        || !s.header.strip_suffix(".hpp").is_some_and(ident)
        || s.header.starts_with("composer_")
    {
        return Err("invalid structured signature".into());
    }
    let mut count = 0;
    let types = s
        .parameters
        .iter()
        .map(|t| cpp_type(t, 0, &mut count))
        .collect::<Result<Vec<_>, _>>()?;
    let result = cpp_type(&s.result, 0, &mut count)?;
    let params = s
        .parameters
        .iter()
        .zip(&types)
        .map(|(s, t)| match s {
            WireSchema::I64 | WireSchema::F64 | WireSchema::Boolean => t.clone(),
            _ => format!("const {t}&"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let args = (0..types.len())
        .map(|i| format!("a{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let reads = types
        .iter()
        .enumerate()
        .map(|(i, t)| format!("        auto a{i}=Codec<{t}>::read(reader);\n"))
        .collect::<String>();
    let header=r#"#ifndef COMPOSER_STRUCTURED_ABI_H
#define COMPOSER_STRUCTURED_ABI_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
int32_t composer_invoke(const uint8_t *input, uint32_t size, uint8_t *output, uint32_t capacity, uint32_t *written);
#ifdef __cplusplus
}
#endif
#endif
"#.into();
    let cpp = format!(
        r#"#include "composer_abi.h"
{wire}
#include "{source}"
using namespace composer_wire;
using Expected = {result} (*)({params});
static_assert(std::is_same_v<decltype(&::{function}), Expected>, "ABI signature mismatch");
extern "C" int32_t composer_invoke(const uint8_t *input, uint32_t size, uint8_t *output, uint32_t capacity, uint32_t *written) {{
    if (!input || !output || !written || !size || size>LIMIT || capacity>LIMIT) return 1;
    try {{
        Reader reader{{input,size}};
{reads}        if (reader.left) return 3;
        auto value=::{function}({args});
        Writer writer;
        Codec<{result}>::write(writer,value);
        if (writer.bytes.size()>capacity) return 4;
        std::memcpy(output,writer.bytes.data(),writer.bytes.size());
        *written=static_cast<uint32_t>(writer.bytes.size());
        return 0;
    }} catch (const Invalid&) {{ return 3; }} catch (...) {{ return 2; }}
}}
"#,
        wire = include_str!("structured_native_wire.hpp.inc"),
        source = s.header,
        function = s.function
    );
    let parameters = serde_json::to_string(&s.parameters).map_err(|e| e.to_string())?;
    let schema = serde_json::to_string(&s.result).map_err(|e| e.to_string())?;
    let python = format!(
        "{}\nPARAMETERS=json.loads(r'''{}''')\nRESULT=json.loads(r'''{}''')\n",
        include_str!("structured_native_wire.py.inc"),
        parameters,
        schema
    );
    Ok(NativeAbiDraft {
        header,
        cpp,
        python,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn record() -> WireSchema {
        WireSchema::Record {
            fields: vec![
                WireField {
                    name: "label".into(),
                    schema: WireSchema::Text,
                },
                WireField {
                    name: "matrix".into(),
                    schema: WireSchema::Array {
                        items: Box::new(WireSchema::Array {
                            items: Box::new(WireSchema::F64),
                        }),
                    },
                },
            ],
        }
    }
    #[test]
    fn nested_record_abi() {
        let s = StructuredNativeAbiSpec {
            header: "bridge.hpp".into(),
            function: "transform".into(),
            parameters: vec![record(), WireSchema::I64],
            result: record(),
        };
        let d = compile_structured_native_abi(&s).unwrap();
        assert!(
            d.cpp.contains(
                "const std::tuple<std::string, std::vector<std::vector<double>>>&, int64_t"
            )
        );
        assert!(d.cpp.contains("if (reader.left) return 3"));
        assert!(d.python.contains("matrix"));
    }
    #[test]
    fn invalid_schema_rejected() {
        let mut s = StructuredNativeAbiSpec {
            header: "bridge.hpp".into(),
            function: "transform".into(),
            parameters: vec![record()],
            result: record(),
        };
        let WireSchema::Record { fields } = &mut s.result else {
            unreachable!()
        };
        fields.push(fields[0].clone());
        assert!(compile_structured_native_abi(&s).is_err());
        s.result = WireSchema::Text;
        for _ in 0..10 {
            s.result = WireSchema::Array {
                items: Box::new(s.result),
            };
        }
        assert!(compile_structured_native_abi(&s).is_err());
    }
}
