//! Reviewed, fixed-width native ABI with bounded copy-in/copy-out vectors.
use crate::NativeAbiDraft;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeValue {
    I32,
    U32,
    I64,
    U64,
    F64,
    F64Vector,
}

impl NativeValue {
    fn scalar(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::I32 => ("int32_t", "c_int32", "i32"),
            Self::U32 => ("uint32_t", "c_uint32", "u32"),
            Self::I64 => ("int64_t", "c_int64", "i64"),
            Self::U64 => ("uint64_t", "c_uint64", "u64"),
            Self::F64 | Self::F64Vector => ("double", "c_double", "f64"),
        }
    }
    fn vector(self) -> bool {
        matches!(self, Self::F64Vector)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnedNativeAbiSpec {
    pub header: String,
    pub function: String,
    pub parameters: Vec<NativeValue>,
    pub result: NativeValue,
}

fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Draft only. No foreign allocations or borrowed pointers survive a call.
/// Vector input is copied into a local C++ value; output uses caller storage.
pub fn compile_owned_native_abi(s: &OwnedNativeAbiSpec) -> Result<NativeAbiDraft, String> {
    if !(1..=4).contains(&s.parameters.len())
        || !ident(&s.function)
        || s.function.starts_with("composer_")
        || !s.header.strip_suffix(".hpp").is_some_and(ident)
        || s.header.starts_with("composer_")
    {
        return Err("invalid native signature".into());
    }
    let mut params = Vec::new();
    let mut native = Vec::new();
    let mut args = Vec::new();
    let mut checks = String::new();
    let mut copies = String::new();
    let mut kinds = Vec::new();
    for (i, t) in s.parameters.iter().copied().enumerate() {
        let (c, _, kind) = t.scalar();
        if t.vector() {
            params.push(format!("const double *a{i}, uint32_t n{i}"));
            native.push("const std::vector<double>&".to_string());
            checks.push_str(&format!(
                "    if (n{i}>4096 || (n{i} && !a{i})) return 3;\n"
            ));
            copies.push_str(&format!("        std::vector<double> v{i}; if (n{i}) v{i}.assign(a{i}, a{i}+n{i});\n        for (double x:v{i}) if (!std::isfinite(x)) return 3;\n"));
            args.push(format!("v{i}"));
            kinds.push("\"vector\"".to_string());
        } else {
            params.push(format!("{c} a{i}"));
            native.push(c.into());
            args.push(format!("a{i}"));
            if matches!(t, NativeValue::F64) {
                checks.push_str(&format!("    if (!std::isfinite(a{i})) return 3;\n"));
            }
            kinds.push(format!("\"{kind}\""));
        }
    }
    let (result, _, kind) = s.result.scalar();
    let (ret, result_kind, write) = if s.result.vector() {
        params.push("double *out, uint32_t capacity, uint32_t *written".into());
        checks.push_str("    if (!written || capacity>4096 || (capacity && !out)) return 1;\n");
        (
            "std::vector<double>",
            "vector",
            "        if (value.size()>capacity) return 4;\n        for (double x:value) if (!std::isfinite(x)) return 3;\n        for (size_t i=0;i<value.size();++i) out[i]=value[i];\n        *written=static_cast<uint32_t>(value.size());\n",
        )
    } else {
        params.push(format!("{result} *out"));
        checks.push_str("    if (!out) return 1;\n");
        (
            result,
            kind,
            if matches!(s.result, NativeValue::F64) {
                "        if (!std::isfinite(value)) return 3;\n        *out=value;\n"
            } else {
                "        *out=value;\n"
            },
        )
    };
    let params = params.join(", ");
    let native = native.join(", ");
    let args = args.join(", ");
    let kinds = kinds.join(", ");
    let header = format!(
        r#"#ifndef COMPOSER_OWNED_ABI_H
#define COMPOSER_OWNED_ABI_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {{
#endif
int32_t composer_invoke({params});
#ifdef __cplusplus
}}
#endif
#endif
"#
    );
    let cpp = format!(
        r#"#include "composer_abi.h"
#include "{header}"
#include <vector>
#include <cmath>
#include <cstddef>
#include <type_traits>
using Expected = {ret} (*)({native});
static_assert(std::is_same_v<decltype(&::{function}), Expected>, "ABI signature mismatch");
extern "C" int32_t composer_invoke({params}) {{
{checks}    try {{
{copies}        const auto value=::{function}({args});
{write}        return 0;
    }} catch (...) {{ return 2; }}
}}
"#,
        header = s.header,
        function = s.function
    );
    let python = format!(
        r#"import ctypes as c
import math
KINDS = [{kinds}]
RESULT = "{result_kind}"
TYPES = {{"i32":c.c_int32,"u32":c.c_uint32,"i64":c.c_int64,"u64":c.c_uint64,"f64":c.c_double}}
BOUNDS = {{"i32":(-(1<<31),(1<<31)-1),"u32":(0,(1<<32)-1),"i64":(-(1<<63),(1<<63)-1),"u64":(0,(1<<64)-1)}}
def invoke(library, *args):
    if len(args)!=len(KINDS):
        raise ValueError("wrong arity")
    types, values = [], []
    for kind, value in zip(KINDS,args):
        if kind=="vector":
            if type(value) is not list or len(value)>4096 or any(type(x) is not float or not math.isfinite(x) for x in value):
                raise ValueError("invalid vector")
            data=(c.c_double*len(value))(*value)
            types.extend([c.POINTER(c.c_double),c.c_uint32])
            values.extend([data,len(value)])
        else:
            valid=(type(value) is float and math.isfinite(value)) if kind=="f64" else (type(value) is int and BOUNDS[kind][0]<=value<=BOUNDS[kind][1])
            if not valid:
                raise ValueError("invalid scalar")
            types.append(TYPES[kind])
            values.append(value)
    fn=library.composer_invoke
    fn.restype=c.c_int32
    if RESULT=="vector":
        output=(c.c_double*4096)()
        written=c.c_uint32()
        fn.argtypes=types+[c.POINTER(c.c_double),c.c_uint32,c.POINTER(c.c_uint32)]
        status=fn(*values,output,4096,c.byref(written))
        if status or written.value>4096:
            raise RuntimeError("native error: "+str(status))
        return list(output[:written.value])
    output=TYPES[RESULT]()
    fn.argtypes=types+[c.POINTER(TYPES[RESULT])]
    status=fn(*values,c.byref(output))
    if status:
        raise RuntimeError("native error: "+str(status))
    return output.value
"#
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
    fn ownership_and_exact_signature() {
        let mut s = OwnedNativeAbiSpec {
            header: "math.hpp".into(),
            function: "scale".into(),
            parameters: vec![NativeValue::F64Vector, NativeValue::U32],
            result: NativeValue::F64Vector,
        };
        let d = compile_owned_native_abi(&s).unwrap();
        assert!(d.cpp.contains("const std::vector<double>&, uint32_t"));
        assert!(d.cpp.contains("value.size()>capacity"));
        assert!(d.cpp.contains("v0.assign(a0, a0+n0)"));
        assert!(d.python.contains("written.value>4096"));
        s.header = "../bad.hpp".into();
        assert!(compile_owned_native_abi(&s).is_err());
    }
    #[test]
    fn mixed_scalar_types() {
        let s = OwnedNativeAbiSpec {
            header: "math.hpp".into(),
            function: "combine".into(),
            parameters: vec![NativeValue::I32, NativeValue::U64, NativeValue::F64],
            result: NativeValue::F64,
        };
        let d = compile_owned_native_abi(&s).unwrap();
        assert!(d.cpp.contains("double (*)(int32_t, uint64_t, double)"));
        assert!(d.cpp.contains("std::isfinite(value)"));
    }
}
