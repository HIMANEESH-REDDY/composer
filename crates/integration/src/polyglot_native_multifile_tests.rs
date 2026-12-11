use super::*;
use composer_intelligence::{CapsuleOptions, create_feature_capsule};
use serde_json::json;

#[test]
fn native_manifest_rejects_unreviewable_arguments() {
    assert_eq!(
        native_manifest_units("main.c\nlib/helper.c\nlib:m\n", SourceLanguage::C).unwrap(),
        vec!["main.c", "lib/helper.c"]
    );
    for bad in [
        "../main.c\n",
        "-flag.c\n",
        "a/../b.c\n",
        "main.c\n@flags\n",
        "main.c\nlib:curl\n",
        "main.c\nMAIN.c\n",
        "main.cpp\n",
        "main.c\r\n",
        "lib:m\n",
        "main.c\nlib:m\nlib:m\n",
    ] {
        assert!(
            native_manifest_units(bad, SourceLanguage::C).is_err(),
            "{bad:?}"
        );
    }
    assert!(native_manifest_units("main.cpp\nhelper.cc\n", SourceLanguage::Cpp).is_ok());
}

#[test]
#[ignore = "requires exact local GCC and Python Docker images"]
fn live_native_multifile_pipeline() {
    let root = std::env::temp_dir().join(format!("composer-native-multi-{}", Uuid::new_v4()));
    let target = root.join("target");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("README.md"), "original").unwrap();
    let fixture = |id: &str,
                   language,
                   entry: &str,
                   files: &[(&str, &str)],
                   seeds: &[&str],
                   image: &str,
                   input,
                   expected_output| {
        let src = root.join(format!("{id}-src"));
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
        for (name, contents) in files {
            fs::write(src.join(name), contents).unwrap();
        }
        let graph = analyze_repository(&src).unwrap();
        let seed_symbol_ids = seeds
            .iter()
            .map(|name| {
                graph
                    .symbols
                    .iter()
                    .find(|s| s.name == *name)
                    .unwrap()
                    .id
                    .clone()
            })
            .collect();
        let capsule = root.join(id);
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: id.into(),
                description: "native multi-unit fixture".into(),
                seed_symbol_ids,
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
        "composer-native.txt",
        &[
            ("composer-native.txt", "main.c\nhelper.c\nlib:m\n"),
            (
                "main.c",
                r#"#include <stdio.h>
#include "helper.h"
int main(void) { double v; if (scanf("{\"value\":%lf}", &v)!=1) return 1; printf("{\"value\":%.0f}", root_value(v)); return 0; }
"#,
            ),
            ("helper.h", "double root_value(double v);\n"),
            (
                "helper.c",
                "#include <math.h>\n#include \"helper.h\"\ndouble root_value(double v) { return sqrt(v); }\n",
            ),
        ],
        &["main", "root_value"],
        "COMPOSER_GCC_IMAGE_ID",
        json!({"value":81}),
        json!({"value":9}),
    );
    let cpp = fixture(
        "native-cpp",
        SourceLanguage::Cpp,
        "composer-native.txt",
        &[
            ("composer-native.txt", "main.cpp\nhelper.cpp\n"),
            (
                "main.cpp",
                r#"#include <cstdio>
#include "helper.hpp"
int main() { int v; if (std::scanf("{\"value\":%d}", &v)!=1) return 1; std::printf("{\"value\":%d}", increment(v)); return 0; }
"#,
            ),
            ("helper.hpp", "int increment(int v);\n"),
            (
                "helper.cpp",
                "#include \"helper.hpp\"\nint increment(int v) { return v+3; }\n",
            ),
        ],
        &["main", "increment"],
        "COMPOSER_GCC_IMAGE_ID",
        json!({"value":9}),
        json!({"value":12}),
    );
    let py = fixture(
        "python-inc",
        SourceLanguage::Python,
        "main.py",
        &[(
            "main.py",
            "import json,sys\ndef increment(v):\n    return v+1\nprint(json.dumps({'value':increment(json.load(sys.stdin)['value'])}))\n",
        )],
        &["increment"],
        "COMPOSER_PYTHON_IMAGE_ID",
        json!({"value":12}),
        json!({"value":13}),
    );
    let options = PolyglotOptions {
        components: vec![c, cpp, py],
        pipeline_cases: vec![PolyglotPipelineCase {
            input: json!({"value":81}),
            expected_output: json!({"value":13}),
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
        "multi-file native and Python pipeline verified: {}",
        result.evidence_path.display()
    );
}

#[test]
#[ignore = "requires exact local GCC and Python Docker images"]
fn live_native_auto_with_generated_json_adapter() {
    let root = std::env::temp_dir().join(format!("composer-native-auto-{}", Uuid::new_v4()));
    let target = root.join("target");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("README.md"), "original").unwrap();
    let fixture = |id: &str,
                   language,
                   entry: &str,
                   files: &[(&str, &str)],
                   seeds: &[&str],
                   image: &str,
                   input,
                   expected_output| {
        let src = root.join(format!("{id}-src"));
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("LICENSE-MIT"), "MIT License\n").unwrap();
        for (name, contents) in files {
            fs::write(src.join(name), contents).unwrap();
        }
        let graph = analyze_repository(&src).unwrap();
        let seed_symbol_ids = seeds
            .iter()
            .map(|name| {
                graph
                    .symbols
                    .iter()
                    .find(|s| s.name == *name)
                    .unwrap()
                    .id
                    .clone()
            })
            .collect();
        let capsule = root.join(id);
        create_feature_capsule(
            &graph,
            &CapsuleOptions {
                capability_id: id.into(),
                description: "native multi-unit fixture".into(),
                seed_symbol_ids,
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
        "composer-native-auto",
        &[
            (
                "main.c",
                r#"#include <stdio.h>
#include "helper.h"
int main(void) { double v; if (scanf("{\"value\":%lf}", &v)!=1) return 1; printf("{\"value\":%.0f}", root_value(v)); return 0; }
"#,
            ),
            ("helper.h", "double root_value(double v);\n"),
            (
                "helper.c",
                "#include <math.h>\n#include \"helper.h\"\ndouble root_value(double v) { return sqrt(v); }\n",
            ),
        ],
        &["main", "root_value"],
        "COMPOSER_GCC_IMAGE_ID",
        json!({"value":81}),
        json!({"value":9}),
    );
    let cpp = fixture(
        "native-cpp",
        SourceLanguage::Cpp,
        "composer-native-auto",
        &[
            (
                "main.cpp",
                r#"#include <cstdio>
#include "helper.hpp"
int main() { int v; if (std::scanf("{\"value\":%d}", &v)!=1) return 1; std::printf("{\"value\":%d}", increment(v)); return 0; }
"#,
            ),
            ("helper.hpp", "int increment(int v);\n"),
            (
                "helper.cpp",
                "#include \"helper.hpp\"\nint increment(int v) { return v+3; }\n",
            ),
        ],
        &["main", "increment"],
        "COMPOSER_GCC_IMAGE_ID",
        json!({"value":9}),
        json!({"value":12}),
    );
    let py = fixture(
        "python-inc",
        SourceLanguage::Python,
        "main.py",
        &[(
            "main.py",
            "import json,sys\ndef increment(v):\n    return v+1\nprint(json.dumps({'value':increment(json.load(sys.stdin)['value'])}))\n",
        )],
        &["increment"],
        "COMPOSER_PYTHON_IMAGE_ID",
        json!({"value":12}),
        json!({"value":13}),
    );
    let adapter = crate::compile_json_adapter(&[crate::JsonAdapterField {
        source: "amount".into(),
        target: "value".into(),
        kind: crate::ApiScalar::Integer,
    }])
    .unwrap();
    let generated = fixture(
        "generated-adapter",
        SourceLanguage::Python,
        "main.py",
        &[("main.py", &adapter)],
        &["main"],
        "COMPOSER_PYTHON_IMAGE_ID",
        json!({"amount":81}),
        json!({"value":81}),
    );
    let options = PolyglotOptions {
        components: vec![generated, c, cpp, py],
        pipeline_cases: vec![PolyglotPipelineCase {
            input: json!({"amount":81}),
            expected_output: json!({"value":13}),
        }],
        target_root: target.clone(),
        output_root: root.join("published"),
        license_reviewed: true,
    };
    let result = compose_verified_polyglot(&options).unwrap();
    assert_eq!(result.pipeline_cases_passed, 1);
    assert_eq!(result.components.len(), 4);
    assert_eq!(
        fs::read_to_string(target.join("README.md")).unwrap(),
        "original"
    );
    assert!(result.evidence_path.is_file());
    let mut rejected = options.clone();
    rejected.output_root = root.join("rejected");
    rejected.components[0].contract_cases[0].input = json!({"amount":true});
    assert!(compose_verified_polyglot(&rejected).is_err());
    assert!(!rejected.output_root.exists());
    println!(
        "automatic native compilation and generated adapter pipeline verified: {}",
        result.evidence_path.display()
    );
}
