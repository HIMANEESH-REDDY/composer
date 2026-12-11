"""Prepare actual Tokio dependency closure and run Composer's strict verifier.
Registry sparse-index checksums and a separately fetched Git tree are benchmark
trust anchors, not a manual audit of each dependency. No upstream builds on host.
"""
import json, os, shutil, tomllib
from pathlib import Path
from test_pinned_public_multifile import CACHE, ROOT, clone_exact, run
from test_unpublished_git_public import UPSTREAM_URL, UPSTREAM_SHA, PACKAGE
from test_tokio_workspace_public import SHA, TARGET

def index_pin(name, version):
    n = name.lower()
    rel = n if len(n) == 1 else (f"2/{n}" if len(n) == 2 else (f"3/{n[0]}/{n}" if len(n) == 3 else f"{n[:2]}/{n[2:4]}/{n}"))
    if len(n) == 1:
        rel = "1/" + n
    files = list((CACHE / "index").glob(f"index.crates.io-*/.cache/{rel}"))
    assert len(files) == 1, (name, files)
    rows = [json.loads(x) for x in files[0].read_bytes().split(b"\0") if x.startswith(b"{")]
    matches = [x["cksum"] for x in rows if x["vers"] == version and x["name"].lower() == n]
    assert len(matches) == 1, (name, version)
    return matches[0]

def main():
    base = Path(os.environ["COMPOSER_TOKIO_CLOSURE"])
    base.mkdir(parents=True, exist_ok=False)
    original = base / "original"
    upstream = base / "upstream"
    clone_exact(f"https://github.com/{TARGET}.git", SHA, original)
    clone_exact(UPSTREAM_URL, UPSTREAM_SHA, upstream)
    tree = run("git", "-C", str(upstream), "rev-parse", "HEAD^{tree}").stdout.strip()
    assert tree == "3e1e47870bfa231be49c3c2f60adf4e38d8321fe"
    source = base / "source"
    shutil.copytree(original, source, ignore=shutil.ignore_patterns(".git"))
    manifest = source / "tokio-util/Cargo.toml"
    dep = f'composer_git_the_algorithms_rust = {{ package = "{PACKAGE}", git = "{UPSTREAM_URL}", rev = "{UPSTREAM_SHA}" }}'
    manifest.write_text(manifest.read_text().replace("[dependencies]", "[dependencies]\n" + dep, 1), encoding="utf-8")
    args = ["cargo", "fetch", "--manifest-path", str(manifest)]
    first = run(*args, "--offline", timeout=240, require_success=False)
    if first.returncode:
        run(*args, timeout=300)
    lock = tomllib.loads((source / "Cargo.lock").read_text(encoding="utf-8"))
    pins, git_pins = {}, {}
    for pkg in lock["package"]:
        src = pkg.get("source")
        if src == "registry+https://github.com/rust-lang/crates.io-index":
            digest = index_pin(pkg["name"], pkg["version"])
            assert digest == pkg["checksum"]
            pins[pkg["name"] + "@" + pkg["version"]] = digest
        elif src:
            assert src == f"git+{UPSTREAM_URL}?rev={UPSTREAM_SHA}#{UPSTREAM_SHA}", src
            git_pins[src] = tree
    (base / "registry-pins.json").write_text(json.dumps(pins, indent=2), encoding="utf-8")
    (base / "git-pins.json").write_text(json.dumps(git_pins), encoding="utf-8")
    print(f"PREPARED packages={len(lock['package'])} registry={len(pins)} git={len(git_pins)}", flush=True)
    assert len(lock["package"]) > 128
    os.environ["COMPOSER_TOKIO_CARGO_HOME"] = str(CACHE.parent)
    result = run("cargo", "test", "-p", "composer-integration", "--lib", "--locked", "--offline", "-j", "1",
                 "public_tokio_strict_closure", "--", "--ignored", "--nocapture", timeout=1200, require_success=False)
    print(result.stdout, flush=True)
    print(result.stderr, flush=True)
    raise SystemExit(result.returncode)

if __name__ == "__main__":
    main()
