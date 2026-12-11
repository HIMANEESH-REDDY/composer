//! Fixed OCI and private Kubernetes acceptance tooling.
use std::process::{Command, Stdio};
pub(crate) fn oci_script() -> Result<String, String> {
    let local = crate::local_deployment::deployment_script()?;
    let lib = local
        .split_once("\nif __name__==\"__main__\":")
        .ok_or("missing local deployment library boundary")?
        .0;
    let runtime = format!(
        "{lib}\nOPTIMIZED_ADAPTERS=False\n{}\n{}\n{}",
        include_str!("runtime_observability.py"),
        include_str!("production_gateway.py"),
        include_str!("container_runtime.py")
    );
    Ok(format!(
        "{lib}\nCONTAINER_RUNTIME={}\n{}\n{}\n{}\n{}",
        serde_json::to_string(&runtime).map_err(|e| e.to_string())?,
        include_str!("performance_profile.py"),
        include_str!("resource_plan.py"),
        include_str!("cloud_production.py"),
        include_str!("oci_deployment.py")
    ))
}
pub fn run_oci_deployment(args: &[String]) -> Result<(), String> {
    // Windows command lines are limited to 32K; use an owned temporary
    // directory for the fixed embedded runner rather than a giant -c string.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("composer-oci-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let result = (|| {
        let script = dir.join("runner.py");
        std::fs::write(&script, oci_script()?).map_err(|e| e.to_string())?;
        let status = Command::new("python")
            .args(["-I", "-B"])
            .arg(&script)
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("OCI operation failed: {status}"));
        }
        Ok(())
    })();
    std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::{fs, path::Path};
    pub(crate) fn exercise_package(root: &Path, bundle: &Path, oracle: &Value) {
        let dest = root.join("oci-package");
        let oracle_path = root.join("oci-oracle.json");
        fs::write(&oracle_path, serde_json::to_vec(oracle).unwrap()).unwrap();
        let script = root.join("oci-test-runner.py");
        fs::write(&script, oci_script().unwrap()).unwrap();
        let base = format!("python@sha256:{}", "a".repeat(64));
        let image = format!("registry.example.test/composer@sha256:{}", "b".repeat(64));
        let cmd = |action: &str, extra: &[&str]| {
            Command::new("python")
                .args(["-I", "-B"])
                .arg(&script)
                .args([action, "--package"])
                .arg(&dest)
                .arg("--oracle")
                .arg(&oracle_path)
                .args(extra)
                .output()
                .unwrap()
        };
        let parse = |out: std::process::Output| -> Value {
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            serde_json::from_slice(&out.stdout).unwrap()
        };
        let source = bundle.to_str().unwrap();
        assert!(
            !cmd("package", &["--bundle", source, "--base", "python:latest"])
                .status
                .success()
        );
        assert!(!dest.exists());
        let proof = parse(cmd(
            "package",
            &[
                "--bundle",
                source,
                "--base",
                &base,
                "--optimize",
                "--pairs",
                "3",
            ],
        ));
        let report = &proof["performance"];
        assert_eq!(report["gate"]["pairs"], 3);
        assert_eq!(report["gate"]["baseline_adapter_process_launches"], 6);
        assert_eq!(report["gate"]["candidate_adapter_process_launches"], 0);
        assert_eq!(report["baseline"].as_array().unwrap().len(), 3);
        assert_eq!(report["candidate"].as_array().unwrap().len(), 3);
        assert_eq!(proof["optimized_adapters"], report["gate"]["admitted"]);
        println!("PERFORMANCE_GATE {}", report["gate"]);
        println!("PROFILE_BOTTLENECKS {}", report["bottlenecks"]);
        assert_eq!(proof["image_verified"], false);
        assert_eq!(proof["service_count"], 2);
        assert!(!dest.join("oracle.json").exists());
        assert!(
            fs::read_to_string(dest.join("Dockerfile"))
                .unwrap()
                .contains("USER 10001:10001")
        );
        let args = [
            "--image",
            image.as_str(),
            "--namespace",
            "composer-test",
            "--secret",
            "reviewed-oracle",
        ];
        let plan = parse(cmd("cloud-plan", &args));
        assert_eq!(plan["cloud_verified"], false);
        assert_eq!(
            plan["job"]["spec"]["template"]["spec"]["automountServiceAccountToken"],
            false
        );
        assert_eq!(
            plan["job"]["spec"]["template"]["spec"]["containers"][0]["image"],
            image
        );
        assert_eq!(
            plan["job"]["spec"]["template"]["spec"]["volumes"][1]["secret"]["secretName"],
            "reviewed-oracle"
        );
        let runtime = fs::read_to_string(dest.join("runtime.py")).unwrap();
        // Exercise the exact packaged smoke logic on the host, substituting
        // only the image root path. This is not a Docker execution test.
        let runtime = runtime.replace(
            "root=Path(\"/app/bundle\")",
            &format!(
                "root=Path({})",
                serde_json::to_string(&dest.join("bundle")).unwrap()
            ),
        );
        let host_runtime = root.join("oci-host-runtime.py");
        fs::write(&host_runtime, runtime).unwrap();
        let result = parse(
            Command::new("python")
                .args(["-I", "-B"])
                .arg(&host_runtime)
                .args(["smoke", "--oracle-file"])
                .arg(&oracle_path)
                .output()
                .unwrap(),
        );
        assert_eq!(result["container_acceptance_verified"], true);
        assert_eq!(result["health"]["http_calls"], 4);
        assert_eq!(result["release"], proof["release"]);
        let production = parse(cmd(
            "production-plan",
            &[
                "--image",
                &image,
                "--namespace",
                "composer-test",
                "--secret",
                "reviewed-oracle",
                "--app",
                "counter",
                "--token-secret",
                "gateway-auth",
                "--storage-class",
                "standard",
                "--storage-gib",
                "2",
            ],
        ));
        assert_eq!(production["resources"][0]["kind"], "PersistentVolumeClaim");
        assert_eq!(
            production["resources"][0]["spec"]["resources"]["requests"]["storage"],
            "2Gi"
        );
        assert_eq!(production["resources"][1]["spec"]["egress"], json!([]));
        assert_eq!(
            production["resources"][2]["spec"]["strategy"]["type"],
            "Recreate"
        );
        assert_eq!(
            production["resources"][2]["spec"]["template"]["spec"]["volumes"][2]["secret"]["secretName"],
            "gateway-auth"
        );
        assert_eq!(production["service"]["spec"]["type"], "ClusterIP");
        assert!(
            !cmd(
                "production-plan",
                &[
                    "--image",
                    &image,
                    "--namespace",
                    "composer-test",
                    "--secret",
                    "reviewed-oracle",
                    "--app",
                    "counter",
                    "--token-secret",
                    "reviewed-oracle",
                    "--storage-class",
                    "standard"
                ]
            )
            .status
            .success()
        );
        let test_script = root.join("cloud-production-control.py");
        fs::write(
            &test_script,
            include_str!("../../../tests/test_cloud_production_control.py"),
        )
        .unwrap();
        let outcome = parse(
            Command::new("python")
                .args(["-I", "-B"])
                .arg(&test_script)
                .arg(&script)
                .arg(&dest)
                .arg(&oracle_path)
                .output()
                .unwrap(),
        );
        assert_eq!(outcome["host_gateway_http"], true);
        for key in [
            "real_process_recovery",
            "durable_mutation_fence",
            "correlated_service_spans",
            "anomaly_thresholds",
            "simulated_monitor",
        ] {
            assert_eq!(outcome[key], true, "{key}");
        }
        assert_eq!(outcome["simulated_endpoint_rollback"], true);
        assert_eq!(outcome["simulated_explicit_rollback"], true);
        let dockerfile = dest.join("Dockerfile");
        let original = fs::read(&dockerfile).unwrap();
        fs::write(&dockerfile, b"FROM unreviewed:latest").unwrap();
        assert!(!cmd("cloud-plan", &args).status.success());
        fs::write(&dockerfile, original).unwrap();
        fs::write(dest.join("extra.py"), b"pass").unwrap();
        assert!(!cmd("cloud-plan", &args).status.success());
        fs::remove_file(dest.join("extra.py")).unwrap();
        let mut wrong = oracle.clone();
        wrong["cases"][0]["response"]["result"] = json!(999);
        fs::write(&oracle_path, serde_json::to_vec(&wrong).unwrap()).unwrap();
        assert!(!cmd("cloud-plan", &args).status.success());
    }
}
