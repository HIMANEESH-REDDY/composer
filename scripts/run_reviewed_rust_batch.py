"""Bounded offline execution of verified registry-only Rust bundles.

Reuse exact reviewed archives, not the mutable extracted Cargo cache.
Only trusted fixture targets and reviewed pins may enter this runner.
"""
import hashlib
import json
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import uuid

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def stage_vendor(bundle, cache, pins, vendor):
    lock=tomllib.loads((bundle/"Cargo.lock").read_text(encoding="utf-8"))
    packages=lock["package"]
    if not 1<=len(packages)<=32:
        raise ValueError("unsupported closure size")
    for pkg in packages:
        if "source" not in pkg:
            continue
        if pkg["source"]!="registry+https://github.com/rust-lang/crates.io-index":
            raise ValueError("only reviewed crates.io closure supported")
        name,version=pkg["name"],pkg["version"]
        key=f"{name}@{version}"
        digest=pins.get(key)
        if not digest or pkg.get("checksum")!=digest:
            raise ValueError("unreviewed package")
        prefix=f"{name}-{version}"
        if any(c not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_.+" for c in prefix):
            raise ValueError("invalid package name")
        archives=list((cache/"cache").glob(f"*/{prefix}.crate"))
        archives=[p for p in archives if p.is_file() and not p.is_symlink() and p.stat().st_size<=32*1024*1024 and sha(p)==digest]
        if not archives: raise ValueError("pinned archive missing")
        target=vendor/prefix
        target.mkdir()
        checks={}
        total=0
        with tarfile.open(archives[0],"r:gz") as archive:
            for i,m in enumerate(archive):
                path=PurePosixPath(m.name)
                if i>=8192 or not path.parts or path.parts[0]!=prefix or path.is_absolute() or any(x in ("..",".") or ":" in x or "\\" in x for x in path.parts):
                    raise ValueError("unsafe archive member")
                if m.isdir(): continue
                if not m.isfile() or len(path.parts)<2 or m.size>16*1024*1024:
                    raise ValueError("invalid archive entry")
                relative=PurePosixPath(*path.parts[1:]).as_posix()
                if relative==".cargo-checksum.json" or relative in checks:
                    raise ValueError("duplicate or reserved entry")
                total+=m.size
                if total>64*1024*1024: raise ValueError("archive too large")
                data=archive.extractfile(m).read()
                out=target.joinpath(*path.parts[1:])
                out.parent.mkdir(parents=True,exist_ok=True)
                with out.open("xb") as f: f.write(data)
                checks[relative]=hashlib.sha256(data).hexdigest()
        (target/".cargo-checksum.json").write_text(json.dumps({"files":checks,"package":digest}),encoding="utf-8")
        if sha(archives[0])!=digest: raise ValueError("archive changed while staging")

def run_reviewed_rust(bundle, cache, inventory, requests, image):
    if not image.startswith("sha256:") or len(image)!=71 or any(c not in "0123456789abcdef" for c in image[7:]):
        raise ValueError("exact local image ID required")
    if not 1<=len(requests)<=8 or any(len(x.encode())>4096 for x in requests):
        raise ValueError("runtime request bounds")
    if not (bundle/"composer-contract-batch-evidence.json").is_file():
        raise ValueError("missing independent batch proof")
    report=json.loads((bundle/"composer-contract-batch-evidence.json").read_text(encoding="utf-8"))
    if not report["completed"] or report["integrations_verified"]<2:
        raise ValueError("incomplete batch")
    for step in report["steps"]:
        if not step["verification"]["reviewed_archive_verified"] or step["verification"]["strict_registry_closure"] is None:
            raise ValueError("missing reviewed archive closure")
    with tempfile.TemporaryDirectory(prefix="composer-runtime-vendor-") as tmp:
        vendor=Path(tmp)
        # The sandbox UID must be able to read the disposable, pinned vendor tree.
        vendor.chmod(0o755)
        stage_vendor(bundle,cache,inventory["archive_sha256"],vendor)
        name="composer-combined-"+uuid.uuid4().hex
        cmd=["docker","run","--rm","-i","--pull=never","--name",name,"--network=none",
             "--ipc=none","--read-only","--cap-drop=ALL","--security-opt=no-new-privileges",
             "--pids-limit=128","--memory=1536m","--cpus=2","--user","65534:65534",
             "--tmpfs","/tmp:rw,nosuid,nodev,mode=1777,size=128m",
             "--tmpfs","/work:rw,nosuid,nodev,exec,mode=1777,size=1024m",
             "--mount",f"type=bind,source={bundle.resolve()},target=/input,readonly",
             "--mount",f"type=bind,source={vendor.resolve()},target=/vendor,readonly",
             "--env","CARGO_HOME=/tmp/cargo","--env","CARGO_NET_OFFLINE=true","--env","CARGO_BUILD_JOBS=1",
             "--workdir","/work","--entrypoint","sh",image,"-c",
             'set -eu; cp -R /input/. /work/; cargo test --locked --offline --all-targets --quiet --config \'source.crates-io.replace-with="reviewed"\' --config \'source.reviewed.directory="/vendor"\' >&2; cargo run --locked --offline --quiet --config \'source.crates-io.replace-with="reviewed"\' --config \'source.reviewed.directory="/vendor"\'']
        try:
            proc=subprocess.run(cmd,input="".join(requests),capture_output=True,encoding="utf-8",timeout=180)
            if proc.returncode: raise RuntimeError(proc.stderr[-4000:])
            if len(proc.stdout)>65536: raise ValueError("runtime output exceeds bound")
            rows=[json.loads(line) for line in proc.stdout.splitlines()]
            if len(rows)!=len(requests): raise ValueError("unexpected runtime output count")
            return rows
        finally:
            subprocess.run(["docker","rm","-f",name],capture_output=True,timeout=15)
