//! Native bounded construction entry point. An architecture plan is advisory;
//! only the generated relational bundle is verified by its independent oracle.
use crate::{
    CompositionModel, RelationalBuildContract, draft_inferred_relational, infer_architecture,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Component, Path},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn construct_verified_relational(
    provider: &dyn CompositionModel,
    requirement: &str,
    acceptance: &Value,
    destination: &Path,
) -> Result<Value, String> {
    construct_relational_with_tuning(provider, requirement, acceptance, destination, None)
}
/// Opt-in independently measured tuning of a newly constructed relational app.
pub fn construct_verified_tuned_relational(
    provider: &dyn CompositionModel,
    requirement: &str,
    acceptance: &Value,
    destination: &Path,
    pairs: usize,
) -> Result<Value, String> {
    if !(3..=7).contains(&pairs) {
        return Err("pairs must be 3-7".into());
    }
    construct_relational_with_tuning(provider, requirement, acceptance, destination, Some(pairs))
}
fn construct_relational_with_tuning(
    provider: &dyn CompositionModel,
    requirement: &str,
    acceptance: &Value,
    destination: &Path,
    pairs: Option<usize>,
) -> Result<Value, String> {
    construct_native(
        provider,
        requirement,
        acceptance,
        destination,
        "relational",
        "relational-model.json",
        |stage, _architecture| {
            let inferred = draft_inferred_relational(provider, requirement)?;
            let contract = RelationalBuildContract {
                model: inferred.model,
                acceptance: acceptance.clone(),
            };
            let proof = crate::relational_publication::stage_relational(stage, &contract, pairs)?;
            Ok((
                serde_json::to_value(&contract.model).map_err(|e| e.to_string())?,
                proof,
            ))
        },
    )
}

pub fn construct_verified_fullstack(
    provider: &dyn CompositionModel,
    requirement: &str,
    initial: &Value,
    acceptance: &Value,
    destination: &Path,
) -> Result<Value, String> {
    construct_native(
        provider,
        requirement,
        acceptance,
        destination,
        "scalar",
        "scalar-model.json",
        |stage, _architecture| {
            let inferred = crate::draft_inferred_fullstack(provider, requirement, initial)?;
            let proof = super::fullstack_publication::stage_verified_fullstack(
                stage,
                &inferred.draft,
                acceptance,
            )?;
            Ok((
                json!({"specification":inferred.specification,"initial":initial}),
                proof,
            ))
        },
    )
}

pub fn construct_verified_upstream(
    provider: &dyn CompositionModel,
    request: &crate::ReviewedConstruction,
    acceptance: &Value,
    destination: &Path,
) -> Result<Value, String> {
    if !request.license_reviewed {
        return Err("reviewed inventory required".into());
    }
    construct_native(
        provider,
        &request.requirement,
        acceptance,
        destination,
        "reviewed-upstream",
        "upstream-model.json",
        |stage, _architecture| {
            let proof = crate::reviewed_construction::stage_reviewed_construction(
                provider, request, acceptance, stage,
            )?;
            Ok((
                json!({"package":request.package,"outputs":request.outputs}),
                proof,
            ))
        },
    )
}

/// Atomically publish a directory without replacing an existing destination.
/// Linux must use RENAME_NOREPLACE; a check followed by ordinary rename is
/// racy and can replace an empty directory. Unsupported filesystems fail closed.
#[cfg(target_os = "linux")]
fn publish_no_replace(stage: &Path, target: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let stage = CString::new(stage.as_os_str().as_bytes())?;
    let target = CString::new(target.as_os_str().as_bytes())?;
    // SAFETY: both paths are owned, NUL-terminated C strings, live until the
    // synchronous call returns. No Rust memory is mutated by the syscall.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            stage.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn publish_no_replace(stage: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    // std::fs::rename may replace an existing empty directory on Windows.
    // Use MoveFileExW without REPLACE_EXISTING or COPY_ALLOWED: the kernel
    // atomically refuses an existing destination and cross-volume moves.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let wide = |p: &Path| -> std::io::Result<Vec<u16>> {
        let mut v: Vec<u16> = p.as_os_str().encode_wide().collect();
        if v.contains(&0) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "NUL in publication path",
            ));
        }
        v.push(0);
        Ok(v)
    };
    let source = wide(stage)?;
    let destination = wide(target)?;
    // SAFETY: both UTF-16 buffers are NUL-terminated and live until return.
    let result = unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) };
    if result == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn publish_no_replace(_stage: &Path, _target: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "atomic no-replace publication unsupported",
    ))
}

pub(crate) fn construct_native(
    provider: &dyn CompositionModel,
    requirement: &str,
    acceptance: &Value,
    destination: &Path,
    kind: &str,
    model_file: &str,
    build: impl FnOnce(&Path, &mut composer_core::ArchitecturePlan) -> Result<(Value, Value), String>,
) -> Result<Value, String> {
    if !cfg!(any(windows, target_os = "linux")) {
        return Err("atomic no-replacement directory publication requires Windows or Linux".into());
    }
    if !destination.is_absolute()
        || !matches!(
            destination.components().next_back(),
            Some(Component::Normal(_))
        )
    {
        return Err("absolute new destination required".into());
    }
    let parent = destination
        .parent()
        .ok_or("missing destination parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let target = parent.join(destination.file_name().ok_or("missing destination name")?);
    if fs::symlink_metadata(&target).is_ok() {
        return Err("destination already exists".into());
    }
    let acceptance_bytes = serde_json::to_vec(acceptance).map_err(|e| e.to_string())?;
    if acceptance_bytes.len() > 1024 * 1024 || !acceptance.is_object() {
        return Err("invalid independent acceptance contract".into());
    }
    let mut architecture = crate::construction_timing::measure("architecture_inference", || {
        infer_architecture(provider, requirement)
    })?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let stage = parent.join(format!(
        ".composer-construction-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = (|| {
        let (model, proof) = build(&stage, &mut architecture)?;
        architecture.validate().map_err(|e| e.to_string())?;
        let plan_bytes = serde_json::to_vec_pretty(&architecture).map_err(|e| e.to_string())?;
        let model_bytes = serde_json::to_vec_pretty(&model).map_err(|e| e.to_string())?;
        let unresolved = architecture
            .decisions
            .iter()
            .map(|d| d.id.as_str())
            .collect::<Vec<_>>();
        let evidence = json!({
            "scope":"bounded application construction; native architecture plan remains advisory",
            "requirement_sha256":format!("{:x}",Sha256::digest(requirement.as_bytes())),
            "architecture_sha256":format!("{:x}",Sha256::digest(&plan_bytes)),
            "model_sha256":format!("{:x}",Sha256::digest(&model_bytes)),
            "independent_acceptance_sha256":format!("{:x}",Sha256::digest(&acceptance_bytes)),
            "runtime":proof,
            "architecture_decisions":architecture.decisions.len(),
            "architecture_decisions_verified":0,
            "unverified_architecture_decisions":unresolved,
            "whole_architecture_verified":false,
            "application_kind":kind,"application_bundle_verified":true,"relational_bundle_verified":kind=="relational",
            "published":true
        });
        fs::write(stage.join("architecture-plan.json"), plan_bytes).map_err(|e| e.to_string())?;
        fs::write(stage.join(model_file), model_bytes).map_err(|e| e.to_string())?;
        fs::write(
            stage.join("composer-construction-evidence.json"),
            serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        if fs::symlink_metadata(&target).is_ok() {
            return Err("destination appeared during construction".into());
        }
        crate::construction_timing::measure("atomic_publication", || {
            publish_no_replace(&stage, &target)
        })
        .map_err(|e| e.to_string())?;
        Ok(evidence)
    })();
    if stage.exists() {
        fs::remove_dir_all(&stage).map_err(|e| e.to_string())?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_atomic_publication_refuses_existing_destinations() {
        let root = std::env::temp_dir().join(format!(
            "composer-linux-publication-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let stage = root.join("stage");
        let target = root.join("target");
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("proof"), b"verified").unwrap();
        fs::create_dir(&target).unwrap();
        assert_eq!(
            publish_no_replace(&stage, &target).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert!(stage.join("proof").is_file());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        fs::remove_dir(&target).unwrap();
        std::os::unix::fs::symlink("missing", &target).unwrap();
        assert_eq!(
            publish_no_replace(&stage, &target).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert!(
            fs::symlink_metadata(&target)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        fs::remove_file(&target).unwrap();
        publish_no_replace(&stage, &target).unwrap();
        assert!(!stage.exists());
        assert_eq!(fs::read(target.join("proof")).unwrap(), b"verified");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn publication_never_replaces_existing_directory() {
        let root = std::env::temp_dir().join(format!(
            "composer-no-replace-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let source = root.join("source");
        let destination = root.join("destination");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&destination).unwrap();
        fs::write(source.join("payload"), b"verified").unwrap();
        assert!(publish_no_replace(&source, &destination).is_err());
        assert!(source.join("payload").is_file());
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
        fs::remove_dir(&destination).unwrap();
        publish_no_replace(&source, &destination).unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read(destination.join("payload")).unwrap(), b"verified");
        fs::remove_dir_all(root).unwrap();
    }
    struct Mock;
    impl CompositionModel for Mock {
        fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
            assert!(
                input.get("acceptance").is_none()
                    && input.get("expected_rows").is_none()
                    && (input.get("requirement").is_some()
                        || input.pointer("/input/requirement").is_some())
            );
            if system == crate::relational::RELATIONAL_SYSTEM {
                return Ok(json!({"tables":[{"name":"notes","columns":[{"name":"id","kind":"integer"},{"name":"label","kind":"text"}]}],"foreign_keys":[],"row_rules":[],"uncertainties":[]}).to_string());
            }
            Ok(json!({"capabilities":[{"id":"notes","description":"Manage notes","search_queries":["note storage"],"depends_on":[]}],"glue":"Persist note records"}).to_string())
        }
    }
    #[test]
    #[ignore = "requires Windows and local Python"]
    fn native_construction_gate_accepts_and_refuses() {
        let root = std::env::temp_dir().join(format!(
            "composer-native-construction-{}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let contract = crate::relational_publication::tests::fixture();
        let mut bad = contract.acceptance.clone();
        bad["cases"][1]["response"]["label"] = json!("wrong");
        let dest = root.join("result");
        {
            assert!(
                construct_verified_relational(&Mock, "Build a notes CRUD application", &bad, &dest)
                    .is_err()
            );
            assert!(!dest.exists());
            assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
            let proof = construct_verified_relational(
                &Mock,
                "Build a notes CRUD application",
                &contract.acceptance,
                &dest,
            )
            .unwrap();
            assert_eq!(proof["runtime"]["runtime"]["http_cases_passed"], 4);
            assert_eq!(proof["whole_architecture_verified"], false);
            assert_eq!(proof["architecture_decisions_verified"], 0);
            assert!(dest.join("architecture-plan.json").is_file());
            assert!(dest.join("relational-application/server.py").is_file());
            assert!(
                construct_verified_relational(
                    &Mock,
                    "Build a notes CRUD application",
                    &contract.acceptance,
                    &dest
                )
                .is_err()
            );
        };
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod scalar_tests {
    use super::*;
    struct ScalarModel;
    impl CompositionModel for ScalarModel {
        fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
            assert!(!input.to_string().contains("expected_state"));
            if system.starts_with("Infer 2-8 scalar-state operations") {
                return Ok(json!({"operations":[
                    {"name":"add_units","arguments":[{"name":"amount","ty":"integer"}],"result_type":"integer","updates":[{"field":"units","expression":"add(units,amount)"}],"return_expression":"add(units,amount)"},
                    {"name":"read_units","arguments":[],"result_type":"integer","updates":[],"return_expression":"units"}
                ]}).to_string());
            }
            Ok(json!({"capabilities":[{"id":"inventory","description":"Maintain unit count","search_queries":["integer counter"],"depends_on":[]}],"glue":"Persist count"}).to_string())
        }
    }
    #[test]
    #[ignore = "requires Windows and local Python"]
    fn native_scalar_construction_gate() {
        let root =
            std::env::temp_dir().join(format!("composer-native-scalar-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        {
            let initial = json!({"units":2});
            let oracle = json!({"cases":[
                {"path":"/api/read_units","request":{},"status":200,"response":{"units":2,"result":2}},
                {"path":"/api/add_units","request":{"amount":3},"status":200,"response":{"units":5,"result":5}},
                {"path":"/api/add_units","request":{"amount":true},"status":400,"response":{"error":"operation rejected"}}
            ],"restart_cases":[{"path":"/api/read_units","request":{},"status":200,"response":{"units":5,"result":5}}],"expected_state":{"units":5}});
            let req = "Build an inventory counter with integer units, add_units to increase it by amount, and read_units to read it.";
            let dest = root.join("result");
            let mut bad = oracle.clone();
            bad["expected_state"]["units"] = json!(999);
            assert!(
                construct_verified_fullstack(&ScalarModel, req, &initial, &bad, &dest).is_err()
            );
            assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
            let proof =
                construct_verified_fullstack(&ScalarModel, req, &initial, &oracle, &dest).unwrap();
            assert_eq!(proof["runtime"]["runtime"]["http_cases"], 4);
            assert_eq!(proof["whole_architecture_verified"], false);
            assert_eq!(proof["application_kind"], "scalar");
            assert!(dest.join("scalar-application/server.py").is_file());
            assert!(dest.join("architecture-plan.json").is_file());
            assert!(
                construct_verified_fullstack(&ScalarModel, req, &initial, &oracle, &dest).is_err()
            );
        };
        fs::remove_dir_all(root).unwrap();
    }
}
