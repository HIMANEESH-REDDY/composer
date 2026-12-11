//! Shared HTTP wire contract for a bounded JSON frontend/backend interface.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiScalar {
    Text,
    Integer,
    Boolean,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ApiMethod {
    Get,
    Post,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiEndpoint {
    pub name: String,
    pub path: String,
    pub method: ApiMethod,
    #[serde(default)]
    pub request: BTreeMap<String, ApiScalar>,
    pub response: BTreeMap<String, ApiScalar>,
}
#[derive(Debug, Clone, Serialize)]
pub struct ApiBindings {
    pub openapi: Value,
    pub typescript: String,
}
fn identifier(s: &str) -> bool {
    s.len() <= 48
        && s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !matches!(
            s,
            "__proto__"
                | "constructor"
                | "prototype"
                | "default"
                | "function"
                | "class"
                | "import"
                | "export"
                | "return"
                | "var"
                | "let"
                | "const"
                | "new"
                | "delete"
                | "await"
                | "yield"
                | "if"
                | "else"
                | "while"
                | "for"
                | "switch"
                | "case"
                | "throw"
                | "try"
                | "catch"
                | "finally"
                | "break"
                | "continue"
                | "do"
                | "in"
                | "instanceof"
                | "typeof"
                | "void"
                | "with"
                | "debugger"
                | "enum"
                | "extends"
                | "super"
                | "this"
                | "true"
                | "false"
                | "null"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "static"
                | "interface"
                | "implements"
        )
}
fn shape(fields: &BTreeMap<String, ApiScalar>) -> Value {
    let properties:BTreeMap<_,_>=fields.iter().map(|(k,v)|(k,match v{
        ApiScalar::Text=>json!({"type":"string"}),
        ApiScalar::Integer=>json!({"type":"integer","minimum":-9007199254740991i64,"maximum":9007199254740991i64}),
        ApiScalar::Boolean=>json!({"type":"boolean"})
    })).collect();
    json!({"type":"object","properties":properties,"required":fields.keys().collect::<Vec<_>>(),"additionalProperties":false})
}
fn ts_type(fields: &BTreeMap<String, ApiScalar>) -> String {
    format!(
        "{{ {} }}",
        fields
            .iter()
            .map(|(k, v)| format!(
                "{k}: {};",
                match v {
                    ApiScalar::Text => "string",
                    ApiScalar::Integer => "number",
                    ApiScalar::Boolean => "boolean",
                }
            ))
            .collect::<Vec<_>>()
            .join(" ")
    )
}
fn guard(fields: &BTreeMap<String, ApiScalar>, name: &str) -> String {
    let mut checks = vec![format!("Object.keys({name}).length === {}", fields.len())];
    for (key, kind) in fields {
        checks.push(format!("Object.hasOwn({name}, '{key}')"));
        checks.push(match kind {
            ApiScalar::Integer => format!("Number.isSafeInteger({name}.{key})"),
            ApiScalar::Text => format!("typeof {name}.{key} === 'string'"),
            ApiScalar::Boolean => format!("typeof {name}.{key} === 'boolean'"),
        });
    }
    checks.join(" && ")
}
pub fn compile_api_bindings(endpoints: &[ApiEndpoint]) -> Result<ApiBindings, String> {
    if !(1..=32).contains(&endpoints.len()) {
        return Err("endpoint count out of bounds".into());
    }
    let mut paths = BTreeMap::<String, BTreeMap<String, Value>>::new();
    let mut names = BTreeSet::new();
    let mut ts = String::from(
        "// Generated from the reviewed Composer HTTP contract. Same-origin only.\nfunction record(v: unknown): v is Record<string, unknown> { return typeof v === 'object' && v !== null && !Array.isArray(v); }\n",
    );
    for e in endpoints {
        if !identifier(&e.name)
            || !names.insert(&e.name)
            || e.path.len() > 128
            || !e.path.starts_with("/api/")
            || !e.path[1..].split('/').all(identifier)
            || e.request.len() > 32
            || e.response.is_empty()
            || e.response.len() > 32
            || !e
                .request
                .keys()
                .chain(e.response.keys())
                .all(|k| identifier(k))
            || matches!(e.method, ApiMethod::Get) && !e.request.is_empty()
        {
            return Err("invalid HTTP endpoint contract".into());
        }
        let method = match e.method {
            ApiMethod::Get => "get",
            ApiMethod::Post => "post",
        };
        let mut op = json!({"operationId":e.name,"responses":{"200":{"description":"Success","content":{"application/json":{"schema":shape(&e.response)}}}}});
        if matches!(e.method, ApiMethod::Post) {
            op["requestBody"] = json!({"required":true,"content":{"application/json":{"schema":shape(&e.request)}}});
        }
        if paths
            .entry(e.path.clone())
            .or_default()
            .insert(method.into(), op)
            .is_some()
        {
            return Err("duplicate HTTP route".into());
        }
        let input = ts_type(&e.request);
        let output = ts_type(&e.response);
        let (arg,request_check,opts)=match e.method {
            ApiMethod::Get => (String::new(),String::new(),"{ method: 'GET', credentials: 'same-origin', redirect: 'error' }".into()),
            ApiMethod::Post => (format!("input: {input}"),format!("  if (!record(input) || !({})) throw new Error('Invalid request');\n",guard(&e.request,"input")),"{ method: 'POST', credentials: 'same-origin', redirect: 'error', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(input) }".into()),
        };
        let opts: String = opts;
        ts.push_str(&format!("export async function call_{}({arg}): Promise<{output}> {{\n{request_check}  const response = await fetch('{}', {opts});\n  if (response.status !== 200) throw new Error('Unexpected HTTP status');\n  const value: unknown = await response.json();\n  if (!record(value) || !({})) throw new Error('Invalid response');\n  return value as {output};\n}}\n",e.name,e.path,guard(&e.response,"value")));
    }
    Ok(ApiBindings {
        openapi: json!({"openapi":"3.1.0","info":{"title":"Composer API","version":"1.0.0"},"paths":paths}),
        typescript: ts,
    })
}
/// Append a bounded list-returning POST endpoint to the shared scalar API contract.
pub fn append_list_binding(
    bindings: &mut ApiBindings,
    name: &str,
    path: &str,
    request: &BTreeMap<String, ApiScalar>,
    row: &BTreeMap<String, ApiScalar>,
) -> Result<(), String> {
    if !identifier(name)
        || path.len() > 128
        || !path.starts_with("/api/")
        || !path[1..].split('/').all(identifier)
        || request.len() > 32
        || row.is_empty()
        || row.len() > 32
        || !request.keys().chain(row.keys()).all(|k| identifier(k))
        || bindings.openapi["paths"].get(path).is_some()
        || bindings.openapi["paths"]
            .as_object()
            .is_some_and(|paths| paths.values().any(|p| p["post"]["operationId"] == name))
    {
        return Err("invalid or duplicate list endpoint".into());
    }
    bindings.openapi["paths"][path] = json!({"post":{"operationId":name,
        "requestBody":{"required":true,"content":{"application/json":{"schema":shape(request)}}},
        "responses":{"200":{"description":"Page of records","content":{"application/json":{"schema":{
            "type":"array","maxItems":100,"items":shape(row)}}}}}}});
    let input = ts_type(request);
    let output = ts_type(row);
    let input_guard = guard(request, "input");
    let row_guard = guard(row, "item");
    bindings.typescript.push_str(&format!("export async function call_{name}(input: {input}): Promise<Array<{output}>> {{\n  if (!record(input) || !({input_guard})) throw new Error('Invalid request');\n  const response = await fetch('{path}', {{ method: 'POST', credentials: 'same-origin', redirect: 'error', headers: {{ 'Content-Type': 'application/json' }}, body: JSON.stringify(input) }});\n  if (response.status !== 200) throw new Error('Unexpected HTTP status');\n  const value: unknown = await response.json();\n  if (!Array.isArray(value) || value.length > 100 || !value.every((item: unknown) => record(item) && ({row_guard}))) throw new Error('Invalid response');\n  return value as Array<{output}>;\n}}\n"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> ApiEndpoint {
        serde_json::from_value(json!({"name":"create_item","path":"/api/items","method":"POST","request":{"label":"text"},"response":{"id":"integer"}})).unwrap()
    }
    #[test]
    fn generates_shared_contract() {
        let b = compile_api_bindings(&[fixture()]).unwrap();
        assert_eq!(
            b.openapi["paths"]["/api/items"]["post"]["requestBody"]["content"]["application/json"]
                ["schema"]["properties"]["label"]["type"],
            "string"
        );
        assert!(b.typescript.contains("Number.isSafeInteger(value.id)"));
        assert!(
            b.typescript
                .contains("call_create_item(input: { label: string; })")
        );
    }
    #[test]
    fn rejects_routes_and_conflicts() {
        let mut e = fixture();
        e.path = "//evil.test/api/items".into();
        assert!(compile_api_bindings(&[e]).is_err());
        let e = fixture();
        assert!(compile_api_bindings(&[e.clone(), e]).is_err());
    }
}
