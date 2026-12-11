use super::*;
use crate::{NativeAbiSpec, compile_native_abi};

#[test]
#[ignore = "requires exact local GCC Docker image"]
fn live_generated_native_abi() {
    let root = std::env::temp_dir().join(format!("composer-abi-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let draft = compile_native_abi(&NativeAbiSpec {
        header: "mathops.hpp".into(),
        function: "combine".into(),
        arity: 2,
    })
    .unwrap();
    fs::write(root.join("composer_abi.h"), draft.header).unwrap();
    fs::write(root.join("composer_abi.cpp"), draft.cpp).unwrap();
    fs::write(root.join("client.py"), draft.python).unwrap();
    fs::write(
        root.join("mathops.hpp"),
        "#include <stdint.h>\nint64_t combine(int64_t a, int64_t b);\n",
    )
    .unwrap();
    fs::write(root.join("mathops.cpp"), "#include \"mathops.hpp\"\n#include <stdexcept>\nint64_t combine(int64_t a, int64_t b) { if (a == 99) throw std::runtime_error(\"fixture\"); return a*2+b; }\n").unwrap();
    // Independent C and Python consumers; compiler never receives expectations.
    fs::write(
        root.join("consumer.c"),
        r#"#include "composer_abi.h"
int main(void) {
    int64_t out=0;
    if (composer_invoke(4,5,&out) || out!=13) return 1;
    if (composer_invoke(99,1,&out)!=2) return 2;
    if (composer_invoke(4,5,0)!=1) return 3;
    return 0;
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("check.py"),
        r#"import ctypes
from client import invoke
lib = ctypes.CDLL('/tmp/libcomposer.so')
assert invoke(lib, 4, 5) == 13
assert invoke(lib, -4, 5) == -3
for args, error in [((True, 5), ValueError), ((2**63, 1), ValueError), ((99, 1), RuntimeError)]:
    try:
        invoke(lib, *args)
    except error:
        pass
    else:
        raise AssertionError("expected rejection")
print("C and Python ABI clients passed")
"#,
    )
    .unwrap();
    fs::write(
        root.join("wrong.hpp"),
        "#include <stdint.h>\nint32_t combine(int64_t a, int64_t b);\n",
    )
    .unwrap();
    let wrong = compile_native_abi(&NativeAbiSpec {
        header: "wrong.hpp".into(),
        function: "combine".into(),
        arity: 2,
    })
    .unwrap();
    fs::write(root.join("wrong.cpp"), wrong.cpp).unwrap();
    let image = std::env::var("COMPOSER_GCC_IMAGE_ID").unwrap();
    validate_image_id(&image).unwrap();
    verify_local_image_id(&image).unwrap();
    let name = format!("composer-abi-{}", Uuid::new_v4().simple());
    let mut child = Command::new("docker").args([
        "run", "--rm", "--pull=never", "--name", &name, "--network=none",
        "--read-only", "--cap-drop=ALL", "--security-opt=no-new-privileges",
        "--pids-limit=64", "--memory=512m", "--cpus=1", "--user", &container_user().unwrap(),
        "--tmpfs=/tmp:rw,nosuid,nodev,exec,mode=1777,size=256m",
        "--mount", &mount_arg(&root, "/input", true).unwrap(),
        "--entrypoint", "sh", &image, "-c",
        r#"set -eu; g++ -std=c++17 -shared -fPIC /input/composer_abi.cpp /input/mathops.cpp -o /tmp/libcomposer.so; gcc -std=c17 /input/consumer.c -L/tmp -lcomposer -Wl,-rpath,/tmp -o /tmp/consumer; /tmp/consumer; PYTHONDONTWRITEBYTECODE=1 python3 /input/check.py; if g++ -std=c++17 -c /input/wrong.cpp -o /tmp/wrong.o 2>/tmp/rejected; then exit 9; fi; grep -q 'ABI signature mismatch' /tmp/rejected"#,
    ]).spawn().unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > CONTRACT_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let _ = Command::new("docker").args(["rm", "-f", &name]).output();
            panic!("ABI sandbox timed out");
        }
        thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
    println!("generated ABI verified; wrong return signature rejected");
    fs::remove_dir_all(root).unwrap();
}
