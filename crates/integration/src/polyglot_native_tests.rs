use super::*;
use composer_intelligence::{CapsuleOptions, create_feature_capsule};
use serde_json::json;

#[test]
#[ignore = "requires immutable local GCC and Python Docker images"]
fn live_native_python_pipeline() {
    let root = std::env::temp_dir().join(format!("composer-native-{}", Uuid::new_v4()));
    let target = root.join("target");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("README.md"), "original").unwrap();
    let fixture = |id: &str,
                   language,
                   entry: &str,
                   source: &str,
                   extra: Option<(&str, &str)>,
                   image: &str,
                   input,
                   expected_output| {
        let src = root.join(format!("{id}-src"));
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
        fs::write(src.join(entry), source).unwrap();
        if let Some((name, contents)) = extra {
            fs::write(src.join(name), contents).unwrap();
        }
        let graph = analyze_repository(&src).unwrap();
        let seed = graph
            .symbols
            .iter()
            .find(|s| s.name == "main" || s.name == "increment")
            .unwrap();
        let capsule = root.join(id);
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: id.into(),
                description: "native JSON fixture".into(),
                seed_symbol_ids: vec![seed.id.clone()],
                output_dir: capsule.clone(),
            },
        )
        .unwrap();
        PolyglotComponent {
            capsule_root: capsule,
            language,
            entrypoint: entry.into(),
            runtime_image_id: std::env::var(image).unwrap(),
            contract_cases: vec![PolyglotContractCase {
                input,
                expected_output,
            }],
        }
    };
    let c = fixture(
        "native-c",
        SourceLanguage::C,
        "main.c",
        r#"#include <stdio.h>
#include "helper.h"
int main(void) { int v; if (scanf("{\"value\":%d}", &v)!=1) return 1; printf("{\"value\":%d}", twice(v)); return 0; }
"#,
        Some((
            "helper.h",
            "static inline int twice(int x) { return x*2; }\n",
        )),
        "COMPOSER_GCC_IMAGE_ID",
        json!({"value":4}),
        json!({"value":8}),
    );
    let cpp = fixture(
        "native-cpp",
        SourceLanguage::Cpp,
        "main.cpp",
        r#"#include <cstdio>
int main() { int v; if (std::scanf("{\"value\":%d}", &v)!=1) return 1; std::printf("{\"value\":%d}", v+3); return 0; }
"#,
        None,
        "COMPOSER_GCC_IMAGE_ID",
        json!({"value":8}),
        json!({"value":11}),
    );
    let py = fixture(
        "python-inc",
        SourceLanguage::Python,
        "main.py",
        "import json,sys\ndef increment(v):\n    return v+1\nprint(json.dumps({'value':increment(json.load(sys.stdin)['value'])}))\n",
        None,
        "COMPOSER_PYTHON_IMAGE_ID",
        json!({"value":11}),
        json!({"value":12}),
    );
    let options = PolyglotOptions {
        components: vec![c, cpp, py],
        pipeline_cases: vec![PolyglotPipelineCase {
            input: json!({"value":4}),
            expected_output: json!({"value":12}),
        }],
        target_root: target.clone(),
        output_root: root.join("published"),
        license_reviewed: true,
    };
    let result = compose_verified_polyglot(&options).unwrap();
    assert_eq!(result.pipeline_cases_passed, 1);
    assert_eq!(result.components.len(), 3);
    assert_eq!(
        fs::read_to_string(target.join("README.md")).unwrap(),
        "original"
    );
    assert!(result.evidence_path.is_file());
    println!(
        "C, C++ and Python pipeline verified: {}",
        result.evidence_path.display()
    );
}
