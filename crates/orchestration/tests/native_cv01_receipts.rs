//! Opt-in first-party native CV01 receipt qualification. No discovered code
//! or production dispatch. Measurements describe frozen fixture files and
//! local image identity, not runtime attestation.
use composer_core::{
    CAPABILITY_CONTRACT_VERSION, CapabilityContract, CapabilityDependency, ContractField,
    ContractType as T, ContractValue as V, NetworkRequirement, RuntimeRequirements,
    StorageRequirement,
};
use composer_orchestration::{
    DurablePortableExecutionLedger, IsolatedWorkerAdapter, PortableAdapterFailure,
    PortableBindingError, PortableExecutionBinding, PortableImplementationIdentity,
    PortableScheduleError, PortableScheduler, PortableStage, PortableStageInput,
    PortableStageStatus, PortableWorkerAdapter, portable_case_sha256,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

#[path = "../../core/tests/fixtures/cv01/supervisor.rs"]
mod supervisor;

const SOURCE_REVISION: &str = "23095524c2dec45599c38d9110631ff863563e04";
const FLAGS: &[&str] = &[
    "--pull=never",
    "-i",
    "--network=none",
    "--ipc=none",
    "--read-only",
    "--cap-drop=ALL",
    "--security-opt=no-new-privileges",
    "--pids-limit=64",
    "--memory=512m",
    "--cpus=1",
    "--user",
    "65534:65534",
    "--ulimit",
    "nofile=256:256",
    "--log-driver=none",
];
const TIMEOUT: Duration = Duration::from_secs(20);

struct Worker {
    id: &'static str,
    image: &'static str,
    executable: &'static str,
    filename: &'static str,
    script: &'static [u8],
}
const PY: Worker = Worker {
    id: "python-transform",
    image: "sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7",
    executable: "python3",
    filename: "peer.py",
    script: include_bytes!("../../core/tests/fixtures/cv01/peer.py"),
};
const JS: Worker = Worker {
    id: "javascript-transform",
    image: "sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694",
    executable: "node",
    filename: "peer.cjs",
    script: include_bytes!("../../core/tests/fixtures/cv01/peer.cjs"),
};

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn field(name: &str, data_type: T) -> ContractField {
    ContractField {
        name: name.into(),
        description: "fixture field".into(),
        data_type,
        unit: None,
    }
}
fn contract(worker: &Worker, dependencies: Vec<CapabilityDependency>) -> CapabilityContract {
    let fields = vec![
        field("binary", T::Bytes),
        field(
            "integer",
            T::Integer {
                minimum: i64::MIN,
                maximum: i64::MAX,
            },
        ),
        field("text", T::Text),
    ];
    CapabilityContract {
        schema_version: CAPABILITY_CONTRACT_VERSION,
        capability_id: worker.id.into(),
        revision: 1,
        description: "native CV01 first-party transform fixture".into(),
        inputs: fields.clone(),
        outputs: fields,
        dependencies,
        runtime: RuntimeRequirements {
            network: NetworkRequirement::None,
            storage: StorageRequirement::None,
            minimum_memory_bytes: None,
            maximum_duration_ms: Some(20_000),
        },
    }
}
fn value(binary: Vec<u8>, integer: i64, text: &str) -> V {
    V::Record(
        [
            ("binary".into(), V::Bytes(binary)),
            ("integer".into(), V::Integer(integer)),
            ("text".into(), V::Text(text.into())),
        ]
        .into_iter()
        .collect(),
    )
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn scratch() -> Scratch {
    let root = std::env::temp_dir().join(format!(
        "composer-native-receipts-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    Scratch(root)
}
fn measured_case(
    worker: &Worker,
    path: &Path,
    input: &[u8],
    expected: &[u8],
    mode: &str,
    timeout: Duration,
) -> PortableImplementationIdentity {
    // Test-only staged artifact measurement, no JSON behavioral adapter.
    let meta = fs::symlink_metadata(path).unwrap();
    assert!(meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= 64 * 1024);
    let bytes = fs::read(path).unwrap();
    let image = supervisor::run(
        Command::new("docker").args(["image", "inspect", "--format", "{{.Id}}", worker.image]),
        &[],
        Duration::from_secs(10),
    )
    .unwrap();
    assert!(image.status.success());
    assert_eq!(
        String::from_utf8(image.stdout).unwrap().trim(),
        worker.image
    );
    let declaration = serde_json::to_vec(&serde_json::json!({
        "domain":"composer-native-cv01-first-party-fixture-v2",
        "lifecycle":"create-start-attach-remove-verify",
        "script":worker.filename,"script_sha256":hash(&bytes),
        "entrypoint":worker.executable,"mode":mode,"flags":FLAGS,
        "timeout_ms":timeout.as_millis() as u64,
        "reviewed_input_sha256":hash(input),"reviewed_output_sha256":hash(expected)
    }))
    .unwrap();
    PortableImplementationIdentity {
        repository_url: "https://github.com/KUNDURUHIMANEESHREDDY/composer".into(),
        commit_sha: SOURCE_REVISION.into(),
        implementation_sha256: hash(&declaration),
        runtime_sha256: worker.image.strip_prefix("sha256:").unwrap().into(),
        // Fixture has no additional staged dependencies. Image contents are
        // represented separately by its immutable ID, not a closure proof.
        dependencies_sha256: hash(b"composer-native-fixture-no-staged-dependencies-v1"),
    }
}
#[derive(Debug, PartialEq, Eq)]
enum FixtureFailure {
    Setup,
    Deadline,
    StdoutLimit,
    StderrLimit,
    WorkerExit,
    Cleanup,
    Io,
}

fn docker_control(args: &[&str]) -> Result<std::process::Output, FixtureFailure> {
    supervisor::run(
        Command::new("docker").args(args),
        &[],
        Duration::from_secs(10),
    )
    .map_err(|_| FixtureFailure::Io)
}

fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Only fixed test scripts in disposable trusted staging are allowed. The
/// container is created separately so start-time failure can be cleaned up
/// using the exact returned ID, not a running CLI process or a broad name.
fn run_fixture(
    worker: &Worker,
    path: &Path,
    input: &[u8],
    name: &str,
    mode: &str,
    timeout: Duration,
) -> Result<Vec<u8>, FixtureFailure> {
    if !matches!(
        (worker.filename, mode),
        ("peer.py" | "peer.cjs", "transform")
            | ("supervisor.py", "stall" | "stdout" | "stderr" | "reject")
    ) || fs::read(path).map_err(|_| FixtureFailure::Setup)? != worker.script
        || !name.starts_with("composer-native-receipt-")
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || timeout.is_zero()
        || timeout > TIMEOUT
    {
        return Err(FixtureFailure::Setup);
    }
    let mount = format!(
        "type=bind,source={},target=/fixture/{},readonly",
        path.display(),
        worker.filename
    );
    let mut create = Command::new("docker");
    create.arg("create").args(FLAGS).args([
        "--name",
        name,
        "--mount",
        &mount,
        "--entrypoint",
        worker.executable,
        worker.image,
        &format!("/fixture/{}", worker.filename),
        mode,
    ]);
    let created = supervisor::run(&mut create, &[], Duration::from_secs(10));
    let id = match created {
        Ok(output) if output.status.success() => String::from_utf8(output.stdout)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| valid_id(s)),
        _ => None,
    };
    let Some(id) = id else {
        // Creation can be ambiguous after a CLI timeout. A uniquely named
        // test container may have been created; attempt cleanup, but report
        // ambiguity rather than claim absence proves no late creation.
        let _ = docker_control(&["container", "rm", "-f", name]);
        return Err(FixtureFailure::Cleanup);
    };
    let result = match supervisor::run(
        Command::new("docker").args(["start", "-a", "-i", &id]),
        input,
        timeout,
    ) {
        Ok(output) if output.status.success() && output.stderr.is_empty() => Ok(output.stdout),
        Ok(_) => Err(FixtureFailure::WorkerExit),
        Err(supervisor::Failure::Deadline) => Err(FixtureFailure::Deadline),
        Err(supervisor::Failure::StdoutLimit) => Err(FixtureFailure::StdoutLimit),
        Err(supervisor::Failure::StderrLimit) => Err(FixtureFailure::StderrLimit),
        Err(_) => Err(FixtureFailure::Io),
    };
    // No automatic --rm race: the created ID remains ours to remove whether
    // start succeeded, failed, or the attached CLI had to be terminated.
    let removed = docker_control(&["container", "rm", "-f", &id])?;
    if !removed.status.success() {
        return Err(FixtureFailure::Cleanup);
    }
    let filter = format!("id={id}");
    let remaining = docker_control(&[
        "container",
        "ls",
        "-a",
        "--no-trunc",
        "--filter",
        &filter,
        "--format",
        "{{.ID}}",
    ])?;
    if !remaining.status.success() || !remaining.stdout.is_empty() {
        return Err(FixtureFailure::Cleanup);
    }
    result
}

fn generic_adapter(worker: &Worker, path: &Path, expected: &[u8]) -> IsolatedWorkerAdapter {
    IsolatedWorkerAdapter::new(
        "https://github.com/KUNDURUHIMANEESHREDDY/composer".into(),
        SOURCE_REVISION.into(),
        worker.image.into(),
        worker.executable.into(),
        worker.filename.into(),
        fs::read(path).unwrap(),
        vec!["transform".into()],
        expected,
    )
    .unwrap()
}
fn generic_measure(
    worker: &Worker,
    path: &Path,
    input: &[u8],
    expected: &[u8],
) -> PortableImplementationIdentity {
    generic_adapter(worker, path, expected)
        .measure(input)
        .unwrap()
}
#[test]
#[ignore = "requires exact cached Python and Node images; first-party fixture only"]
fn live_native_cv01_measured_durable_pipeline() {
    let scratch = scratch();
    let root = &scratch.0;
    let ledger_dir = root.join("ledger");
    fs::create_dir(&ledger_dir).unwrap();
    let ledger = DurablePortableExecutionLedger::open(&ledger_dir).unwrap();
    let py = contract(&PY, vec![]);
    let js = contract(
        &JS,
        vec![CapabilityDependency {
            capability_id: py.capability_id.clone(),
            revision: py.revision,
        }],
    );
    composer_core::validate_capability_contracts(&[py.clone(), js.clone()]).unwrap();
    let first = value(
        vec![0, 255, 128],
        9_007_199_254_740_993,
        "caf\u{e9}\u{1f600}\0",
    );
    let middle = value(
        vec![128, 255, 0],
        9_007_199_254_740_994,
        "caf\u{e9}\u{1f600}\0:py",
    );
    let last = value(
        vec![0, 255, 128],
        9_007_199_254_740_995,
        "caf\u{e9}\u{1f600}\0:py:js",
    );
    let mut input = py.encode_input_frame(&first).unwrap();
    let edge = composer_core::CapabilityEdge {
        producer: CapabilityDependency {
            capability_id: py.capability_id.clone(),
            revision: py.revision,
        },
        consumer: CapabilityDependency {
            capability_id: js.capability_id.clone(),
            revision: js.revision,
        },
        fields: py
            .outputs
            .iter()
            .map(|field| composer_core::CapabilityFieldMapping {
                source: field.name.clone(),
                target: field.name.clone(),
            })
            .collect(),
    };
    let mut scheduler = PortableScheduler::new(
        vec![
            PortableStage {
                contract: py.clone(),
                input: PortableStageInput::Root(input.clone()),
            },
            PortableStage {
                contract: js.clone(),
                input: PortableStageInput::Edge(edge),
            },
        ],
        &ledger_dir,
    )
    .unwrap();
    assert_eq!(scheduler.ready(), vec![py.capability_id.clone()]);
    assert_eq!(
        scheduler.ready_input(&js.capability_id),
        Err(PortableScheduleError::State)
    );
    let start = Instant::now();
    for (index, (worker, c, expected)) in [(&PY, &py, &middle), (&JS, &js, &last)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(scheduler.ready(), vec![c.capability_id.clone()]);
        assert_eq!(scheduler.ready_input(&c.capability_id).unwrap(), input);
        let path = root.join(worker.filename);
        fs::write(&path, worker.script).unwrap();
        let expected_frame = c.encode_output_frame(expected).unwrap();
        let id = hash(format!("{}-{}", root.display(), index).as_bytes());
        let prepare = || {
            PortableExecutionBinding::prepare(
                id.clone(),
                c,
                generic_measure(worker, &path, &input, &expected_frame),
                hash(b"synthetic-first-party-native-fixture-approval-only"),
                &input,
            )
            .unwrap()
        };
        let binding = prepare();
        let approved = binding.binding_sha256().unwrap(); // synthetic fixture approval
        assert_eq!(
            ledger.register_approved(binding.clone(), c, &input, &"0".repeat(64)),
            Err(PortableBindingError::Approval)
        );
        // Changed actual script bytes and changed independent expectations both
        // invalidate the original approval. Neither candidate is executed.
        fs::write(&path, b"changed fixture").unwrap();
        let changed = prepare();
        assert_ne!(
            binding.implementation.implementation_sha256,
            changed.implementation.implementation_sha256
        );
        assert_eq!(
            ledger.register_approved(changed, c, &input, &approved),
            Err(PortableBindingError::Approval)
        );
        fs::write(&path, worker.script).unwrap();
        let changed = PortableExecutionBinding::prepare(
            id.clone(),
            c,
            generic_measure(worker, &path, &input, &input),
            binding.authorization_packet_sha256.clone(),
            &input,
        )
        .unwrap();
        assert_eq!(
            ledger.register_approved(changed, c, &input, &approved),
            Err(PortableBindingError::Approval)
        );
        assert_eq!(prepare(), binding);
        let case = portable_case_sha256(&binding, &expected_frame).unwrap();
        let mut adapter = generic_adapter(worker, &path, &expected_frame);
        let receipt = scheduler
            .drive_isolated_case(
                &c.capability_id,
                binding.clone(),
                &approved,
                &expected_frame,
                &case,
                &mut adapter,
            )
            .unwrap();
        let actual = scheduler.admitted_frame(&c.capability_id).unwrap().to_vec();
        assert_eq!(c.decode_output_frame(&actual).unwrap(), *expected);
        assert_eq!(actual, expected_frame);
        assert_eq!(receipt.output_sha256, hash(&actual));
        assert_eq!(
            scheduler.status(&c.capability_id),
            Ok(PortableStageStatus::Admitted)
        );
        let reopened = DurablePortableExecutionLedger::open(&ledger_dir).unwrap();
        // Consumed requests are refused before evidence comparison.
        assert_eq!(
            reopened.accept_once(&receipt, c, &input, &actual, b"replay"),
            Err(PortableBindingError::Replay)
        );
        assert!(
            scheduler
                .drive_isolated_case(
                    &c.capability_id,
                    binding.clone(),
                    &approved,
                    &expected_frame,
                    &case,
                    &mut adapter
                )
                .is_err()
        );
        println!(
            "{} native output sha256 {} admitted once",
            worker.id, receipt.output_sha256
        );
        // The next iteration checks the scheduler's mapped input equals
        // the admitted bytes exactly for this identity mapping.
        input = actual;
    }
    assert_eq!(js.decode_output_frame(&input).unwrap(), last);
    assert!(scheduler.ready().is_empty());
    println!(
        "two measured native CV01 worker receipts and downstream handoff passed in {:?}",
        start.elapsed()
    );
}

const CONTROL: Worker = Worker {
    id: "python-failure-control",
    image: PY.image,
    executable: PY.executable,
    filename: "supervisor.py",
    script: include_bytes!("../../core/tests/fixtures/cv01/supervisor.py"),
};
struct FailureAdapter<'a> {
    path: &'a Path,
    expected: &'a [u8],
    mode: &'a str,
    name: &'a str,
    timeout: Duration,
    observed: Option<FixtureFailure>,
}
impl PortableWorkerAdapter for FailureAdapter<'_> {
    fn measure(
        &mut self,
        input: &[u8],
    ) -> Result<PortableImplementationIdentity, PortableAdapterFailure> {
        Ok(measured_case(
            &CONTROL,
            self.path,
            input,
            self.expected,
            self.mode,
            self.timeout,
        ))
    }
    fn execute(&mut self, input: &[u8]) -> Result<Vec<u8>, PortableAdapterFailure> {
        match run_fixture(
            &CONTROL,
            self.path,
            input,
            self.name,
            self.mode,
            self.timeout,
        ) {
            Ok(bytes) => Ok(bytes),
            Err(e) => {
                let category = match e {
                    FixtureFailure::Deadline
                    | FixtureFailure::StdoutLimit
                    | FixtureFailure::StderrLimit => PortableAdapterFailure::Resource,
                    _ => PortableAdapterFailure::Execution,
                };
                self.observed = Some(e);
                Err(category)
            }
        }
    }
}

#[test]
#[ignore = "requires cached Python Docker image; fixed first-party failure controls only"]
fn live_native_fixture_failures_block_downstream_and_cleanup() {
    use composer_orchestration::PortableDriveError;
    for (index, (mode, timeout, expected_failure)) in [
        ("stall", Duration::from_secs(3), FixtureFailure::Deadline),
        ("stdout", TIMEOUT, FixtureFailure::StdoutLimit),
        ("stderr", TIMEOUT, FixtureFailure::StderrLimit),
        ("reject", TIMEOUT, FixtureFailure::WorkerExit),
    ]
    .into_iter()
    .enumerate()
    {
        let scratch = scratch();
        let root = &scratch.0;
        let ledger = root.join("ledger");
        fs::create_dir(&ledger).unwrap();
        let path = root.join(CONTROL.filename);
        fs::write(&path, CONTROL.script).unwrap();
        let c = contract(&CONTROL, vec![]);
        let downstream = contract(
            &JS,
            vec![CapabilityDependency {
                capability_id: c.capability_id.clone(),
                revision: c.revision,
            }],
        );
        let initial = value(vec![1, 2], 9, "fixture");
        let input = c.encode_input_frame(&initial).unwrap();
        let expected = c.encode_output_frame(&initial).unwrap();
        let mut scheduler = PortableScheduler::new(
            vec![
                PortableStage {
                    contract: c.clone(),
                    input: PortableStageInput::Root(input.clone()),
                },
                PortableStage {
                    contract: downstream.clone(),
                    input: PortableStageInput::Root(input.clone()),
                },
            ],
            &ledger,
        )
        .unwrap();
        let id = hash(format!("{}-{index}", root.display()).as_bytes());
        let name = format!("composer-native-receipt-{}-{index}", &id[..20]);
        let mut adapter = FailureAdapter {
            path: &path,
            expected: &expected,
            mode,
            name: &name,
            timeout,
            observed: None,
        };
        let binding = PortableExecutionBinding::prepare(
            id,
            &c,
            adapter.measure(&input).unwrap(),
            hash(b"synthetic fixture failure control"),
            &input,
        )
        .unwrap();
        let approved = binding.binding_sha256().unwrap();
        let case = portable_case_sha256(&binding, &expected).unwrap();
        let start = Instant::now();
        let result = scheduler.drive_approved_case(
            &c.capability_id,
            binding,
            &approved,
            &expected,
            &case,
            &mut adapter,
        );
        let category = if mode == "reject" {
            PortableAdapterFailure::Execution
        } else {
            PortableAdapterFailure::Resource
        };
        assert_eq!(result, Err(PortableDriveError::Adapter(category)));
        assert_eq!(adapter.observed, Some(expected_failure));
        assert_eq!(
            scheduler.status(&c.capability_id),
            Ok(PortableStageStatus::Failed)
        );
        assert_eq!(
            scheduler.status(&downstream.capability_id),
            Ok(PortableStageStatus::Blocked)
        );
        assert!(scheduler.admitted_frame(&c.capability_id).is_err());
        println!(
            "{mode}: failure returned, container removal verified, downstream blocked; {:?}",
            start.elapsed()
        );
    }
}

#[test]
#[ignore = "requires cached Python Docker image; fixed first-party failure controls only"]
fn live_generic_adapter_failures_block_downstream_and_cleanup() {
    use composer_orchestration::PortableDriveError;
    for (index, (mode, timeout, _expected_failure)) in [
        ("stall", Duration::from_secs(3), FixtureFailure::Deadline),
        ("stdout", TIMEOUT, FixtureFailure::StdoutLimit),
        ("stderr", TIMEOUT, FixtureFailure::StderrLimit),
        ("reject", TIMEOUT, FixtureFailure::WorkerExit),
    ]
    .into_iter()
    .enumerate()
    {
        let scratch = scratch();
        let root = &scratch.0;
        let ledger = root.join("ledger");
        fs::create_dir(&ledger).unwrap();
        let path = root.join(CONTROL.filename);
        fs::write(&path, CONTROL.script).unwrap();
        let c = contract(&CONTROL, vec![]);
        let downstream = contract(
            &JS,
            vec![CapabilityDependency {
                capability_id: c.capability_id.clone(),
                revision: c.revision,
            }],
        );
        let initial = value(vec![1, 2], 9, "fixture");
        let input = c.encode_input_frame(&initial).unwrap();
        let expected = c.encode_output_frame(&initial).unwrap();
        let mut scheduler = PortableScheduler::new(
            vec![
                PortableStage {
                    contract: c.clone(),
                    input: PortableStageInput::Root(input.clone()),
                },
                PortableStage {
                    contract: downstream.clone(),
                    input: PortableStageInput::Root(input.clone()),
                },
            ],
            &ledger,
        )
        .unwrap();
        let id = hash(format!("{}-{index}", root.display()).as_bytes());
        let mut adapter = IsolatedWorkerAdapter::new(
            "https://github.com/KUNDURUHIMANEESHREDDY/composer".into(),
            SOURCE_REVISION.into(),
            CONTROL.image.into(),
            CONTROL.executable.into(),
            CONTROL.filename.into(),
            fs::read(&path).unwrap(),
            vec![mode.into()],
            &expected,
        )
        .unwrap()
        .with_timeout(timeout)
        .unwrap();
        let binding = PortableExecutionBinding::prepare(
            id,
            &c,
            adapter.measure(&input).unwrap(),
            hash(b"synthetic fixture failure control"),
            &input,
        )
        .unwrap();
        let approved = binding.binding_sha256().unwrap();
        let case = portable_case_sha256(&binding, &expected).unwrap();
        let start = Instant::now();
        let result = scheduler.drive_isolated_case(
            &c.capability_id,
            binding,
            &approved,
            &expected,
            &case,
            &mut adapter,
        );
        let category = if mode == "reject" {
            PortableAdapterFailure::Execution
        } else {
            PortableAdapterFailure::Resource
        };
        assert_eq!(result, Err(PortableDriveError::Adapter(category)));
        assert_eq!(
            scheduler.status(&c.capability_id),
            Ok(PortableStageStatus::Failed)
        );
        assert_eq!(
            scheduler.status(&downstream.capability_id),
            Ok(PortableStageStatus::Blocked)
        );
        assert!(scheduler.admitted_frame(&c.capability_id).is_err());
        println!(
            "{mode}: failure returned, container removal verified, downstream blocked; {:?}",
            start.elapsed()
        );
    }
}

#[test]
#[ignore = "requires cached Python and Node images; first-party multi-file workers"]
fn live_generic_sibling_workers_bind_dependencies_and_admit_exact_cases() {
    for (worker, filename, wrapper, suffix) in [
        (
            &PY,
            "main.py",
            b"import sys\nsys.dont_write_bytecode = True\nimport peer\nsys.exit(peer.main())\n"
                .as_slice(),
            ":py",
        ),
        (
            &JS,
            "main.cjs",
            b"require('./peer.cjs');\n".as_slice(),
            ":js",
        ),
    ] {
        let scratch = scratch();
        let ledger = scratch.0.join("ledger");
        fs::create_dir(&ledger).unwrap();
        let c = contract(worker, vec![]);
        let input = c
            .encode_input_frame(&value(vec![1, 2], 9, "fixture"))
            .unwrap();
        let expected = c
            .encode_output_frame(&value(vec![2, 1], 10, &format!("fixture{suffix}")))
            .unwrap();
        let make = |script: Vec<u8>| {
            IsolatedWorkerAdapter::new(
                "https://github.com/KUNDURUHIMANEESHREDDY/composer".into(),
                SOURCE_REVISION.into(),
                worker.image.into(),
                worker.executable.into(),
                filename.into(),
                wrapper.to_vec(),
                vec!["transform".into()],
                &expected,
            )
            .unwrap()
            .with_sibling_files(vec![(worker.filename.into(), script)])
            .unwrap()
        };
        let mut adapter = make(worker.script.to_vec());
        let identity = adapter.measure(&input).unwrap();
        let mut changed = make(b"changed dependency".to_vec());
        assert_ne!(
            identity.dependencies_sha256,
            changed.measure(&input).unwrap().dependencies_sha256
        );
        let binding = PortableExecutionBinding::prepare(
            hash(scratch.0.to_string_lossy().as_bytes()),
            &c,
            identity,
            hash(b"synthetic first-party multi-file approval"),
            &input,
        )
        .unwrap();
        let approved = binding.binding_sha256().unwrap();
        let case = portable_case_sha256(&binding, &expected).unwrap();
        let mut scheduler = PortableScheduler::new(
            vec![PortableStage {
                contract: c.clone(),
                input: PortableStageInput::Root(input.clone()),
            }],
            &ledger,
        )
        .unwrap();
        assert!(
            scheduler
                .drive_isolated_case(
                    &c.capability_id,
                    binding.clone(),
                    &approved,
                    &expected,
                    &case,
                    &mut changed
                )
                .is_err()
        );
        assert_eq!(
            scheduler.status(&c.capability_id),
            Ok(PortableStageStatus::Ready)
        );
        scheduler
            .drive_isolated_case(
                &c.capability_id,
                binding,
                &approved,
                &expected,
                &case,
                &mut adapter,
            )
            .unwrap();
        assert_eq!(
            scheduler.admitted_frame(&c.capability_id).unwrap(),
            expected.as_slice()
        );
        println!("{} multi-file exact case admitted", worker.id);
    }
}
