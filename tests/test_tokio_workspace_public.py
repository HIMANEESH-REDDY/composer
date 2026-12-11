"""Pinned Tokio integration: selected tokio-util member plus cross-crate contract.

Uses the existing isolated Git capability verifier. Does not claim that every
workspace member or every feature combination has been compiled or tested.
"""
import json
import tempfile
import tomllib
from pathlib import Path

import test_heldout30_functional_anyhow as suite

TARGET = "tokio-rs/tokio"
SHA = "0dfdc6ac20029a0c0271626379504318d4f1c7f2"
MEMBER = "tokio-util"

def main():
    suite.TARGET = TARGET
    suite.TARGET_MEMBER_DIR = MEMBER
    suite.TARGET_MEMBER_PACKAGE = MEMBER
    suite.INDEPENDENT_ORACLE = suite.INDEPENDENT_ORACLE.replace(
        "use anyhow::ported_totient;", "use tokio_util::ported_totient;"
    ) + """
#[tokio::test]
async fn local_tokio_and_stream_use_imported_capability() {
    use tokio_stream::StreamExt;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    sender.send(ported_totient(36)).unwrap();
    assert_eq!(receiver.await.unwrap(), 12);
    let mut stream = tokio_stream::iter([10, 13]);
    assert_eq!(ported_totient(stream.next().await.unwrap()), 4);
    assert_eq!(ported_totient(stream.next().await.unwrap()), 12);
}
"""
    original_verify = suite.verify

    def verify_with_workspace_evidence(working, upstream, base, name, public_symbol,
                                       require_success=True, contract_focused=False):
        response, output = original_verify(
            working, upstream, base, name, public_symbol,
            require_success=require_success, contract_focused=contract_focused,
        )
        if response.returncode == 0:
            root_manifest = (working / "Cargo.toml").read_bytes()
            assert (output / "Cargo.toml").read_bytes() == root_manifest
            root = tomllib.loads(root_manifest.decode())
            patches = root["patch"]["crates-io"]
            assert set(patches) == {"tokio", "tokio-macros", "tokio-stream", "tokio-test", "tokio-util"}
            lock = tomllib.loads((output / "Cargo.lock").read_text(encoding="utf-8"))
            for package, patch in patches.items():
                manifest = tomllib.loads((working / patch["path"] / "Cargo.toml").read_text(encoding="utf-8"))
                version = manifest["package"]["version"]
                matches = [p for p in lock["package"] if p["name"] == package and p["version"] == version]
                assert len(matches) == 1 and "source" not in matches[0], (package, matches)
                assert (output / patch["path"] / "Cargo.toml").is_file()
            print("PASS five local Cargo overrides preserved and resolved to local packages", flush=True)
        return response, output

    suite.verify = verify_with_workspace_evidence
    with tempfile.TemporaryDirectory(prefix="composer-tokio-cohort-") as temp:
        suite.COHORT = Path(temp) / "pins.json"
        suite.COHORT.write_text(json.dumps({"repos": [{"repo": TARGET, "sha": SHA}]}), encoding="utf-8")
        suite.main()

if __name__ == "__main__":
    main()
