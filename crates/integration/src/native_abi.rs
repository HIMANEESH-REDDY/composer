//! Compile a reviewed scalar C++ signature into a C ABI and ctypes client.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAbiSpec {
    pub header: String,
    pub function: String,
    pub arity: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativeAbiDraft {
    pub header: String,
    pub cpp: String,
    pub python: String,
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Fixed int64_t inputs and output, with a separate status result.
/// Compiler checks exact upstream overload; exceptions cannot cross the C ABI.
/// The generator does not authorize compilation or attest upstream provenance.
pub fn compile_native_abi(spec: &NativeAbiSpec) -> Result<NativeAbiDraft, String> {
    if !(1..=4).contains(&spec.arity)
        || !identifier(&spec.function)
        || spec.function.starts_with("composer_")
        || !spec.header.strip_suffix(".hpp").is_some_and(identifier)
        || spec.header == "composer_abi.hpp"
    {
        return Err("unsupported native ABI specification".into());
    }
    let types = vec!["int64_t"; spec.arity].join(", ");
    let params = (0..spec.arity)
        .map(|i| format!("int64_t arg{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let args = (0..spec.arity)
        .map(|i| format!("arg{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let header = format!(
        r#"#ifndef COMPOSER_ABI_H
#define COMPOSER_ABI_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {{
#endif
int32_t composer_invoke({params}, int64_t *out);
#ifdef __cplusplus
}}
#endif
#endif
"#
    );
    let cpp = format!(
        r#"#include "composer_abi.h"
#include "{source_header}"
#include <type_traits>
using Expected = int64_t (*)({types});
static_assert(std::is_same_v<decltype(&::{function}), Expected>, "ABI signature mismatch");
extern "C" int32_t composer_invoke({params}, int64_t *out) {{
    if (!out) return 1;
    try {{
        *out = ::{function}({args});
        return 0;
    }} catch (...) {{
        return 2;
    }}
}}
"#,
        source_header = spec.header,
        function = spec.function
    );
    let python = format!(
        r#"import ctypes

def invoke(library, *args):
    if len(args) != {arity} or any(type(v) is not int or not -(1 << 63) <= v < (1 << 63) for v in args):
        raise ValueError("invalid int64 arguments")
    fn = library.composer_invoke
    fn.argtypes = [ctypes.c_int64] * {arity} + [ctypes.POINTER(ctypes.c_int64)]
    fn.restype = ctypes.c_int32
    output = ctypes.c_int64()
    if fn(*args, ctypes.byref(output)) != 0:
        raise RuntimeError("native invocation failed")
    return output.value
"#,
        arity = spec.arity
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
    #[test]
    fn native_abi_rejects_untrusted_syntax() {
        let spec = NativeAbiSpec {
            header: "math.hpp".into(),
            function: "sum".into(),
            arity: 2,
        };
        let draft = compile_native_abi(&spec).unwrap();
        assert!(draft.cpp.contains("static_assert"));
        assert!(draft.python.contains("ctypes.c_int64"));
        let mut bad = spec.clone();
        bad.header = "../math.hpp".into();
        assert!(compile_native_abi(&bad).is_err());
        bad = spec.clone();
        bad.function = "sum();".into();
        assert!(compile_native_abi(&bad).is_err());
        bad = spec;
        bad.arity = 0;
        assert!(compile_native_abi(&bad).is_err());
    }
}
