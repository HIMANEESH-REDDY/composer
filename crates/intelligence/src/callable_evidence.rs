//! Read-only evidence for simple exported JavaScript unary callables.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsUnaryCallable {
    pub symbol: String,
    #[serde(default)]
    pub declared_name: Option<String>,
    pub parameter: String,
    pub output: Option<String>,
}

/// Syntactic declaration evidence only. A named declaration is not proof of
/// export, invocation compatibility, behavior, or authorization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MultiArgumentCallable {
    pub symbol: String,
    pub parameters: Vec<String>,
    pub required_parameters: usize,
    pub line: usize,
}

pub fn inspect_multi_argument_callables(
    language: crate::SourceLanguage,
    source: &str,
) -> Vec<MultiArgumentCallable> {
    use tree_sitter::{Node, Parser};
    if source.len() > 128 * 1024
        || !matches!(
            language,
            crate::SourceLanguage::Python | crate::SourceLanguage::JavaScript
        )
    {
        return vec![];
    }
    let mut parser = Parser::new();
    if parser.set_language(&language.grammar()).is_err() {
        return vec![];
    }
    let Some(tree) = parser.parse(source, None) else {
        return vec![];
    };
    if tree.root_node().has_error() {
        return vec![];
    }
    let text = |n: Node<'_>| n.utf8_text(source.as_bytes()).ok();
    let ident = |s: &str| {
        (1..=64).contains(&s.len())
            && s.as_bytes()[0].is_ascii_alphabetic()
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !matches!(s, "self" | "constructor" | "prototype" | "main")
    };
    let mut pending = vec![tree.root_node()];
    let mut visited = 0;
    let mut found = Vec::new();
    while let Some(node) = pending.pop() {
        visited += 1;
        if visited > 8192 || found.len() >= 64 {
            break;
        }
        let mut cursor = node.walk();
        let children = node.named_children(&mut cursor).collect::<Vec<_>>();
        pending.extend(children.into_iter().rev());
        if !matches!(
            node.kind(),
            "function_definition"
                | "function_declaration"
                | "function_expression"
                | "arrow_function"
        ) {
            continue;
        }
        let name = node.child_by_field_name("name").and_then(text).or_else(|| {
            let parent = node.parent()?;
            match parent.kind() {
                "variable_declarator" if parent.child_by_field_name("value") == Some(node) => {
                    parent.child_by_field_name("name").and_then(text)
                }
                "assignment_expression" if parent.child_by_field_name("right") == Some(node) => {
                    let left = parent.child_by_field_name("left")?;
                    left.child_by_field_name("property")
                        .and_then(text)
                        .or_else(|| text(left))
                }
                _ => None,
            }
        });
        let Some(name) = name.filter(|n| ident(n)) else {
            continue;
        };
        let Some(params) = node.child_by_field_name("parameters") else {
            continue;
        };
        let mut cursor = params.walk();
        let args = params
            .named_children(&mut cursor)
            .filter(|n| n.kind() != "comment")
            .collect::<Vec<_>>();
        if !(2..=16).contains(&args.len()) {
            continue;
        }
        let mut parameters = Vec::new();
        let mut required = 0;
        for arg in args {
            let (name, optional) = match arg.kind() {
                "identifier" => (Some(arg), false),
                "typed_parameter" => (arg.named_child(0), false),
                "default_parameter" | "typed_default_parameter" => {
                    (arg.child_by_field_name("name"), true)
                }
                "assignment_pattern" => (arg.child_by_field_name("left"), true),
                _ => (None, false),
            };
            let Some(name) = name
                .filter(|n| n.kind() == "identifier")
                .and_then(text)
                .filter(|n| ident(n))
            else {
                parameters.clear();
                break;
            };
            if parameters.iter().any(|n| n == name) {
                parameters.clear();
                break;
            }
            parameters.push(name.to_owned());
            required += usize::from(!optional);
        }
        if parameters.len() >= 2 {
            found.push(MultiArgumentCallable {
                symbol: name.to_owned(),
                parameters,
                required_parameters: required,
                line: node.start_position().row + 1,
            });
        }
    }
    found
}

#[cfg(test)]
mod multi_argument_tests {
    use super::*;
    #[test]
    fn named_declarations_preserve_arity_and_optional_arguments() {
        let rows = inspect_multi_argument_callables(
            crate::SourceLanguage::JavaScript,
            "exports.validate = validate; function validate(document, schema, options = {}) { return true; }",
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].symbol, "validate");
        assert_eq!(rows[0].parameters, ["document", "schema", "options"]);
        assert_eq!(rows[0].required_parameters, 2);
        let rows = inspect_multi_argument_callables(
            crate::SourceLanguage::Python,
            "def compare(left: str, right: str, mode='strict'):\n    return 0\n",
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].parameters, ["left", "right", "mode"]);
        assert_eq!(rows[0].required_parameters, 2);
    }
    #[test]
    fn ambiguous_shapes_do_not_claim_simple_multi_argument_evidence() {
        assert!(
            inspect_multi_argument_callables(
                crate::SourceLanguage::JavaScript,
                "function f({a}, ...rest) { return a; }"
            )
            .is_empty()
        );
        assert!(
            inspect_multi_argument_callables(
                crate::SourceLanguage::Python,
                "def f(a, *args):\n    return a\n"
            )
            .is_empty()
        );
        assert!(
            inspect_multi_argument_callables(
                crate::SourceLanguage::JavaScript,
                "function malformed(a, {"
            )
            .is_empty()
        );
    }
}
pub fn inspect_js_unary_callables(source: &str) -> Vec<JsUnaryCallable> {
    use tree_sitter::{Node, Parser};
    if source.len() > 128 * 1024 {
        return vec![];
    }
    let mut parser = Parser::new();
    if parser
        .set_language(&crate::SourceLanguage::JavaScript.grammar())
        .is_err()
    {
        return vec![];
    }
    let Some(tree) = parser.parse(source, None) else {
        return vec![];
    };
    let root = tree.root_node();
    if root.has_error() {
        return vec![];
    }
    fn text<'a>(node: Node<'_>, source: &'a str) -> Option<&'a str> {
        node.utf8_text(source.as_bytes()).ok()
    }
    fn ident(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 64
            && s.as_bytes()[0].is_ascii_alphabetic()
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !matches!(s, "constructor" | "prototype" | "main")
    }
    fn observe(node: Node<'_>, symbol: &str, source: &str) -> Option<JsUnaryCallable> {
        if !ident(symbol)
            || !matches!(
                node.kind(),
                "function_declaration" | "function_expression" | "arrow_function"
            )
        {
            return None;
        }
        let param = if let Some(params) = node.child_by_field_name("parameters") {
            let mut walk = params.walk();
            let children = params
                .named_children(&mut walk)
                .filter(|n| n.kind() != "comment")
                .collect::<Vec<_>>();
            if children.len() != 1 || children[0].kind() != "identifier" {
                return None;
            }
            children[0]
        } else {
            let p = node.child_by_field_name("parameter")?;
            if p.kind() != "identifier" {
                return None;
            }
            p
        };
        let parameter = text(param, source)?;
        if !ident(parameter) {
            return None;
        }
        let body = node.child_by_field_name("body")?;
        let result = if body.kind() == "statement_block" {
            let mut walk = body.walk();
            let stmts = body
                .named_children(&mut walk)
                .filter(|n| n.kind() != "comment")
                .collect::<Vec<_>>();
            if stmts.len() == 1 && stmts[0].kind() == "return_statement" {
                stmts[0].named_child(0)
            } else {
                None
            }
        } else {
            Some(body)
        };
        // A terminal return of a locally declared const array is advisory
        // shape evidence only. Earlier exits or mutations may change behavior;
        // runtime projection and independent cases must still validate it.
        let local_array = if body.kind() == "statement_block" {
            let mut walk = body.walk();
            let stmts = body
                .named_children(&mut walk)
                .filter(|n| n.kind() != "comment")
                .collect::<Vec<_>>();
            stmts
                .last()
                .filter(|n| n.kind() == "return_statement")
                .and_then(|n| n.named_child(0))
                .filter(|n| n.kind() == "identifier")
                .and_then(|n| text(n, source))
                .is_some_and(|returned| {
                    stmts
                        .iter()
                        .filter(|n| {
                            n.kind() == "lexical_declaration"
                                && text(**n, source).is_some_and(|s| s.starts_with("const "))
                        })
                        .any(|decl| {
                            let mut cursor = decl.walk();
                            decl.named_children(&mut cursor).any(|d| {
                                d.kind() == "variable_declarator"
                                    && d.child_by_field_name("name").and_then(|n| text(n, source))
                                        == Some(returned)
                                    && d.child_by_field_name("value")
                                        .is_some_and(|n| n.kind() == "array")
                            })
                        })
                })
        } else {
            false
        };
        let output = result
            .and_then(|n| match n.kind() {
                "array" => Some("array"),
                "string" => Some("text"),
                "true" | "false" => Some("boolean"),
                "unary_expression"
                    if text(n, source).is_some_and(|s| s.trim_start().starts_with('!')) =>
                {
                    Some("boolean")
                }
                "number"
                    if text(n, source).is_some_and(|s| {
                        s.parse::<i64>()
                            .is_ok_and(|n| (-9007199254740991..=9007199254740991).contains(&n))
                    }) =>
                {
                    Some("integer")
                }
                _ => None,
            })
            .or(local_array.then_some("array"))
            .map(str::to_owned);
        Some(JsUnaryCallable {
            symbol: symbol.into(),
            declared_name: node
                .child_by_field_name("name")
                .and_then(|n| text(n, source))
                .filter(|n| ident(n))
                .map(str::to_owned),
            parameter: parameter.into(),
            output,
        })
    }
    let mut cursor = root.walk();
    let top = root.named_children(&mut cursor).collect::<Vec<_>>();
    if top.len() > 512 {
        return vec![];
    }
    let mut result = vec![];
    let mut default_assignments = 0;
    for node in &top {
        if node.kind() == "export_statement" {
            if let Some(declaration) = node.child_by_field_name("declaration") {
                let name = declaration
                    .child_by_field_name("name")
                    .and_then(|n| text(n, source));
                let symbol = if text(*node, source)
                    .is_some_and(|s| s.trim_start().starts_with("export default "))
                {
                    Some("default")
                } else {
                    name
                };
                if let Some(api) = symbol.and_then(|s| observe(declaration, s, source)) {
                    result.push(api);
                }
            }
            continue;
        }
        if node.kind() != "expression_statement" {
            continue;
        }
        let Some(assign) = node
            .named_child(0)
            .filter(|n| n.kind() == "assignment_expression")
        else {
            continue;
        };
        let Some(left) = assign
            .child_by_field_name("left")
            .and_then(|n| text(n, source))
        else {
            continue;
        };
        let symbol = if left == "module.exports" {
            default_assignments += 1;
            "default"
        } else if let Some(name) = left
            .strip_prefix("module.exports.")
            .or_else(|| left.strip_prefix("exports."))
        {
            name
        } else {
            continue;
        };
        let Some(mut right) = assign.child_by_field_name("right") else {
            continue;
        };
        if right.kind() == "identifier" {
            let Some(name) = text(right, source) else {
                continue;
            };
            let mut declarations = top.iter().copied().filter(|n| {
                n.kind() == "function_declaration"
                    && n.child_by_field_name("name").and_then(|n| text(n, source)) == Some(name)
            });
            let Some(declaration) = declarations.next() else {
                continue;
            };
            if declarations.next().is_some() {
                continue;
            }
            right = declaration;
        }
        if let Some(api) = observe(right, symbol, source) {
            result.push(api);
        }
    }
    let mut counts = std::collections::BTreeMap::new();
    for api in &result {
        *counts.entry(api.symbol.clone()).or_insert(0usize) += 1;
    }
    result.retain(|api| {
        counts[&api.symbol] == 1 && (api.symbol != "default" || default_assignments <= 1)
    });
    if result.len() > 16 {
        return vec![];
    }
    result
}

/// Identify a direct, top-level CommonJS default export of a uniquely
/// declared function. This is export identity evidence, not arity, type,
/// purity, security, or behavior evidence. Independent contracts still apply.
pub fn inspect_js_commonjs_default_binding(source: &str) -> Option<String> {
    if source.len() > 128 * 1024 {
        return None;
    }
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&crate::SourceLanguage::JavaScript.grammar())
        .ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }
    let mut cursor = root.walk();
    let top = root.named_children(&mut cursor).collect::<Vec<_>>();
    if top.len() > 512 {
        return None;
    }
    let mut binding = None;
    for node in &top {
        if node.kind() != "expression_statement" {
            continue;
        }
        let Some(assign) = node
            .named_child(0)
            .filter(|n| n.kind() == "assignment_expression")
        else {
            continue;
        };
        let left = assign
            .child_by_field_name("left")?
            .utf8_text(source.as_bytes())
            .ok()?;
        if left != "module.exports" {
            continue;
        }
        if binding.is_some() {
            return None;
        }
        let right = assign.child_by_field_name("right")?;
        if right.kind() != "identifier" {
            return None;
        }
        let name = right.utf8_text(source.as_bytes()).ok()?;
        if name.is_empty()
            || name.len() > 64
            || !name.as_bytes()[0].is_ascii_alphabetic()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || matches!(name, "constructor" | "prototype" | "main")
        {
            return None;
        }
        binding = Some(name);
    }
    let name = binding?;
    let count = top
        .iter()
        .filter(|n| {
            n.kind() == "function_declaration"
                && n.child_by_field_name("name")
                    .and_then(|x| x.utf8_text(source.as_bytes()).ok())
                    == Some(name)
        })
        .count();
    (count == 1).then(|| name.to_owned())
}

/// Map a direct named ESM default function declaration to its runtime export.
/// This is syntactic identity evidence only, not an arity or behavior claim.
/// Re-export clauses are deliberately outside this narrow normalization: a
/// separate alias could expose a different callable under the declared name.
pub fn inspect_js_esm_default_binding(source: &str) -> Option<String> {
    if source.len() > 128 * 1024 {
        return None;
    }
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&crate::SourceLanguage::JavaScript.grammar())
        .ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }
    let mut cursor = root.walk();
    let top = root.named_children(&mut cursor).collect::<Vec<_>>();
    if top.len() > 512 {
        return None;
    }
    let mut binding = None;
    for node in top.iter().filter(|n| n.kind() == "export_statement") {
        let mut cursor = node.walk();
        let is_default = node.children(&mut cursor).any(|n| n.kind() == "default");
        let declaration = node.child_by_field_name("declaration")?;
        if !is_default {
            continue;
        }
        if binding.is_some() || declaration.kind() != "function_declaration" {
            return None;
        }
        let name = declaration
            .child_by_field_name("name")?
            .utf8_text(source.as_bytes())
            .ok()?;
        if name.is_empty()
            || name.len() > 64
            || !name.as_bytes()[0].is_ascii_alphabetic()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || matches!(name, "constructor" | "prototype" | "main" | "default")
        {
            return None;
        }
        binding = Some(name.to_owned());
    }
    binding
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_esm_default_binding_uses_ast_not_text_or_arity() {
        for source in [
            "export default function transform(n) { return n; }",
            "export /* comment */ default\nfunction transform(a,b) { return a-b; }",
            "export function other(n) { return n; } export default function transform(n) { return n; }",
            "export default async function transform(n) { return n; }",
        ] {
            assert_eq!(
                inspect_js_esm_default_binding(source),
                Some("transform".into()),
                "{source}"
            );
        }
        for source in [
            "export function transform(n) { return n; }",
            "// export default function transform(n) { return n; }\nfunction transform(n) { return n; }",
            "const s = 'export default function transform(n) {}';",
            "export default function (n) { return n; }",
            "export default class Transform {}",
            "export default function broken( {",
            "export default function f(n) { return n; } export default function g(n) { return n; }",
            "export default function f(n) { return n; } export { other as f } from './other.js';",
            "module.exports = transform; function transform(n) { return n; }",
            "export default function constructor(n) { return n; }",
        ] {
            assert_eq!(inspect_js_esm_default_binding(source), None, "{source}");
        }
        assert_eq!(
            inspect_js_esm_default_binding(&" ".repeat(128 * 1024 + 1)),
            None
        );
    }

    #[test]
    fn direct_commonjs_default_binding_is_not_an_arity_claim() {
        assert_eq!(
            inspect_js_commonjs_default_binding(
                "module.exports = normalize; function normalize(text, start, end) { return text; }"
            ),
            Some("normalize".into())
        );
        for source in [
            "// module.exports = normalize;\nfunction normalize(text) { return text; }",
            "module.exports = f; module.exports = g; function f(x) { return x; } function g(x) { return x; }",
            "module.exports = missing; function other(x) { return x; }",
            "module.exports = f; function f(x) { return x; } function f(x) { return x; }",
            "module.exports = f; function f( {",
            "function setup() { module.exports = f; } function f(x) { return x; }",
        ] {
            assert_eq!(
                inspect_js_commonjs_default_binding(source),
                None,
                "{source}"
            );
        }
    }

    #[test]
    fn observes_exported_unary_functions_not_comments_or_private_helpers() {
        let src = r#"
            // module.exports = function(fake) { return true; };
            function helper(a) { return a; }
            function normalize(text) { return "ok"; }
            module.exports = normalize;
        "#;
        assert_eq!(
            inspect_js_unary_callables(src),
            vec![JsUnaryCallable {
                symbol: "default".into(),
                declared_name: Some("normalize".into()),
                parameter: "text".into(),
                output: Some("text".into())
            }]
        );
        assert!(
            inspect_js_unary_callables("module.exports = function(a,b) { return a; };").is_empty()
        );
        assert_eq!(
            inspect_js_unary_callables("module.exports = function(n) { return !n; };")[0].output,
            Some("boolean".into())
        );
        assert_eq!(
            inspect_js_unary_callables(
                "export function transform(value) { return helper(value); }"
            )[0]
            .output,
            None
        );
        assert!(inspect_js_unary_callables("export function malformed( {").is_empty());
    }
}

#[cfg(test)]
#[test]
fn array_return_shape_is_only_observed_for_exported_unary_callables() {
    for source in [
        "module.exports = function split(s) { return [s]; };",
        "export function split(s) { const items = []; items.push(s); return items; }",
        "module.exports = s => [s];",
    ] {
        assert_eq!(
            inspect_js_unary_callables(source)[0].output.as_deref(),
            Some("array")
        );
    }
    for source in [
        "module.exports = function split(s) { const items = []; return s; };",
        "module.exports = function split(s) { let items = []; return items; };",
        "module.exports = function split(s) { return helper(s); };",
    ] {
        assert_ne!(
            inspect_js_unary_callables(source)[0].output.as_deref(),
            Some("array")
        );
    }
    assert!(inspect_js_unary_callables("function split(s) { return [s]; }").is_empty());
}
