//! Bind inferred architecture to reviewed multi-language process components.
//! Candidate metadata is advisory; independent cases never enter model prompts.
use crate::{CompositionModel, DescribedField};
use composer_core::ArchitecturePlan;
use composer_integration::{
    ApiScalar, GraphField, JsonAdapterField, PolyglotGraphNode, PolyglotOptions,
    compile_json_adapter, compose_verified_polyglot_graph, compose_verified_process_graph,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedProcessInterface {
    pub description: String,
    pub input: Vec<DescribedField>,
    pub output: Vec<DescribedField>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    candidate_id: Option<String>,
}

impl ReviewedProcessInterface {
    /// Project only the scalar JSON interface. Dependencies, runtime requirements,
    /// and units are deliberately NOT translated into execution permissions.
    /// The original portable contract must be retained and reviewed separately.
    /// Reject types or constraints the legacy adapter cannot represent exactly.
    pub fn from_capability_contract_shape(
        contract: &composer_core::CapabilityContract,
    ) -> Result<Self, String> {
        use composer_core::{ContractField, ContractType, JSON_SAFE_INTEGER_MAX};
        contract.validate().map_err(|e| e.to_string())?;
        let convert = |fields: &[ContractField]| -> Result<Vec<DescribedField>, String> {
            fields
                .iter()
                .map(|f| {
                    if f.unit.is_some() {
                        return Err(format!("scalar adapter cannot preserve unit of {}", f.name));
                    }
                    let kind = match &f.data_type {
                        ContractType::Text => ApiScalar::Text,
                        ContractType::Boolean => ApiScalar::Boolean,
                        ContractType::Integer { minimum, maximum }
                            if *minimum == -JSON_SAFE_INTEGER_MAX
                                && *maximum == JSON_SAFE_INTEGER_MAX =>
                        {
                            ApiScalar::Integer
                        }
                        _ => {
                            return Err(format!(
                                "scalar adapter cannot represent type or range of {}",
                                f.name
                            ));
                        }
                    };
                    Ok(DescribedField {
                        name: f.name.clone(),
                        description: f.description.clone(),
                        kind,
                    })
                })
                .collect()
        };
        let interface = Self {
            description: contract.description.clone(),
            input: convert(&contract.inputs)?,
            output: convert(&contract.outputs)?,
        };
        validate_interface(&interface)?;
        Ok(interface)
    }
}

fn validate_fields(fields: &[DescribedField]) -> Result<(), String> {
    if fields.len() > 32 {
        return Err("interface exceeds 32 fields".into());
    }
    if fields.is_empty() {
        return Ok(());
    }
    let mut names = BTreeSet::new();
    for f in fields {
        if !names.insert(&f.name)
            || f.description.trim().is_empty()
            || f.description.len() > 512
            || f.description.chars().any(char::is_control)
        {
            return Err("invalid reviewed field".into());
        }
    }
    compile_json_adapter(
        &fields
            .iter()
            .map(|f| JsonAdapterField {
                source: f.name.clone(),
                target: f.name.clone(),
                kind: f.kind,
            })
            .collect::<Vec<_>>(),
    )?;
    Ok(())
}
pub(crate) fn shape(value: &Value, fields: &[DescribedField]) -> Result<(), String> {
    let obj = value
        .as_object()
        .ok_or("reviewed interface requires JSON object")?;
    if obj.len() != fields.len() {
        return Err("reviewed interface shape mismatch".into());
    }
    for f in fields {
        let v = obj.get(&f.name).ok_or("missing reviewed interface field")?;
        let valid = match f.kind {
            ApiScalar::Integer => v
                .as_i64()
                .is_some_and(|n| (-9007199254740991..=9007199254740991).contains(&n)),
            ApiScalar::Text => v.is_string(),
            ApiScalar::Boolean => v.is_boolean(),
        };
        if !valid {
            return Err("reviewed interface type mismatch".into());
        }
    }
    Ok(())
}
pub(crate) fn validate_interfaces(interfaces: &[ReviewedProcessInterface]) -> Result<(), String> {
    if !(2..=16).contains(&interfaces.len()) {
        return Err("requires 2-16 reviewed process interfaces".into());
    }
    for p in interfaces {
        validate_interface(p)?;
    }
    Ok(())
}
pub(crate) fn validate_interface(p: &ReviewedProcessInterface) -> Result<(), String> {
    if p.description.trim().is_empty()
        || p.description.len() > 512
        || p.description.chars().any(char::is_control)
    {
        return Err("invalid reviewed component description".into());
    }
    validate_fields(&p.input)?;
    validate_fields(&p.output)?;
    if p.output.is_empty() {
        return Err("reviewed output cannot be empty".into());
    }
    Ok(())
}
fn bind_graph(
    provider: &dyn CompositionModel,
    plan: &ArchitecturePlan,
    interfaces: &[ReviewedProcessInterface],
    root_slots: &BTreeSet<usize>,
) -> Result<(Vec<PolyglotGraphNode>, BTreeMap<String, usize>), String> {
    plan.validate().map_err(|e| e.to_string())?;
    validate_interfaces(interfaces)?;
    let nodes = plan
        .subsystems
        .iter()
        .filter(|n| n.id.starts_with("inferred-"))
        .map(|n| (n.id.clone(), n))
        .collect::<BTreeMap<_, _>>();
    if nodes.len() != interfaces.len() {
        return Err("architecture must cover every reviewed component exactly once".into());
    }
    // The independent external input schema identifies the root interfaces.
    // It cannot add an architecture edge or supply expected output values.
    let root_count = nodes
        .values()
        .filter(|node| !node.depends_on.iter().any(|id| nodes.contains_key(id)))
        .count();
    if root_count != root_slots.len() {
        return Err(format!(
            "architecture root count conflicts with reviewed external inputs (inferred roots {root_count}, reviewed roots {}, inferred nodes {})",
            root_slots.len(),
            nodes.len()
        ));
    }
    let mut used = BTreeSet::new();
    let mut assignments = BTreeMap::<String, usize>::new();
    let mut graph = vec![];
    while graph.len() < nodes.len() {
        let ready = nodes
            .iter()
            .filter(|(id, n)| {
                !assignments.contains_key(*id)
                    && n.depends_on
                        .iter()
                        .filter(|d| nodes.contains_key(*d))
                        .all(|d| assignments.contains_key(d))
            })
            .map(|(id, n)| (id.clone(), *n))
            .collect::<Vec<_>>();
        if ready.is_empty() {
            return Err("inferred architecture dependency cycle".into());
        }
        for (id, n) in ready {
            let deps = n
                .depends_on
                .iter()
                .filter_map(|d| assignments.get(d).copied())
                .collect::<Vec<_>>();
            let mut source = vec![];
            let mut origins = BTreeMap::new();
            let mut groups = BTreeMap::new();
            for &dep in &deps {
                for (i, f) in interfaces[dep].output.iter().enumerate() {
                    let alias = format!("p{dep}_f{i}");
                    source.push(DescribedField {
                        name: alias.clone(),
                        kind: f.kind,
                        description: format!(
                            "{} from {}",
                            f.description, interfaces[dep].description
                        )
                        .chars()
                        .take(512)
                        .collect(),
                    });
                    origins.insert(alias.clone(), (dep, f.name.clone()));
                    groups.insert(alias, dep.to_string());
                }
            }
            let eligible = interfaces
                .iter()
                .enumerate()
                .filter(|(i, p)| {
                    !used.contains(i)
                        && (deps.is_empty() == root_slots.contains(i))
                        && (deps.is_empty()
                            || (!p.input.is_empty()
                                && p.input.len() >= deps.len()
                                && p.input.len() <= source.len()
                                && [ApiScalar::Integer, ApiScalar::Boolean, ApiScalar::Text]
                                    .iter()
                                    .all(|k| {
                                        let count = |fields: &[DescribedField]| {
                                            fields
                                                .iter()
                                                .filter(|f| {
                                                    std::mem::discriminant(&f.kind)
                                                        == std::mem::discriminant(k)
                                                })
                                                .count()
                                        };
                                        count(&p.input) <= count(&source)
                                    })))
                })
                .collect::<Vec<_>>();
            if eligible.is_empty() {
                return Err("no compatible reviewed process candidate".into());
            }
            provider.construction_scope(&format!("polyglot-selection:{id}"));
            let candidates=eligible.iter().map(|(i,p)|json!({"candidate_id":format!("process-{i}"),
                "description":p.description,"builder":"reviewed_process","input":p.input,"output":p.output})).collect::<Vec<_>>();
            let picked=crate::assisted::retry_json::<Choice,_>(provider,crate::unified_construction::SELECT_STAGE,
                json!({"subsystem":id,"purpose":n.purpose,"dependencies":n.depends_on,"predecessor_fields":source,"candidates":candidates}),
                |c|match c.candidate_id{None=>Ok(None),Some(id)=>eligible.iter().find(|(i,_)|id==format!("process-{i}"))
                    .map(|(i,_)|Some(*i)).ok_or("invalid reviewed process candidate".into())})?
                .ok_or("model declined reviewed process selection")?;
            let fields = if deps.is_empty() {
                vec![]
            } else {
                provider.construction_scope(&format!("polyglot-mapping:{id}"));
                let context = json!({"requirement":plan.requirement,"subsystem":id,"purpose":n.purpose,
                    "predecessors":n.depends_on,"source_origins":origins,
                    "target_interface":interfaces[picked].description});
                let mapping = crate::semantic_inference::infer_semantic_projection_with_context(
                    provider,
                    &source,
                    &interfaces[picked].input,
                    &groups,
                    Some(&context),
                )?;
                mapping
                    .fields
                    .iter()
                    .map(|f| {
                        let (predecessor, field) =
                            origins.get(&f.source).ok_or("unknown inferred field")?;
                        Ok(GraphField {
                            predecessor: *predecessor,
                            field: field.clone(),
                            target: f.target.clone(),
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?
            };
            used.insert(picked);
            assignments.insert(id, picked);
            graph.push(PolyglotGraphNode {
                component: picked,
                depends_on: deps,
                fields,
            });
        }
    }
    Ok((graph, assignments))
}

pub(crate) fn bind_graph_for_cases(
    provider: &dyn CompositionModel,
    plan: &ArchitecturePlan,
    interfaces: &[ReviewedProcessInterface],
    cases: &[composer_integration::PolyglotPipelineCase],
) -> Result<(Vec<PolyglotGraphNode>, BTreeMap<String, usize>), String> {
    validate_interfaces(interfaces)?;
    // Derive only root slot identities from input schemas. No case values,
    // expected outputs or oracle feedback are sent to the model.
    let mut reviewed_roots = None;
    for case in cases {
        let inputs = case.input.as_object().ok_or("invalid graph input oracle")?;
        let mut roots = BTreeSet::new();
        for (key, value) in inputs {
            let slot = key
                .parse::<usize>()
                .map_err(|_| "invalid root slot identity")?;
            if slot >= interfaces.len() || slot.to_string() != *key {
                return Err("invalid root slot identity".into());
            }
            shape(value, &interfaces[slot].input)?;
            roots.insert(slot);
        }
        if roots.is_empty() {
            return Err("independent root inputs required".into());
        }
        if let Some(prior) = &reviewed_roots {
            if prior != &roots {
                return Err("inconsistent reviewed root slots".into());
            }
        } else {
            reviewed_roots = Some(roots);
        }
    }
    let roots = reviewed_roots.ok_or("independent graph oracle required")?;
    let (graph, assignments) = bind_graph(provider, plan, interfaces, &roots)?;
    validate_oracles(cases, interfaces, &graph)?;
    Ok((graph, assignments))
}

pub(crate) fn validate_oracles(
    cases: &[composer_integration::PolyglotPipelineCase],
    interfaces: &[ReviewedProcessInterface],
    graph: &[PolyglotGraphNode],
) -> Result<(), String> {
    let roots = graph
        .iter()
        .filter(|n| n.depends_on.is_empty())
        .map(|n| n.component.to_string())
        .collect::<BTreeSet<_>>();
    let all = (0..interfaces.len())
        .map(|i| i.to_string())
        .collect::<BTreeSet<_>>();
    if cases.is_empty() {
        return Err("independent graph oracle required".into());
    }
    for c in cases {
        let inputs = c.input.as_object().ok_or("invalid graph input oracle")?;
        let outputs = c
            .expected_output
            .as_object()
            .ok_or("invalid graph output oracle")?;
        if inputs.keys().cloned().collect::<BTreeSet<_>>() != roots
            || outputs.keys().cloned().collect::<BTreeSet<_>>() != all
        {
            return Err(format!(
                "oracle does not cover every root and node (inferred roots {roots:?}, input roots {:?}, inferred node count {}, expected node count {})",
                inputs.keys().collect::<Vec<_>>(),
                graph.len(),
                outputs.len()
            ));
        }
        for n in graph {
            let p = &interfaces[n.component];
            let key = n.component.to_string();
            if n.depends_on.is_empty() {
                shape(&inputs[&key], &p.input)?;
            }
            shape(&outputs[&key], &p.output)?;
        }
    }
    Ok(())
}

/// Infer and bind an architecture, then run the existing isolated capsule
/// verifier and publish only after each node and end-to-end contract passes.
pub fn construct_inferred_polyglot_graph(
    provider: &dyn CompositionModel,
    requirement: &str,
    options: &PolyglotOptions,
    interfaces: &[ReviewedProcessInterface],
) -> Result<Value, String> {
    construct_inferred_polyglot_graph_with_discovery(
        provider,
        requirement,
        options,
        interfaces,
        None,
        false,
    )
}
pub(crate) fn construct_inferred_polyglot_graph_with_discovery(
    provider: &dyn CompositionModel,
    requirement: &str,
    options: &PolyglotOptions,
    interfaces: &[ReviewedProcessInterface],
    discovery: Option<&Value>,
    allow_single_runtime: bool,
) -> Result<Value, String> {
    validate_interfaces(interfaces)?;
    if !options.license_reviewed || options.components.len() != interfaces.len() {
        return Err("reviewed component/interface coverage required".into());
    }
    for (c, p) in options.components.iter().zip(interfaces) {
        if c.contract_cases.is_empty() {
            return Err("independent component contracts required".into());
        }
        for case in &c.contract_cases {
            shape(&case.input, &p.input)?;
            shape(&case.expected_output, &p.output)?;
        }
    }
    let parent = options
        .output_root
        .parent()
        .ok_or("missing output parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let destination = parent.join(
        options
            .output_root
            .file_name()
            .ok_or("missing output name")?,
    );
    // A private sibling stage must never be nested inside any input tree.
    for path in std::iter::once(&options.target_root)
        .chain(options.components.iter().map(|c| &c.capsule_root))
    {
        let source = path.canonicalize().map_err(|e| e.to_string())?;
        if destination.starts_with(&source) || source.starts_with(&destination) {
            return Err("construction output overlaps reviewed input".into());
        }
    }
    let acceptance = json!({"component_cases":options.components.iter().map(|c|&c.contract_cases).collect::<Vec<_>>(),
        "graph_cases":options.pipeline_cases});
    crate::native_construction::construct_native(
        provider,
        requirement,
        &acceptance,
        &destination,
        "inferred-polyglot-graph",
        "polyglot-graph-model.json",
        |root, plan| {
            let (graph, assignments) =
                bind_graph_for_cases(provider, plan, interfaces, &options.pipeline_cases)?;
            stage_bound_graph(
                root,
                options,
                interfaces,
                &graph,
                &assignments,
                discovery,
                allow_single_runtime,
            )
        },
    )
}
pub(crate) fn stage_bound_graph(
    root: &std::path::Path,
    options: &PolyglotOptions,
    interfaces: &[ReviewedProcessInterface],
    graph: &[PolyglotGraphNode],
    assignments: &BTreeMap<String, usize>,
    discovery: Option<&Value>,
    allow_single_runtime: bool,
) -> Result<(Value, Value), String> {
    validate_oracles(&options.pipeline_cases, interfaces, graph)?;
    let mut staged = options.clone();
    staged.output_root = root.join("application");
    let result = if allow_single_runtime {
        compose_verified_process_graph(&staged, graph)
    } else {
        compose_verified_polyglot_graph(&staged, graph)
    }
    .map_err(|e| e.to_string())?;
    let evidence: Value =
        serde_json::from_slice(&fs::read(&result.evidence_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if evidence["all_graph_node_outputs_independently_verified"] != true
        || result.pipeline_cases_passed != options.pipeline_cases.len()
        || result.components.len() != interfaces.len()
    {
        return Err("incomplete verified graph evidence".into());
    }
    Ok((
        json!({"assignments":assignments,"graph":graph,"reviewed_interfaces":interfaces,"upstream_discovery":discovery}),
        json!({"scope":"reviewed scalar JSON interfaces and inferred acyclic process graph",
            "all_graph_node_outputs_independently_verified":true,"graph_cases_passed":result.pipeline_cases_passed,
            "languages":result.languages,"component_count":result.components.len(),
            "runtime_family_count":evidence["runtime_family_count"],"polyglot_verified":evidence["polyglot_verified"],
            "evidence_path":"application/.composer/polyglot/evidence.json","graph_evidence":evidence}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Picker;
    impl CompositionModel for Picker {
        fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
            assert!(!input.to_string().contains("987654321"));
            let candidates = input["input"]["candidates"].as_array().unwrap();
            if system == crate::unified_construction::SELECT_STAGE {
                let name = input["input"]["subsystem"].as_str().unwrap();
                let wanted = if name == "inferred-produce" {
                    "process-0"
                } else {
                    "process-1"
                };
                assert!(candidates.iter().any(|c| c["candidate_id"] == wanted));
                return Ok(json!({"candidate_id":wanted}).to_string());
            }
            assert_eq!(system, crate::semantic_inference::SYSTEM);
            Ok(json!({"candidate_id":candidates[0]["candidate_id"]}).to_string())
        }
    }
    fn interfaces() -> Vec<ReviewedProcessInterface> {
        let f = |name: &str| DescribedField {
            name: name.into(),
            kind: ApiScalar::Integer,
            description: "Item quantity".into(),
        };
        vec![
            ReviewedProcessInterface {
                description: "Produce quantity".into(),
                input: vec![f("x")],
                output: vec![f("v")],
            },
            ReviewedProcessInterface {
                description: "Consume quantity".into(),
                input: vec![f("amount")],
                output: vec![f("total")],
            },
        ]
    }
    #[test]
    fn inferred_edge_maps_reviewed_schemas() {
        let node = |id: &str, depends_on: Vec<String>| composer_core::SubsystemPlan {
            id: id.into(),
            title: id.into(),
            purpose: "Handle item quantity".into(),
            depends_on,
            risk: composer_core::DecisionRisk::High,
        };
        let plan = composer_core::compile_inferred_architecture(
            "Build a quantity application",
            &[
                node("inferred-produce", vec![]),
                node("inferred-consume", vec!["inferred-produce".into()]),
            ],
        )
        .unwrap();
        let (graph, assignments) =
            bind_graph(&Picker, &plan, &interfaces(), &BTreeSet::from([0])).unwrap();
        assert_eq!(assignments["inferred-produce"], 0);
        assert_eq!(assignments["inferred-consume"], 1);
        assert_eq!(graph[1].fields[0].field, "v");
        assert_eq!(graph[1].fields[0].target, "amount");
    }
    #[test]
    fn graph_mapping_receives_original_dataflow_requirement_without_oracle_values() {
        const REQUIREMENT: &str = "Produce item quantity. The consumer depends on the producer and consumes its quantity result.";
        struct ContextPicker;
        impl CompositionModel for ContextPicker {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                if system == crate::semantic_inference::SYSTEM {
                    assert!(!input.to_string().contains("987654321"));
                    if input["input"]["product_context"]["requirement"] != REQUIREMENT {
                        return Ok(r#"{"candidate_id":null}"#.into());
                    }
                }
                Picker.complete(system, input)
            }
        }
        let node = |id: &str, depends_on: Vec<String>| composer_core::SubsystemPlan {
            id: id.into(),
            title: id.into(),
            purpose: "Handle item quantity".into(),
            depends_on,
            risk: composer_core::DecisionRisk::High,
        };
        let plan = composer_core::compile_inferred_architecture(
            REQUIREMENT,
            &[
                node("inferred-produce", vec![]),
                node("inferred-consume", vec!["inferred-produce".into()]),
            ],
        )
        .unwrap();
        let cases = [composer_integration::PolyglotPipelineCase {
            input: json!({"0":{"x":1}}),
            expected_output: json!({"0":{"v":987654321},"1":{"total":987654321}}),
        }];
        let (graph, _) =
            bind_graph_for_cases(&ContextPicker, &plan, &interfaces(), &cases).unwrap();
        assert_eq!(graph[1].fields[0].field, "v");
        assert_eq!(graph[1].fields[0].target, "amount");
    }

    #[test]
    fn reviewed_external_inputs_constrain_root_selection() {
        struct LastPicker;
        impl CompositionModel for LastPicker {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                assert!(!input.to_string().contains("987654321"));
                if system == crate::unified_construction::SELECT_STAGE {
                    let candidates = input["input"]["candidates"].as_array().unwrap();
                    return Ok(
                        json!({"candidate_id":candidates.last().unwrap()["candidate_id"]})
                            .to_string(),
                    );
                }
                Picker.complete(system, input)
            }
        }
        let node = |id: &str, depends_on: Vec<String>| composer_core::SubsystemPlan {
            id: id.into(),
            title: id.into(),
            purpose: "Handle quantity".into(),
            depends_on,
            risk: composer_core::DecisionRisk::High,
        };
        let plan = composer_core::compile_inferred_architecture(
            "Build a quantity application",
            &[
                node("inferred-produce", vec![]),
                node("inferred-consume", vec!["inferred-produce".into()]),
            ],
        )
        .unwrap();
        let cases = [composer_integration::PolyglotPipelineCase {
            input: json!({"0":{"x":1}}),
            expected_output: json!({"0":{"v":987654321},"1":{"total":987654321}}),
        }];
        let (graph, assignments) =
            bind_graph_for_cases(&LastPicker, &plan, &interfaces(), &cases).unwrap();
        assert_eq!(assignments["inferred-produce"], 0);
        assert_eq!(assignments["inferred-consume"], 1);
        assert_eq!(graph[1].depends_on, vec![0]);
    }

    #[test]
    fn disconnected_graph_refuses_before_model_selection_with_bounded_counts() {
        struct NeverPick;
        impl CompositionModel for NeverPick {
            fn complete(&self, _: &str, _: &Value) -> Result<String, String> {
                panic!("invalid graph must not reach model selection");
            }
        }
        let node = |id: &str| composer_core::SubsystemPlan {
            id: id.into(),
            title: id.into(),
            purpose: "Handle item quantity".into(),
            depends_on: vec![],
            risk: composer_core::DecisionRisk::High,
        };
        let plan = composer_core::compile_inferred_architecture(
            "Build a quantity application",
            &[node("inferred-produce"), node("inferred-consume")],
        )
        .unwrap();
        let cases = [composer_integration::PolyglotPipelineCase {
            input: json!({"0":{"x":1}}),
            expected_output: json!({"0":{"v":987654321},"1":{"total":987654321}}),
        }];
        let error = bind_graph_for_cases(&NeverPick, &plan, &interfaces(), &cases).unwrap_err();
        assert!(error.contains("inferred roots 2, reviewed roots 1, inferred nodes 2"));
        assert!(!error.contains("987654321"));
    }

    #[test]
    fn reviewed_shape_rejects_wrong_type_and_unreviewed_fields() {
        let p = interfaces();
        assert!(shape(&json!({"v":987654321}), &p[0].output).is_ok());
        assert!(shape(&json!({"v":true}), &p[0].output).is_err());
        assert!(shape(&json!({"v":1,"other":2}), &p[0].output).is_err());
    }

    #[test]
    #[ignore = "requires Windows, Docker, pinned Python/Node images and a real local model"]
    fn live_inferred_graph_publication_and_mutation_rejection() {
        use composer_integration::{PolyglotComponent, PolyglotContractCase, PolyglotPipelineCase};
        use composer_intelligence::{
            CapsuleOptions, SourceLanguage, analyze_repository, create_feature_capsule,
        };
        use std::path::PathBuf;
        let provider = crate::HttpCompositionModel {
            provider: crate::ModelProvider::Ollama,
            model: std::env::var("COMPOSER_GRAPH_MODEL").expect("set a real local model"),
        };
        let python = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
        let node = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
        // Only this authored opt-in fixture supports retaining a local bundle.
        // Normal test runs still clean up on success and failure.
        let retain = std::env::var_os("COMPOSER_INVENTORY_RETAIN_PARENT").map(PathBuf::from);
        let parent = match &retain {
            Some(path) => {
                assert!(path.is_absolute() && path.is_dir());
                path.canonicalize().unwrap()
            }
            None => std::env::temp_dir(),
        };
        let root = parent.join(format!("composer-inferred-graph-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Cleanup(Option<PathBuf>);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Some(path) = &self.0 {
                    let _ = fs::remove_dir_all(path);
                }
            }
        }
        let mut cleanup = Cleanup(Some(root.clone()));
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("README.md"), "original target\n").unwrap();
        let f = |name: &str, description: &str| DescribedField {
            name: name.into(),
            kind: ApiScalar::Integer,
            description: description.into(),
        };
        let interfaces = vec![
            ReviewedProcessInterface {
                description: "Produce an inventory quantity by doubling the incoming quantity"
                    .into(),
                input: vec![f("quantity", "Incoming inventory quantity")],
                output: vec![f("doubled", "Doubled inventory quantity")],
            },
            ReviewedProcessInterface {
                description: "Consume the doubled quantity and add one handling unit".into(),
                input: vec![f("amount", "Doubled inventory quantity")],
                output: vec![f("total", "Inventory quantity plus one handling unit")],
            },
        ];
        let defs = [
            (
                SourceLanguage::Python,
                "main.py",
                python.as_str(),
                "import json,sys\ndef produce(x): return x*2\nif __name__=='__main__': print(json.dumps({'doubled':produce(json.load(sys.stdin)['quantity'])}))\n",
                "produce",
                json!({"quantity":4}),
                json!({"doubled":8}),
            ),
            (
                SourceLanguage::JavaScript,
                "main.js",
                node.as_str(),
                "const fs=require('fs'); function consume(x){return x+1;} const x=JSON.parse(fs.readFileSync(0,'utf8')); console.log(JSON.stringify({total:consume(x.amount)}));\n",
                "consume",
                json!({"amount":8}),
                json!({"total":9}),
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
            let analysis = analyze_repository(&dir).unwrap();
            let seed = analysis.symbols.iter().find(|s| s.name == symbol).unwrap();
            let capsule = root.join(format!("capsule-{i}"));
            create_feature_capsule(
                &analysis,
                &CapsuleOptions {
                    capability_id: format!("inferred-node-{i}"),
                    description: format!("Reviewed inventory operation {i}"),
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
            pipeline_cases: vec![
                PolyglotPipelineCase {
                    input: json!({"0":{"quantity":7}}),
                    expected_output: json!({"0":{"doubled":14},"1":{"total":15}}),
                },
                PolyglotPipelineCase {
                    input: json!({"0":{"quantity":0}}),
                    expected_output: json!({"0":{"doubled":0},"1":{"total":1}}),
                },
            ],
            target_root: target.clone(),
            output_root: root.join("published"),
            license_reviewed: true,
        };
        let requirement = "Build an inventory quantity application with exactly two subsystems: a producer that doubles the quantity and a consumer that adds one handling unit to the producer's output. The consumer depends on the producer.";
        let proof =
            construct_inferred_polyglot_graph(&provider, requirement, &options, &interfaces)
                .unwrap();
        assert_eq!(proof["runtime"]["graph_cases_passed"], 2);
        assert_eq!(proof["runtime"]["component_count"], 2);
        assert_eq!(
            proof["runtime"]["all_graph_node_outputs_independently_verified"],
            true
        );
        assert_eq!(proof["whole_architecture_verified"], false);
        assert!(
            options
                .output_root
                .join("application/.composer/polyglot/evidence.json")
                .is_file()
        );
        options.output_root = root.join("rejected");
        options.pipeline_cases[0].expected_output["0"]["doubled"] = 999.into();
        assert!(
            construct_inferred_polyglot_graph(&provider, requirement, &options, &interfaces)
                .is_err()
        );
        assert!(!options.output_root.exists());
        assert_eq!(
            fs::read_to_string(target.join("README.md")).unwrap(),
            "original target\n"
        );
        if retain.is_some() {
            cleanup.0 = None;
            println!("RETAINED_INVENTORY={}", root.display());
        }
    }
}

#[cfg(test)]
mod portable_contract_projection_tests {
    use super::*;
    use composer_core::{
        CAPABILITY_CONTRACT_VERSION, CapabilityContract, ContractField, ContractType,
        JSON_SAFE_INTEGER_MAX, NetworkRequirement, RuntimeRequirements, StorageRequirement,
    };

    fn contract() -> CapabilityContract {
        CapabilityContract {
            schema_version: CAPABILITY_CONTRACT_VERSION,
            capability_id: "count".into(),
            revision: 1,
            description: "Count characters".into(),
            inputs: vec![ContractField {
                name: "text".into(),
                description: "Input text".into(),
                data_type: ContractType::Text,
                unit: None,
            }],
            outputs: vec![ContractField {
                name: "count".into(),
                description: "Count".into(),
                data_type: ContractType::Integer {
                    minimum: -JSON_SAFE_INTEGER_MAX,
                    maximum: JSON_SAFE_INTEGER_MAX,
                },
                unit: None,
            }],
            dependencies: vec![],
            runtime: RuntimeRequirements {
                network: NetworkRequirement::None,
                storage: StorageRequirement::None,
                minimum_memory_bytes: None,
                maximum_duration_ms: None,
            },
        }
    }

    #[test]
    fn exact_scalar_projection_uses_existing_validation() {
        let c = contract();
        let projected = ReviewedProcessInterface::from_capability_contract_shape(&c).unwrap();
        assert!(matches!(projected.input[0].kind, ApiScalar::Text));
        assert!(matches!(projected.output[0].kind, ApiScalar::Integer));
        assert!(shape(&json!({"count": JSON_SAFE_INTEGER_MAX}), &projected.output).is_ok());
        assert!(
            shape(
                &json!({"count": JSON_SAFE_INTEGER_MAX+1}),
                &projected.output
            )
            .is_err()
        );
        assert!(shape(&json!({"count": true}), &projected.output).is_err());
        assert!(shape(&json!({"count": 1, "extra":0}), &projected.output).is_err());
    }

    #[test]
    fn rejects_lossy_projection_of_ranges_units_and_structures() {
        let mut c = contract();
        for data_type in [
            ContractType::Integer {
                minimum: 0,
                maximum: 100,
            },
            ContractType::Integer {
                minimum: i64::MIN,
                maximum: i64::MAX,
            },
            ContractType::Float64,
            ContractType::Bytes,
            ContractType::Nullable {
                value: Box::new(ContractType::Text),
            },
            ContractType::Record { fields: vec![] },
            ContractType::List {
                item: Box::new(ContractType::Text),
            },
        ] {
            c.outputs[0].data_type = data_type;
            assert!(ReviewedProcessInterface::from_capability_contract_shape(&c).is_err());
        }
        c.outputs[0].data_type = ContractType::Text;
        c.outputs[0].unit = Some("m".into());
        assert!(ReviewedProcessInterface::from_capability_contract_shape(&c).is_err());
    }
}
