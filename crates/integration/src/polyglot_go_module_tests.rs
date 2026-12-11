use super::*;
use composer_intelligence::{CapsuleOptions, create_feature_capsule};
use serde_json::json;

#[test]
#[ignore = "requires immutable local Go and Python Docker images"]
fn live_go_module_python_pipeline() {
    let root = std::env::temp_dir().join(format!("composer-go-module-{}", Uuid::new_v4()));
    let go = root.join("go");
    let py = root.join("python");
    let target = root.join("target");
    fs::create_dir_all(go.join("helper")).unwrap();
    fs::create_dir_all(&py).unwrap();
    fs::create_dir_all(&target).unwrap();
    for p in [&go, &py] {
        fs::write(p.join("LICENSE-MIT"), "MIT License\n").unwrap();
    }
    fs::write(
        go.join("go.mod"),
        "module example.com/composefixture\n\ngo 1.25\n",
    )
    .unwrap();
    fs::write(go.join("main.go"), r#"package main
import (
    "encoding/json"
    "os"
    "example.com/composefixture/helper"
)
func main() {
    var req struct { Value int `json:"value"` }
    if err := json.NewDecoder(os.Stdin).Decode(&req); err != nil { panic(err) }
    if err := json.NewEncoder(os.Stdout).Encode(map[string]int{"value": helper.Double(req.Value)}); err != nil { panic(err) }
}
"#).unwrap();
    fs::write(
        go.join("helper/double.go"),
        "package helper\nfunc Double(v int) int { return v*2 }\n",
    )
    .unwrap();
    fs::write(py.join("main.py"), "import json,sys\ndef increment(v):\n    return v+1\nprint(json.dumps({'value':increment(json.load(sys.stdin)['value'])}))\n").unwrap();
    fs::write(target.join("README.md"), "original target").unwrap();
    let component = |source: &Path,
                     id: &str,
                     language,
                     entrypoint: &str,
                     seed: &str,
                     image_env: &str,
                     input,
                     expected_output| {
        let graph = analyze_repository(source).unwrap();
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
            entrypoint: entrypoint.into(),
            runtime_image_id: std::env::var(image_env).unwrap(),
            contract_cases: vec![PolyglotContractCase {
                input,
                expected_output,
            }],
        }
    };
    let options = PolyglotOptions {
        components: vec![
            component(
                &go,
                "go-module",
                SourceLanguage::Go,
                "go.mod",
                "main",
                "COMPOSER_GO_IMAGE_ID",
                json!({"value":4}),
                json!({"value":8}),
            ),
            component(
                &py,
                "python-increment",
                SourceLanguage::Python,
                "main.py",
                "increment",
                "COMPOSER_PYTHON_IMAGE_ID",
                json!({"value":8}),
                json!({"value":9}),
            ),
        ],
        pipeline_cases: vec![PolyglotPipelineCase {
            input: json!({"value":4}),
            expected_output: json!({"value":9}),
        }],
        target_root: target.clone(),
        output_root: root.join("published"),
        license_reviewed: true,
    };
    let result = compose_verified_polyglot(&options).unwrap();
    assert_eq!(result.pipeline_cases_passed, 1);
    assert_eq!(result.components.len(), 2);
    assert_eq!(
        fs::read_to_string(target.join("README.md")).unwrap(),
        "original target"
    );
    assert!(result.evidence_path.is_file());
    println!(
        "Go module local import and Python pipeline verified; evidence: {}",
        result.evidence_path.display()
    );
}
