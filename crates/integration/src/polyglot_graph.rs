//! Deterministic reviewed dependency graphs for isolated process components.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_GRAPH_COMPONENTS: usize = 16;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphField {
    pub predecessor: usize,
    pub field: String,
    pub target: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolyglotGraphNode {
    pub component: usize,
    pub depends_on: Vec<usize>,
    pub fields: Vec<GraphField>,
}
fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !matches!(s, "constructor" | "prototype")
}
pub(crate) fn order(nodes: &[PolyglotGraphNode], count: usize) -> Result<Vec<usize>, String> {
    if !(2..=MAX_GRAPH_COMPONENTS).contains(&count) || nodes.len() != count {
        return Err("graph must cover each reviewed component exactly once".into());
    }
    let mut ids = BTreeSet::new();
    for n in nodes {
        if n.component >= count || !ids.insert(n.component) {
            return Err("invalid or duplicate component".into());
        }
        let deps = n.depends_on.iter().copied().collect::<BTreeSet<_>>();
        if deps.len() != n.depends_on.len()
            || deps.contains(&n.component)
            || deps.iter().any(|&d| d >= count)
        {
            return Err("invalid dependencies".into());
        }
        if n.fields.len() > 32 {
            return Err("too many input bindings".into());
        }
        let mut covered = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for f in &n.fields {
            if !deps.contains(&f.predecessor)
                || !valid(&f.field)
                || !valid(&f.target)
                || !targets.insert(&f.target)
            {
                return Err("invalid or duplicate graph binding".into());
            }
            covered.insert(f.predecessor);
        }
        if covered != deps {
            return Err("every dependency must contribute a field".into());
        }
    }
    let mut done = BTreeSet::new();
    let mut out = vec![];
    while out.len() < count {
        let ready = nodes
            .iter()
            .filter(|n| {
                !done.contains(&n.component) && n.depends_on.iter().all(|d| done.contains(d))
            })
            .map(|n| n.component)
            .collect::<BTreeSet<_>>();
        if ready.is_empty() {
            return Err("dependency cycle".into());
        }
        for id in ready {
            done.insert(id);
            out.push(id);
        }
    }
    Ok(out)
}
// Shared projection for offline contract preflight and live runtime binding.
// Deliberately independent of language, runtime and transport.
fn project_fields<'a>(
    node: &PolyglotGraphNode,
    mut output: impl FnMut(usize) -> Option<&'a Value>,
) -> Result<Value, String> {
    let mut fields = Map::new();
    for binding in &node.fields {
        let value = output(binding.predecessor)
            .and_then(|value| value.as_object())
            .and_then(|object| object.get(&binding.field))
            .ok_or_else(|| {
                format!(
                    "missing binding field '{}' from node {} to node {}",
                    binding.field, binding.predecessor, node.component
                )
            })?;
        if fields
            .insert(binding.target.clone(), value.clone())
            .is_some()
        {
            return Err("duplicate target binding".into());
        }
    }
    Ok(Value::Object(fields))
}

pub(crate) fn validate_case(
    nodes: &[PolyglotGraphNode],
    input: &Value,
    expected: &Value,
) -> Result<(), String> {
    let roots = nodes
        .iter()
        .filter(|n| n.depends_on.is_empty())
        .map(|n| n.component.to_string())
        .collect::<BTreeSet<_>>();
    let all = nodes
        .iter()
        .map(|n| n.component.to_string())
        .collect::<BTreeSet<_>>();
    let keys = |v: &Value| {
        v.as_object()
            .map(|o| o.keys().cloned().collect::<BTreeSet<_>>())
    };
    if keys(input) != Some(roots) || keys(expected) != Some(all) {
        return Err("independent contract must cover all roots and every node output".into());
    }
    // An incomplete graph oracle is impossible to satisfy. Reject it before
    // starting any runtime rather than discovering a missing field mid-run.
    for node in nodes.iter().filter(|node| !node.depends_on.is_empty()) {
        project_fields(node, |id| expected.get(id.to_string().as_str()))?;
    }
    Ok(())
}

/// Reject a contradiction between independent component and graph oracles
/// when they describe the exact same JSON input. Unseen inputs remain valid;
/// no type inference or semantic mapping is guessed from examples.
pub(crate) fn validate_binding_contracts<'a>(
    nodes: &[PolyglotGraphNode],
    input: &Value,
    expected: &Value,
    contracts: impl Fn(usize) -> &'a [crate::PolyglotContractCase],
) -> Result<(), String> {
    validate_case(nodes, input, expected)?;
    for node in nodes {
        let key = node.component.to_string();
        let request = if node.depends_on.is_empty() {
            input[&key].clone()
        } else {
            project_fields(node, |id| expected.get(id.to_string().as_str()))?
        };
        for contract in contracts(node.component) {
            if contract.input == request && contract.expected_output != expected[&key] {
                return Err(format!(
                    "component {} contract contradicts graph output for identical input",
                    node.component
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn execute<E>(
    nodes: &[PolyglotGraphNode],
    sorted: &[usize],
    input: &Value,
    expected: &Value,
    mut run: impl FnMut(usize, &Value) -> Result<Value, E>,
) -> Result<Value, E>
where
    E: From<String>,
{
    validate_case(nodes, input, expected).map_err(E::from)?;
    let indexed = nodes
        .iter()
        .map(|n| (n.component, n))
        .collect::<BTreeMap<_, _>>();
    let mut observed = BTreeMap::<usize, Value>::new();
    for id in sorted {
        let n = indexed[id];
        let key = id.to_string();
        let request = if n.depends_on.is_empty() {
            input[&key].clone()
        } else {
            project_fields(n, |predecessor| observed.get(&predecessor)).map_err(E::from)?
        };
        let actual = run(*id, &request)?;
        if actual != expected[&key] {
            return Err(E::from(format!("independent node {id} output mismatch")));
        }
        observed.insert(*id, actual);
    }
    Ok(Value::Object(
        observed
            .into_iter()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn n(
        component: usize,
        deps: Vec<usize>,
        fields: Vec<(usize, &str, &str)>,
    ) -> PolyglotGraphNode {
        PolyglotGraphNode {
            component,
            depends_on: deps,
            fields: fields
                .into_iter()
                .map(|(predecessor, field, target)| GraphField {
                    predecessor,
                    field: field.into(),
                    target: target.into(),
                })
                .collect(),
        }
    }
    fn diamond() -> Vec<PolyglotGraphNode> {
        vec![
            n(3, vec![1, 2], vec![(1, "v", "left"), (2, "v", "right")]),
            n(1, vec![0], vec![(0, "v", "x")]),
            n(0, vec![], vec![]),
            n(2, vec![0], vec![(0, "v", "x")]),
        ]
    }
    #[test]
    fn diamond_and_independent_intermediate_oracle() {
        let nodes = diamond();
        let sorted = order(&nodes, 4).unwrap();
        assert_eq!(sorted, vec![0, 1, 2, 3]);
        let expected = json!({"0":{"v":4},"1":{"v":8},"2":{"v":5},"3":{"sum":13}});
        let input = json!({"0":{"x":4}});
        let mut calls = vec![];
        let mut run = |id: usize, v: &Value| -> Result<Value, String> {
            calls.push(id);
            Ok(match id {
                0 => json!({"v":v["x"]}),
                1 => json!({"v":v["x"].as_i64().unwrap()*2}),
                2 => json!({"v":v["x"].as_i64().unwrap()+1}),
                _ => json!({"sum":v["left"].as_i64().unwrap()+v["right"].as_i64().unwrap()}),
            })
        };
        assert_eq!(
            execute(&nodes, &sorted, &input, &expected, &mut run).unwrap(),
            expected
        );
        assert_eq!(calls, sorted);
        let mut bad = expected.clone();
        bad["1"]["v"] = 9.into();
        let mut seen = vec![];
        let result = execute(
            &nodes,
            &sorted,
            &input,
            &bad,
            |id, _| -> Result<Value, String> {
                seen.push(id);
                Ok(expected[&id.to_string()].clone())
            },
        );
        assert!(result.is_err());
        assert_eq!(seen, vec![0, 1]);
    }
    #[test]
    fn rejects_cycles_missing_edges_and_partial_oracles() {
        let mut nodes = diamond();
        nodes[2] = n(0, vec![3], vec![(3, "sum", "x")]);
        assert!(order(&nodes, 4).is_err());
        let mut nodes = diamond();
        nodes[0].fields.pop();
        assert!(order(&nodes, 4).is_err());
        let mut nodes = diamond();
        nodes[0].fields[1].target = "left".into();
        assert!(order(&nodes, 4).is_err());
        assert!(validate_case(&diamond(), &json!({"0":{}}), &json!({"3":{}})).is_err());
    }
    #[test]
    fn missing_binding_oracle_is_rejected_before_any_runtime_call() {
        let nodes = diamond();
        let sorted = order(&nodes, 4).unwrap();
        let input = json!({"0":{"x":4}});
        for bad in [
            json!({"0":{"other":4},"1":{"v":8},"2":{"v":5},"3":{"sum":13}}),
            json!({"0":4,"1":{"v":8},"2":{"v":5},"3":{"sum":13}}),
            json!({"0":{"v":4},"1":{"v":8},"2":{"other":5},"3":{"sum":13}}),
        ] {
            let mut calls = 0;
            let result = execute(
                &nodes,
                &sorted,
                &input,
                &bad,
                |_, _| -> Result<Value, String> {
                    calls += 1;
                    Ok(Value::Null)
                },
            );
            assert!(result.unwrap_err().contains("missing binding field"));
            assert_eq!(calls, 0);
        }
    }

    #[test]
    fn independent_component_and_graph_contracts_must_agree_on_exact_input() {
        use crate::PolyglotContractCase;
        let nodes = diamond();
        let input = json!({"0":{"x":4}});
        let expected = json!({"0":{"v":4},"1":{"v":8},"2":{"v":5},"3":{"sum":13}});
        let mut contracts = [vec![], vec![], vec![], vec![]];
        contracts[3].push(PolyglotContractCase {
            input: json!({"left":8,"right":5}),
            expected_output: json!({"sum":999}),
        });
        let error =
            validate_binding_contracts(&nodes, &input, &expected, |id| &contracts[id]).unwrap_err();
        assert!(error.contains("component 3 contract contradicts graph"));
        contracts[3][0].expected_output = json!({"sum":13});
        validate_binding_contracts(&nodes, &input, &expected, |id| &contracts[id]).unwrap();
        contracts[3][0].input = json!({"left":9,"right":5});
        contracts[3][0].expected_output = json!({"sum":14});
        validate_binding_contracts(&nodes, &input, &expected, |id| &contracts[id]).unwrap();
        contracts[0].push(PolyglotContractCase {
            input: input["0"].clone(),
            expected_output: json!({"v":0}),
        });
        assert!(
            validate_binding_contracts(&nodes, &input, &expected, |id| &contracts[id]).is_err()
        );
    }

    #[test]
    fn language_neutral_binding_preserves_nested_json_and_null() {
        let nodes = vec![
            n(0, vec![], vec![]),
            n(1, vec![0], vec![(0, "v", "payload")]),
        ];
        let sorted = order(&nodes, 2).unwrap();
        let payload = json!({"items":[1, true, null, {"name":"x"}]});
        let input = json!({"0":{"x":payload}});
        let expected = json!({"0":{"v":payload},"1":{"result":payload}});
        let output = execute(
            &nodes,
            &sorted,
            &input,
            &expected,
            |id, v| -> Result<Value, String> {
                Ok(if id == 0 {
                    json!({"v":v["x"]})
                } else {
                    json!({"result":v["payload"]})
                })
            },
        )
        .unwrap();
        assert_eq!(output, expected);
        let null_expected = json!({"0":{"v":null},"1":{"result":null}});
        assert!(validate_case(&nodes, &input, &null_expected).is_ok());
    }

    #[test]
    fn multiple_roots_and_sinks() {
        let nodes = vec![
            n(2, vec![0, 1], vec![(0, "v", "a"), (1, "v", "b")]),
            n(1, vec![], vec![]),
            n(0, vec![], vec![]),
            n(3, vec![0], vec![(0, "v", "x")]),
        ];
        let sorted = order(&nodes, 4).unwrap();
        let expected = json!({"0":{"v":2},"1":{"v":7},"2":{"v":9},"3":{"v":2}});
        let actual = execute(
            &nodes,
            &sorted,
            &json!({"0":{"v":2},"1":{"v":7}}),
            &expected,
            |id, v| -> Result<Value, String> {
                Ok(match id {
                    0 | 1 => v.clone(),
                    2 => json!({"v":v["a"].as_i64().unwrap()+v["b"].as_i64().unwrap()}),
                    _ => json!({"v":v["x"]}),
                })
            },
        )
        .unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    #[ignore = "requires Docker and pinned COMPOSER_PYTHON_IMAGE_ID / COMPOSER_NODE_IMAGE_ID"]
    fn live_python_node_diamond_and_rejected_intermediate() {
        use crate::{
            PolyglotComponent, PolyglotContractCase, PolyglotOptions, PolyglotPipelineCase,
            compose_verified_polyglot_graph,
        };
        use composer_intelligence::{
            CapsuleOptions, SourceLanguage, analyze_repository, create_feature_capsule,
        };
        use std::{fs, path::PathBuf};
        let python = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let node = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        let root =
            std::env::temp_dir().join(format!("composer-graph-live-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("README.md"), "original target\n").unwrap();
        let defs = [
            (
                SourceLanguage::Python,
                "main.py",
                python.as_str(),
                "import json,sys\ndef root_value(x): return x\nif __name__=='__main__': print(json.dumps({'v':root_value(json.load(sys.stdin)['x'])}))\n",
                "root_value",
                json!({"x":4}),
                json!({"v":4}),
            ),
            (
                SourceLanguage::JavaScript,
                "main.js",
                node.as_str(),
                "const fs=require('fs'); function twice(x){return x*2;} const x=JSON.parse(fs.readFileSync(0,'utf8')); console.log(JSON.stringify({v:twice(x.x)}));\n",
                "twice",
                json!({"x":4}),
                json!({"v":8}),
            ),
            (
                SourceLanguage::Python,
                "main.py",
                python.as_str(),
                "import json,sys\ndef increment(x): return x+1\nif __name__=='__main__': print(json.dumps({'v':increment(json.load(sys.stdin)['x'])}))\n",
                "increment",
                json!({"x":4}),
                json!({"v":5}),
            ),
            (
                SourceLanguage::JavaScript,
                "main.js",
                node.as_str(),
                "const fs=require('fs'); function merge(a,b){return a+b;} const x=JSON.parse(fs.readFileSync(0,'utf8')); console.log(JSON.stringify({sum:merge(x.left,x.right)}));\n",
                "merge",
                json!({"left":8,"right":5}),
                json!({"sum":13}),
            ),
        ];
        let mut components = vec![];
        for (i, (language, entry, image, source, symbol, input, expected_output)) in
            defs.into_iter().enumerate()
        {
            let dir = root.join(format!("source-{i}"));
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("LICENSE-MIT"), "MIT License\n").unwrap();
            fs::write(dir.join(entry), source).unwrap();
            let graph = analyze_repository(&dir).unwrap();
            let seed = graph.symbols.iter().find(|s| s.name == symbol).unwrap();
            let capsule = root.join(format!("capsule-{i}"));
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: format!("graph-node-{i}"),
                    description: format!("Reviewed graph node {i}"),
                    seed_symbol_ids: vec![seed.id.clone()],
                    output_dir: capsule.clone(),
                },
            )
            .unwrap();
            components.push(PolyglotComponent {
                capsule_root: capsule,
                language,
                entrypoint: entry.into(),
                runtime_image_id: image.into(),
                contract_cases: vec![PolyglotContractCase {
                    input,
                    expected_output,
                }],
            });
        }
        let mut options = PolyglotOptions {
            components,
            pipeline_cases: vec![PolyglotPipelineCase {
                input: json!({"0":{"x":4}}),
                expected_output: json!({"0":{"v":4},"1":{"v":8},"2":{"v":5},"3":{"sum":13}}),
            }],
            target_root: target.clone(),
            output_root: root.join("published"),
            license_reviewed: true,
        };
        let result = compose_verified_polyglot_graph(&options, &diamond()).unwrap();
        assert_eq!(result.status, "verified_cross_language_graph_contracts");
        assert_eq!(result.components.len(), 4);
        assert_eq!(result.languages.len(), 2);
        assert!(result.evidence_path.is_file());
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "original target\n"
        );
        options.output_root = root.join("rejected");
        options.pipeline_cases[0].expected_output["1"]["v"] = 999.into();
        assert!(compose_verified_polyglot_graph(&options, &diamond()).is_err());
        assert!(!options.output_root.exists());
    }
}
