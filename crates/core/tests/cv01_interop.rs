//! Explicit opt-in: requires installed Python and Node. Executes only
//! repository-authored codec fixtures, never discovered code.
use composer_core::{
    CAPABILITY_CONTRACT_VERSION, CapabilityContract, ContractField, ContractType as T,
    ContractValue as V, MAX_CAPABILITY_FRAME_BYTES, NetworkRequirement, RuntimeRequirements,
    StorageRequirement,
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    process::{Command, Output},
    time::{Duration, Instant},
};

fn field(name: &str, data_type: T) -> ContractField {
    ContractField {
        name: name.into(),
        description: "interop fixture".into(),
        data_type,
        unit: None,
    }
}
fn list(item: T) -> T {
    T::List {
        item: Box::new(item),
    }
}
fn record(fields: Vec<(&str, V)>) -> V {
    V::Record(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect::<BTreeMap<_, _>>(),
    )
}
fn contract(fields: Vec<ContractField>) -> CapabilityContract {
    CapabilityContract {
        schema_version: CAPABILITY_CONTRACT_VERSION,
        capability_id: "interop".into(),
        revision: 1,
        description: "CV01 fixture".into(),
        inputs: fields.clone(),
        outputs: fields,
        dependencies: vec![],
        runtime: RuntimeRequirements {
            network: NetworkRequirement::None,
            storage: StorageRequirement::None,
            minimum_memory_bytes: None,
            maximum_duration_ms: None,
        },
    }
}
fn fixture() -> (CapabilityContract, V) {
    let c = contract(vec![
        field("binary", T::Bytes),
        field("flags", list(T::Boolean)),
        field("floats", list(T::Float64)),
        field(
            "integers",
            list(T::Integer {
                minimum: i64::MIN,
                maximum: i64::MAX,
            }),
        ),
        field(
            "nested",
            T::Record {
                fields: vec![
                    field(
                        "nothing",
                        T::Nullable {
                            value: Box::new(T::Text),
                        },
                    ),
                    field("text", T::Text),
                ],
            },
        ),
    ]);
    let v = record(vec![
        ("binary", V::Bytes(vec![0, 255, 128])),
        ("flags", V::List(vec![V::Boolean(true), V::Boolean(false)])),
        (
            "floats",
            V::List(vec![
                V::Float64(-0.0),
                V::Float64(1.5),
                V::Float64(f64::from_bits(1)),
            ]),
        ),
        (
            "integers",
            V::List(vec![
                V::Integer(i64::MIN),
                V::Integer(i64::MAX),
                V::Integer(9_007_199_254_740_993),
            ]),
        ),
        (
            "nested",
            record(vec![
                ("nothing", V::Null),
                ("text", V::Text("\u{feff}caf\u{e9}\u{1f600}\0".into())),
            ]),
        ),
    ]);
    (c, v)
}
#[path = "fixtures/cv01/supervisor.rs"]
mod supervisor;

fn peer(runtime: &str, mode: &str, input: &[u8]) -> Output {
    let script = if runtime == "python" {
        "peer.py"
    } else {
        "peer.cjs"
    };
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cv01")
        .join(script);
    supervisor::run(
        Command::new(runtime).arg(path).arg(mode),
        input,
        Duration::from_secs(5),
    )
    .expect("bounded first-party peer")
}

fn ok(runtime: &str, mode: &str, input: &[u8]) -> Vec<u8> {
    let result = peer(runtime, mode, input);
    assert!(
        result.status.success(),
        "{runtime} {mode} failed: {:?}",
        result.status
    );
    assert!(result.stderr.is_empty());
    result.stdout
}
#[test]
#[ignore = "requires installed Python and Node; first-party fixtures only"]
fn three_runtime_native_fixture_and_round_trip() {
    let (c, v) = fixture();
    let rust = c.encode_input_frame(&v).unwrap();
    for runtime in ["python", "node"] {
        let native = ok(runtime, "fixture", &[]);
        assert_eq!(native, rust, "{runtime} native encoding");
        let decoded = c.decode_output_frame(&native).unwrap();
        assert_eq!(c.encode_output_frame(&decoded).unwrap(), rust);
        assert_eq!(ok(runtime, "echo", &rust), rust);
    }
    for (a, b) in [("python", "node"), ("node", "python")] {
        let first = ok(a, "echo", &rust);
        let second = ok(b, "echo", &first);
        assert_eq!(second, rust);
        assert_eq!(
            c.encode_output_frame(&c.decode_output_frame(&second).unwrap())
                .unwrap(),
            rust
        );
    }
    println!("8 peer exchanges passed; exact native encoding and both three-runtime directions");
}
#[test]
#[ignore = "requires installed Python and Node; first-party fixtures only"]
fn bounded_large_frames_and_empty_records() {
    let c = contract(vec![field("data", T::Bytes)]);
    let large = record(vec![("data", V::Bytes(vec![0xAB; 1024 * 1024 - 4]))]);
    let frame = c.encode_input_frame(&large).unwrap();
    for runtime in ["python", "node"] {
        assert_eq!(ok(runtime, "echo", &frame), frame);
        assert_eq!(
            ok(runtime, "echo", b"CV01\x08\0\0\0\0"),
            b"CV01\x08\0\0\0\0"
        );
    }
    println!("4 peer exchanges passed; maximum valid binary payload and empty wire record");
}
#[test]
#[ignore = "requires installed Python and Node; first-party fixtures only"]
fn malformed_frames_rejected_by_both_peers() {
    let (c, v) = fixture();
    let good = c.encode_input_frame(&v).unwrap();
    let mut trailing = good.clone();
    trailing.push(0);
    let mut deep = b"CV01".to_vec();
    for _ in 0..9 {
        deep.extend_from_slice(b"\x07\0\0\0\x01");
    }
    deep.push(0);
    let malformed = vec![
        b"CV02\0".to_vec(),
        b"CV01\xff".to_vec(),
        good[..good.len() - 1].to_vec(),
        trailing,
        b"CV01\x05\0\0\0\x01\xff".to_vec(),
        b"CV01\x04\x7f\xf0\0\0\0\0\0\0".to_vec(),
        b"CV01\x06\xff\xff\xff\xff".to_vec(),
        b"CV01\x07\xff\xff\xff\xff".to_vec(),
        b"CV01\x08\0\0\0\x02\0\0\0\x01a\0\0\0\0\x01a\0".to_vec(),
        b"CV01\x08\0\0\0\x02\0\0\0\x01b\0\0\0\0\x01a\0".to_vec(),
        deep,
        vec![0; MAX_CAPABILITY_FRAME_BYTES + 1],
    ];
    for runtime in ["python", "node"] {
        for (index, frame) in malformed.iter().enumerate() {
            let result = peer(runtime, "echo", frame);
            assert_eq!(result.status.code(), Some(2), "{runtime} negative {index}");
            assert!(result.stdout.is_empty());
            assert_eq!(
                String::from_utf8_lossy(&result.stderr).trim(),
                "CV01 rejected"
            );
            // Selected contract cannot accept any of these malformed frames.
            assert!(c.decode_input_frame(frame).is_err());
        }
    }
    println!(
        "24 malformed peer exchanges rejected; Rust contract decoder also rejected each frame"
    );
}

fn failure_control(
    mode: &str,
    input: &[u8],
    timeout: Duration,
) -> Result<Output, supervisor::Failure> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cv01/supervisor.py");
    supervisor::run(Command::new("python").arg(path).arg(mode), input, timeout)
}

#[test]
#[ignore = "requires installed Python; first-party direct-child controls only"]
fn supervisor_deadline_includes_blocked_stdin() {
    let start = Instant::now();
    let input = vec![0; 1024 * 1024];
    assert_eq!(
        failure_control("stall", &input, Duration::from_millis(400)).unwrap_err(),
        supervisor::Failure::Deadline
    );
    assert!(start.elapsed() < Duration::from_secs(4));
    println!(
        "blocked stdin and stalled direct child stopped in {:?}",
        start.elapsed()
    );
}

#[test]
#[ignore = "requires installed Python; first-party direct-child controls only"]
fn supervisor_output_and_error_limits_stop_running_child() {
    for (mode, expected) in [
        ("stdout", supervisor::Failure::StdoutLimit),
        ("stderr", supervisor::Failure::StderrLimit),
    ] {
        let start = Instant::now();
        assert_eq!(
            failure_control(mode, &[], Duration::from_secs(5)).unwrap_err(),
            expected
        );
        assert!(start.elapsed() < Duration::from_secs(4));
        println!("{mode} cap enforced in {:?}", start.elapsed());
    }
}

#[test]
#[ignore = "requires installed Python; first-party direct-child controls only"]
fn supervisor_drains_before_input_completion_and_rejects_oversized_input() {
    let result = failure_control("duplex", &vec![0; 1024 * 1024], Duration::from_secs(5)).unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, vec![b'x'; 256 * 1024]);
    assert!(result.stderr.is_empty());
    assert_eq!(
        failure_control(
            "stall",
            &vec![0; MAX_CAPABILITY_FRAME_BYTES + 2],
            Duration::from_secs(1)
        )
        .unwrap_err(),
        supervisor::Failure::InputLimit
    );
}

// Fixed repository-owned scripts and cached images only. This is not a
// generic container runner, authorization mechanism or production adapter.
fn isolated_peer(runtime: &str, mode: &str, input: &[u8]) -> Output {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let (image, executable, script) = match runtime {
        "python" => (
            "sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7",
            "python3",
            "peer.py",
        ),
        "node" => (
            "sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694",
            "node",
            "peer.cjs",
        ),
        _ => panic!("unsupported first-party fixture"),
    };
    assert!(matches!(mode, "echo" | "transform"));
    let name = format!(
        "composer-cv01-fixture-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cv01")
        .join(script);
    assert!(path.is_file());
    let mount = format!(
        "type=bind,source={},target=/fixture/{script},readonly",
        path.display()
    );
    let mut cmd = Command::new("docker");
    cmd.args([
        "run",
        "--rm",
        "--pull=never",
        "-i",
        "--name",
        &name,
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
        "--mount",
        &mount,
        "--entrypoint",
        executable,
        image,
        &format!("/fixture/{script}"),
        mode,
    ]);
    let result = supervisor::run(&mut cmd, input, Duration::from_secs(20));
    if result.is_err() {
        // Docker's daemon owns the container; killing the CLI alone is
        // insufficient. Attempt bounded cleanup of this unique test name.
        let cleanup = supervisor::run(
            Command::new("docker").args(["rm", "-f", &name]),
            &[],
            Duration::from_secs(10),
        );
        eprintln!(
            "fixture cleanup command returned: {:?}",
            cleanup.map(|o| o.status)
        );
    }
    result.expect("bounded isolated fixture execution")
}

#[test]
#[ignore = "requires exact local Python and Node Docker images; first-party fixtures only"]
fn native_cv01_isolated_transformation_pipeline() {
    let c = contract(vec![
        field("binary", T::Bytes),
        field(
            "integer",
            T::Integer {
                minimum: i64::MIN,
                maximum: i64::MAX,
            },
        ),
        field("text", T::Text),
    ]);
    let input = record(vec![
        ("binary", V::Bytes(vec![0, 255, 128])),
        ("integer", V::Integer(9_007_199_254_740_993)),
        ("text", V::Text("caf\u{e9}\u{1f600}\0".into())),
    ]);
    let frame = c.encode_input_frame(&input).unwrap();
    let start = Instant::now();
    for (first, second, first_suffix, second_suffix) in [
        ("python", "node", ":py", ":js"),
        ("node", "python", ":js", ":py"),
    ] {
        let observed = isolated_peer(first, "transform", &frame);
        assert!(
            observed.status.success(),
            "{first} failed: {:?}",
            observed.status
        );
        assert!(observed.stderr.is_empty());
        let expected = record(vec![
            ("binary", V::Bytes(vec![128, 255, 0])),
            ("integer", V::Integer(9_007_199_254_740_994)),
            (
                "text",
                V::Text(format!("caf\u{e9}\u{1f600}\0{first_suffix}")),
            ),
        ]);
        assert_eq!(c.decode_output_frame(&observed.stdout).unwrap(), expected);
        assert_eq!(observed.stdout, c.encode_output_frame(&expected).unwrap());
        // Exact observed binary output goes directly to the next worker.
        c.decode_input_frame(&observed.stdout).unwrap();
        let downstream = isolated_peer(second, "transform", &observed.stdout);
        assert!(
            downstream.status.success(),
            "{second} failed: {:?}",
            downstream.status
        );
        assert!(downstream.stderr.is_empty());
        let expected = record(vec![
            ("binary", V::Bytes(vec![0, 255, 128])),
            ("integer", V::Integer(9_007_199_254_740_995)),
            (
                "text",
                V::Text(format!("caf\u{e9}\u{1f600}\0{first_suffix}{second_suffix}")),
            ),
        ]);
        assert_eq!(c.decode_output_frame(&downstream.stdout).unwrap(), expected);
        assert_eq!(downstream.stdout, c.encode_output_frame(&expected).unwrap());
    }
    println!(
        "4 isolated native CV01 transformations in both runtime orders; elapsed {:?}",
        start.elapsed()
    );
}

#[test]
#[ignore = "requires exact local Python and Node Docker images; first-party fixtures only"]
fn native_cv01_isolated_boundary_controls() {
    let (c, v) = fixture();
    let frame = c.encode_input_frame(&v).unwrap();
    let start = Instant::now();
    let large_contract = contract(vec![field("data", T::Bytes)]);
    let large = large_contract
        .encode_input_frame(&record(vec![(
            "data",
            V::Bytes(vec![0xAB; 1024 * 1024 - 4]),
        )]))
        .unwrap();
    let mut trailing = frame.clone();
    trailing.push(0);
    for runtime in ["python", "node"] {
        for valid in [&frame, &large] {
            let observed = isolated_peer(runtime, "echo", valid);
            assert!(
                observed.status.success(),
                "{runtime} failed: {:?}",
                observed.status
            );
            assert!(observed.stderr.is_empty());
            assert_eq!(&observed.stdout, valid);
        }
        for malformed in [
            b"CV02\0".as_slice(),
            b"CV01\x06\xff\xff\xff\xff".as_slice(),
            trailing.as_slice(),
        ] {
            let observed = isolated_peer(runtime, "echo", malformed);
            assert_eq!(observed.status.code(), Some(2), "{runtime} negative");
            assert!(observed.stdout.is_empty());
            assert_eq!(
                String::from_utf8_lossy(&observed.stderr).trim(),
                "CV01 rejected"
            );
        }
    }
    println!(
        "4 isolated native echoes and 6 malformed frames rejected; elapsed {:?}",
        start.elapsed()
    );
}
