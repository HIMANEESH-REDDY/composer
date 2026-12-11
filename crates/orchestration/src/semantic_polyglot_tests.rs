use super::*;
use composer_integration::{ApiScalar, PolyglotPipelineCase};
use serde_json::json;

#[test]
#[ignore = "requires exact local Python and Node Docker image IDs"]
fn live_semantic_adapter_orchestration() {
    run_semantic_pipeline(None);
}

#[test]
#[ignore = "requires real local Ollama model and pinned Python/Node Docker images"]
fn live_inferred_semantic_adapter_orchestration() {
    let model = crate::HttpCompositionModel {
        provider: crate::ModelProvider::Ollama,
        model: std::env::var("COMPOSER_SEMANTIC_OLLAMA_MODEL").unwrap(),
    };
    run_semantic_pipeline(Some(&model));
}

fn run_semantic_pipeline(model: Option<&dyn crate::CompositionModel>) {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("composer-semantic-test-{nonce}"));
    fs::create_dir(&root).unwrap();
    let scratch = Scratch(root.clone());
    let python = std::env::var("COMPOSER_PYTHON_IMAGE_ID").unwrap();
    let node = std::env::var("COMPOSER_NODE_IMAGE_ID").unwrap();
    let target = root.join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("README.md"), "original").unwrap();
    let make =
        |id: &str, filename: &str, language, content: &str, seed: &str, image: &str, cases| {
            let dir = root.join(format!("{id}-src"));
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(filename), content).unwrap();
            fs::write(
                dir.join("LICENSE-MIT"),
                include_str!("../../../LICENSE-MIT"),
            )
            .unwrap();
            let graph = analyze_repository(&dir).unwrap();
            let symbol = graph.symbols.iter().find(|s| s.name == seed).unwrap();
            let capsule = root.join(id);
            create_feature_capsule(
                &graph,
                &CapsuleOptions {
                    capability_id: id.into(),
                    description: "independent fixture".into(),
                    seed_symbol_ids: vec![symbol.id.clone()],
                    output_dir: capsule.clone(),
                },
            )
            .unwrap();
            PolyglotComponent {
                capsule_root: capsule,
                language,
                entrypoint: filename.into(),
                runtime_image_id: image.into(),
                contract_cases: cases,
            }
        };
    let producer = make(
        "producer",
        "main.py",
        SourceLanguage::Python,
        "import json,sys\ndef convert(v):\n    return {'price':v['price']*100,'quantity':v['quantity']}\nprint(json.dumps(convert(json.load(sys.stdin))))\n",
        "convert",
        &python,
        vec![PolyglotContractCase {
            input: json!({"price":7,"quantity":3}),
            expected_output: json!({"price":700,"quantity":3}),
        }],
    );
    let consumer = make(
        "consumer",
        "main.js",
        SourceLanguage::JavaScript,
        "const fs=require('fs'); function total(v){return {total:v.cost*v.count}}; console.log(JSON.stringify(total(JSON.parse(fs.readFileSync(0,'utf8')))));",
        "total",
        &node,
        vec![PolyglotContractCase {
            input: json!({"cost":700,"count":3}),
            expected_output: json!({"total":2100}),
        }],
    );
    let field = |name: &str, meaning: &str| SemanticField {
        name: name.into(),
        meaning: meaning.into(),
        kind: ApiScalar::Integer,
    };
    let edge = SemanticAdapterEdge {
        after_component: 0,
        source: vec![
            field("price", "order.price_cents"),
            field("quantity", "order.quantity"),
        ],
        target: vec![
            field("count", "order.quantity"),
            field("cost", "order.price_cents"),
        ],
        contract_cases: vec![PolyglotContractCase {
            input: json!({"price":700,"quantity":3}),
            expected_output: json!({"cost":700,"count":3}),
        }],
    };
    let options = PolyglotOptions {
        components: vec![producer, consumer],
        pipeline_cases: vec![PolyglotPipelineCase {
            input: json!({"price":7,"quantity":3}),
            expected_output: json!({"total":2100}),
        }],
        target_root: target.clone(),
        output_root: root.join("published"),
        license_reviewed: true,
    };
    let described = |name: &str, description: &str| crate::DescribedField {
        name: name.into(),
        description: description.into(),
        kind: ApiScalar::Integer,
    };
    let inferred_edge = InferredSemanticAdapterEdge {
        after_component: 0,
        source: vec![
            described("price", "Unit price in cents"),
            described("quantity", "Number of units purchased"),
        ],
        target: vec![
            described("count", "Number of units in the order"),
            described("cost", "Price per unit in cents"),
        ],
        contract_cases: edge.contract_cases.clone(),
    };
    let execute = |options: &PolyglotOptions| {
        if let Some(model) = model {
            compose_inferred_semantic_polyglot(
                model,
                options,
                std::slice::from_ref(&inferred_edge),
                &python,
            )
        } else {
            compose_semantic_polyglot(options, std::slice::from_ref(&edge), &python)
        }
    };
    let evidence = execute(&options).unwrap();
    assert_eq!(evidence.payload["pipeline_cases_passed"], 1);
    assert_eq!(evidence.payload["components"].as_array().unwrap().len(), 3);
    assert_eq!(
        fs::read_to_string(target.join("README.md")).unwrap(),
        "original"
    );
    let mut rejected = options.clone();
    rejected.output_root = root.join("rejected");
    rejected.pipeline_cases[0].expected_output = json!({"total":2101});
    assert!(execute(&rejected).is_err());
    assert!(!rejected.output_root.exists());
    println!("semantic edge generated, independently verified and published; mismatch refused");
    drop(scratch);
}

#[test]
fn inferred_adapter_rejects_missing_review_or_contract_before_model() {
    struct Never;
    impl crate::CompositionModel for Never {
        fn complete(&self, _: &str, _: &serde_json::Value) -> Result<String, String> {
            panic!("invalid pipeline reached model")
        }
    }
    let options = PolyglotOptions {
        components: vec![],
        pipeline_cases: vec![],
        target_root: PathBuf::from("unused"),
        output_root: PathBuf::from("unused-output"),
        license_reviewed: false,
    };
    assert!(compose_inferred_semantic_polyglot(&Never, &options, &[], "invalid").is_err());
}
