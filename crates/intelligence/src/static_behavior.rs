//! Bounded, non-executing syntax evidence. No claim of reachability,
//! complete call-graph resolution, or semantic equivalence.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use tree_sitter::{Node, Parser};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReturnObservation {
    pub line: usize,
    pub shape: String,
    // Literal own-property keys only. No guesses about computed/spread keys.
    pub fields: BTreeSet<String>,
    // Each element records its syntax shape, not its runtime type.
    pub elements: Vec<String>,
    pub element_labels: Vec<String>,
    pub complete_literal: bool,
}
fn observe_return(node: Node<'_>, source: &str) -> ReturnObservation {
    let mut out = ReturnObservation {
        line: node.start_position().row + 1,
        shape: shape(node).into(),
        ..Default::default()
    };
    let mut cursor = node.walk();
    match node.kind() {
        "dictionary" | "object" => {
            out.complete_literal = true;
            for item in node.named_children(&mut cursor) {
                if item.kind() == "comment" {
                    continue;
                }
                if matches!(item.kind(), "pair" | "pair_pattern") {
                    let key = item
                        .child_by_field_name("key")
                        .and_then(|n| text(n, source))
                        .unwrap_or("")
                        .trim_matches(['\'', '"']);
                    if !key.is_empty()
                        && key.len() <= 64
                        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    {
                        if !out.fields.insert(key.into()) {
                            out.complete_literal = false;
                        }
                    } else {
                        out.complete_literal = false;
                    }
                } else if item.kind() == "shorthand_property_identifier" {
                    if let Some(key) = text(item, source) {
                        out.fields.insert(key.into());
                    } else {
                        out.complete_literal = false;
                    }
                } else {
                    out.complete_literal = false;
                }
            }
        }
        "tuple" | "expression_list" | "array" | "list" => {
            out.shape = "sequence".into();
            out.complete_literal = true;
            for item in node.named_children(&mut cursor) {
                if item.kind() == "comment" {
                    continue;
                }
                if out.elements.len() >= 16
                    || matches!(
                        item.kind(),
                        "spread_element" | "list_splat" | "dictionary_splat"
                    )
                {
                    out.complete_literal = false;
                    break;
                }
                out.elements.push(shape(item).into());
                out.element_labels.push(if item.kind() == "identifier" {
                    text(item, source).unwrap_or("").into()
                } else {
                    String::new()
                });
            }
        }
        _ => {}
    }
    out
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FunctionBehavior {
    pub name: String,
    pub return_shapes: BTreeSet<String>,
    pub calls: BTreeSet<String>,
    pub return_count: usize,
    pub branch_count: usize,
    pub assignments: usize,
    #[serde(default)]
    pub return_paths: Vec<ReturnObservation>,
    #[serde(default)]
    pub parameter_text: String,
    #[serde(default)]
    pub documentation: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StaticBehavior {
    pub parsed: bool,
    pub truncated: bool,
    pub functions: Vec<FunctionBehavior>,
    pub calls: BTreeSet<String>,
    pub flags: BTreeSet<String>,
    pub relative_json: BTreeSet<String>,
    pub identifiers: BTreeSet<String>,
    #[serde(default)]
    pub imports: BTreeSet<String>,
    #[serde(default)]
    pub unresolved_imports: bool,
}
fn text<'a>(node: Node<'_>, source: &'a str) -> Option<&'a str> {
    if node.end_byte().saturating_sub(node.start_byte()) > 256 {
        return None;
    }
    node.utf8_text(source.as_bytes()).ok()
}
fn call_flag(call: &str, out: &mut BTreeSet<String>) {
    let lower = call.to_ascii_lowercase();
    let tail = lower.rsplit('.').next().unwrap_or(&lower);
    if matches!(tail, "sort" | "sorted") {
        out.insert("ordering_transform".into());
    }
    if matches!(
        tail,
        "normpath"
            | "resolve_path"
            | "remove_dot_segments"
            | "_remove_dot_segments"
            | "_remove_relative_dot_segments"
    ) {
        out.insert("path_rewrite".into());
    }
    if matches!(
        tail,
        "urlencode" | "parse_qsl" | "parse_qs" | "decodeuricomponent" | "encodeuricomponent"
    ) {
        out.insert("query_or_encoding_transform".into());
    }
    if matches!(
        tail,
        "open"
            | "readfile"
            | "readfilesync"
            | "writefile"
            | "writefilesync"
            | "write"
            | "unlink"
            | "remove"
            | "mkdir"
            | "fetch"
            | "urlopen"
            | "request"
            | "connect"
            | "exec"
            | "eval"
            | "spawn"
            | "system"
    ) || lower.starts_with("requests.")
        || lower.starts_with("socket.")
        || lower.starts_with("subprocess.")
    {
        out.insert("possible_external_effect".into());
    }
    if lower.starts_with("os.environ.") || lower == "os.getenv" {
        out.insert("environment_read".into());
    }
    if matches!(tail, "unicode" | "cmp" | "xrange") {
        out.insert("legacy_runtime_symbol".into());
    }
}
fn shape(node: Node<'_>) -> &'static str {
    match node.kind() {
        "true" | "false" => "boolean",
        "none" | "null" | "undefined" => "nullish",
        "string" | "template_string" | "concatenated_string" => "text_literal",
        "dictionary" | "object" => "object",
        "list" | "array" | "tuple" | "expression_list" => "sequence",
        "integer" | "float" | "number" => "number",
        "identifier" => "identifier",
        "call" | "call_expression" => "call_result",
        "attribute" | "member_expression" | "subscript" | "subscript_expression" => "projection",
        "binary_operator" | "binary_expression" => "expression",
        _ => "unknown",
    }
}
pub fn inspect_static_behavior(language: crate::SourceLanguage, source: &str) -> StaticBehavior {
    let mut out = StaticBehavior::default();
    if source.len() > 128 * 1024 {
        out.truncated = true;
        return out;
    }
    let mut parser = Parser::new();
    if parser.set_language(&language.grammar()).is_err() {
        return out;
    }
    let Some(tree) = parser.parse(source, None) else {
        return out;
    };
    if tree.root_node().has_error() {
        return out;
    }
    out.parsed = true;
    let mut pending = vec![(tree.root_node(), None::<usize>)];
    let mut visited = 0;
    while let Some((node, scope)) = pending.pop() {
        visited += 1;
        if visited > 8192 {
            out.truncated = true;
            break;
        }
        if matches!(
            node.kind(),
            "comment" | "string" | "template_string" | "concatenated_string"
        ) {
            continue;
        }
        // Collect only parsed import syntax. Dynamic targets and unsupported
        // forms remain unresolved, never inferred to be dependency-free.
        if matches!(
            node.kind(),
            "import_statement" | "import_from_statement" | "export_statement"
        ) {
            if let Some(src) = node.child_by_field_name("source") {
                if let Some(raw) = text(src, source).filter(|_| src.kind() == "string") {
                    out.imports.insert(raw.trim_matches(['\'', '"']).into());
                } else {
                    out.unresolved_imports = true;
                }
            } else if node.kind() == "import_from_statement" {
                if let Some(module) = node
                    .child_by_field_name("module_name")
                    .and_then(|n| text(n, source))
                    .filter(|v| *v != ".")
                {
                    out.imports.insert(module.into());
                } else {
                    out.unresolved_imports = true;
                }
            } else if node.kind() == "import_statement" {
                if let Some(raw) = text(node, source).and_then(|s| s.strip_prefix("import ")) {
                    for name in raw
                        .split(',')
                        .map(|part| part.split_whitespace().next().unwrap_or(""))
                    {
                        if name.is_empty()
                            || !name
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                        {
                            out.unresolved_imports = true;
                        } else {
                            out.imports.insert(name.into());
                        }
                    }
                } else {
                    out.unresolved_imports = true;
                }
            }
        }
        if matches!(node.kind(), "call" | "call_expression") {
            let function = node
                .child_by_field_name("function")
                .and_then(|n| text(n, source))
                .unwrap_or("");
            if matches!(function, "require" | "import") {
                if let Some(arg) = node
                    .child_by_field_name("arguments")
                    .and_then(|n| n.named_child(0))
                    .filter(|n| n.kind() == "string")
                    .and_then(|n| text(n, source))
                {
                    out.imports.insert(arg.trim_matches(['\'', '"']).into());
                } else {
                    out.unresolved_imports = true;
                }
            } else if matches!(
                function,
                "__import__" | "importlib.import_module" | "eval" | "exec" | "Function"
            ) {
                out.unresolved_imports = true;
            }
        }
        if out.imports.len() > 128 {
            out.truncated = true;
            break;
        }
        if matches!(node.kind(), "identifier" | "property_identifier") {
            if let Some(name) = text(node, source) {
                if out.identifiers.len() < 512 {
                    out.identifiers.insert(name.to_ascii_lowercase());
                }
            }
        }
        let mut scope = scope;
        if matches!(
            node.kind(),
            "function_definition"
                | "function_declaration"
                | "function_expression"
                | "arrow_function"
                | "method_definition"
        ) {
            if out.functions.len() >= 128 {
                out.truncated = true;
                continue;
            }
            let name = node
                .child_by_field_name("name")
                .and_then(|n| text(n, source))
                .or_else(|| {
                    node.parent()
                        .and_then(|n| {
                            n.child_by_field_name("left")
                                .or_else(|| n.child_by_field_name("name"))
                        })
                        .and_then(|n| text(n, source))
                })
                .unwrap_or("<anonymous>")
                .to_owned();
            scope = Some(out.functions.len());
            let mut f = FunctionBehavior {
                name,
                parameter_text: node
                    .child_by_field_name("parameters")
                    .or_else(|| node.child_by_field_name("parameter"))
                    .and_then(|n| text(n, source))
                    .unwrap_or("")
                    .into(),
                documentation: if node.kind() == "function_definition" {
                    node.child_by_field_name("body")
                        .and_then(|n| n.named_child(0))
                        .filter(|n| n.kind() == "expression_statement")
                        .and_then(|n| n.named_child(0))
                        .filter(|n| n.kind() == "string")
                        .and_then(|n| text(n, source))
                        .unwrap_or("")
                        .into()
                } else {
                    String::new()
                },
                ..Default::default()
            };
            if node.kind() == "arrow_function" {
                if let Some(body) = node
                    .child_by_field_name("body")
                    .filter(|n| n.kind() != "statement_block")
                {
                    f.return_count = 1;
                    f.return_shapes.insert(shape(body).into());
                    f.return_paths.push(observe_return(body, source));
                }
            }
            out.functions.push(f);
        }
        if matches!(node.kind(), "call" | "call_expression") {
            // Record syntactic delimiter operations, not simulated return values.
            if let Some(call) = node
                .child_by_field_name("function")
                .and_then(|n| text(n, source))
            {
                let tail = call.rsplit('.').next().unwrap_or(call);
                if tail == "split" {
                    if let Some(arg) = node
                        .child_by_field_name("arguments")
                        .and_then(|n| n.named_child(0))
                        .filter(|n| n.kind() == "string")
                        .and_then(|n| text(n, source))
                    {
                        match arg.trim_matches(['\'', '"']) {
                            ":" => {
                                out.flags.insert("colon_split".into());
                            }
                            "/" => {
                                out.flags.insert("slash_split".into());
                            }
                            _ => {}
                        }
                    }
                }
                if tail == "slice" {
                    if let Some(args) = node.child_by_field_name("arguments") {
                        if args.named_child_count() == 2
                            && args.named_child(0).and_then(|n| text(n, source)) == Some("0")
                            && args.named_child(1).and_then(|n| text(n, source)) == Some("-1")
                        {
                            out.flags
                                .insert("possible_trailing_character_removal".into());
                        }
                    }
                }
            }
            if let Some(call) = node
                .child_by_field_name("function")
                .and_then(|n| text(n, source))
            {
                if out.calls.len() < 256 {
                    out.calls.insert(call.to_owned());
                } else {
                    out.truncated = true;
                }
                call_flag(call, &mut out.flags);
                if let Some(i) = scope {
                    if out.functions[i].calls.len() < 128 {
                        out.functions[i].calls.insert(call.into());
                    } else {
                        out.truncated = true;
                    }
                }
                if call == "require" {
                    if let Some(arg) = node
                        .child_by_field_name("arguments")
                        .and_then(|n| n.named_child(0))
                        .and_then(|n| text(n, source))
                    {
                        let arg = arg.trim_matches(['\'', '"']);
                        if let Some(name) = arg.strip_prefix("./") {
                            if name.ends_with(".json")
                                && name.len() <= 80
                                && name.bytes().all(|b| {
                                    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
                                })
                                && !name.contains("..")
                            {
                                if out.relative_json.len() < 2 {
                                    out.relative_json.insert(name.into());
                                }
                            }
                        }
                        if arg.starts_with("./") && !arg.ends_with(".json") {
                            out.flags.insert("local_module_reference".into());
                        }
                    }
                }
            }
        }
        if let Some(i) = scope {
            let f = &mut out.functions[i];
            match node.kind() {
                "return_statement" => {
                    f.return_count += 1;
                    f.return_shapes
                        .insert(node.named_child(0).map_or("nullish", shape).into());
                    if f.return_paths.len() < 64 {
                        f.return_paths.push(node.named_child(0).map_or_else(
                            || ReturnObservation {
                                line: node.start_position().row + 1,
                                shape: "nullish".into(),
                                ..Default::default()
                            },
                            |n| observe_return(n, source),
                        ));
                    } else {
                        out.truncated = true;
                    }
                }
                "if_statement"
                | "conditional_expression"
                | "ternary_expression"
                | "match_statement"
                | "switch_statement" => f.branch_count += 1,
                "assignment"
                | "assignment_expression"
                | "augmented_assignment"
                | "variable_declarator" => f.assignments += 1,
                _ => {}
            }
        }
        let mut cursor = node.walk();
        pending.extend(node.named_children(&mut cursor).map(|child| (child, scope)));
    }
    // Literal imports remain visible even when the call is made through an alias
    // or through a helper. This is conservative capability evidence, not proof
    // that the network is reached on a particular execution path.
    if out.imports.iter().any(|name| {
        let name = name.strip_prefix("node:").unwrap_or(name);
        matches!(
            name,
            "dns"
                | "net"
                | "tls"
                | "http"
                | "https"
                | "http2"
                | "dgram"
                | "socket"
                | "requests"
                | "httpx"
                | "urllib.request"
                | "urllib.robotparser"
                | "http.client"
                | "aiohttp"
                | "ftplib"
                | "smtplib"
                | "websocket"
                | "undici"
                | "node-fetch"
        ) || ["requests.", "httpx.", "socket.", "dns.", "aiohttp."]
            .iter()
            .any(|p| name.starts_with(p))
    }) {
        out.flags.insert("network_capability_import".into());
    }
    out
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MimeDataProfile {
    pub families: BTreeSet<String>,
    pub extension_count: usize,
    pub text_or_application: bool,
}
/// Understand only a literal MIME -> extension-array table. Other layouts
/// remain unknown; never infer coverage from a filename.
pub fn inspect_mime_data(raw: &str) -> Option<MimeDataProfile> {
    if raw.len() > 128 * 1024 {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let rows = value.as_object()?;
    if rows.is_empty() || rows.len() > 4096 {
        return None;
    }
    let mut p = MimeDataProfile::default();
    for (mime, exts) in rows {
        let (family, subtype) = mime.split_once('/')?;
        if family.is_empty() || subtype.is_empty() {
            return None;
        }
        let exts = exts.as_array()?;
        if !exts
            .iter()
            .all(|x| x.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 64))
        {
            return None;
        }
        p.families.insert(family.to_owned());
        p.extension_count += exts.len();
        if matches!(family, "text" | "application") {
            p.text_or_application = true;
        }
    }
    Some(p)
}

#[cfg(test)]
mod static_behavior_tests {
    use super::*;
    #[test]
    fn tracks_returns_and_transformations_but_not_comments_or_strings() {
        let b = inspect_static_behavior(
            crate::SourceLanguage::Python,
            "def f(q):\n    # open()\n    x = 'fetch()'\n    if q:\n        q.sort()\n        return q\n    return None\n",
        );
        assert!(b.parsed);
        assert!(b.flags.contains("ordering_transform"));
        assert!(!b.flags.contains("possible_external_effect"));
        assert_eq!(b.functions[0].return_count, 2);
        assert!(b.functions[0].return_shapes.contains("nullish"));
        assert_eq!(b.functions[0].branch_count, 1);
    }
    #[test]
    fn observes_js_require_and_literal_returns() {
        let b = inspect_static_behavior(
            crate::SourceLanguage::JavaScript,
            "const d=require('./types.json'); export function test(x) {if(x) return false; return d[x];}",
        );
        assert!(b.parsed);
        assert!(b.relative_json.contains("types.json"));
        assert!(
            b.functions
                .iter()
                .any(|f| f.return_shapes.contains("boolean")
                    && f.return_shapes.contains("projection"))
        );
    }
    #[test]
    fn narrow_mime_table_not_full_coverage() {
        let p = inspect_mime_data(r#"{"audio/mpeg":["mp3"],"video/mp4":["mp4"]}"#).unwrap();
        assert!(!p.text_or_application);
        assert_eq!(p.extension_count, 2);
        assert!(
            inspect_mime_data(r#"{"text/html":["html"],"application/json":["json"]}"#)
                .unwrap()
                .text_or_application
        );
        assert!(inspect_mime_data(r#"{"wrong":[]}"#).is_none());
    }
}

#[cfg(test)]
mod acquisition14_behavior_tests {
    use super::*;
    #[test]
    fn indirect_dns_capability_is_visible_through_alias() {
        let b = inspect_static_behavior(
            crate::SourceLanguage::JavaScript,
            "const d=require('node:dns'); function helper(x){return d.promises.lookup(x)} module.exports=helper;",
        );
        assert!(b.parsed && b.flags.contains("network_capability_import"));
        let safe = inspect_static_behavior(
            crate::SourceLanguage::JavaScript,
            "const u=require('node:url'); module.exports=x=>u.parse(x).hostname;",
        );
        assert!(!safe.flags.contains("network_capability_import"));
    }
    #[test]
    fn delimiter_operations_are_ast_evidence_not_text_matches() {
        let b = inspect_static_behavior(
            crate::SourceLanguage::JavaScript,
            "function f(x){return x.split('/')[2].split(':')[0]} function g(x){return x.slice(0,-1)}",
        );
        assert!(
            b.flags.contains("slash_split")
                && b.flags.contains("colon_split")
                && b.flags.contains("possible_trailing_character_removal"),
            "{:?}",
            b.flags
        );
        let safe = inspect_static_behavior(
            crate::SourceLanguage::JavaScript,
            "function f(x){/* x.split(':') */ return new URL(x).hostname}",
        );
        assert!(!safe.flags.contains("colon_split"));
    }
}
