"""Create a synthetic cold Cargo cache; never download or execute upstream code.

Usage: python prepare-owned-cold-registry.py NEW_OUTPUT_DIRECTORY
Requires a nonexistent output directory. All crate source is locally authored.
"""
from pathlib import Path
import gzip, hashlib, io, json, sys, tarfile
if len(sys.argv) != 2:
    raise SystemExit("Usage: python prepare-owned-cold-registry.py NEW_OUTPUT_DIRECTORY")
root=Path(sys.argv[1]).resolve()
if root.exists(): raise FileExistsError(root)
root.mkdir()
reg=root/"cargo-home/registry"
idx=reg/"index/index.crates.io-1949cf8c6b5b557f"
cache=reg/"cache/index.crates.io-1949cf8c6b5b557f"
cache.mkdir(parents=True)
indexfile=idx/".cache/co/mp/composer-owned-cold-dep"
indexfile.parent.mkdir(parents=True)
(idx/"config.json").write_text(json.dumps({"dl":"https://static.crates.io/crates","api":"https://crates.io"}),encoding="utf-8")
name="composer-owned-cold-dep"
version="0.1.0"
archive=cache/f"{name}-{version}.crate"
files={"Cargo.toml":'[package]\nname="composer-owned-cold-dep"\nversion="0.1.0"\nedition="2024"\n', "src/lib.rs":"pub fn value() -> u32 { 42 }\n"}
with archive.open("xb") as raw, gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as zipped, tarfile.open(fileobj=zipped, mode="w") as tar:
    for rel,data in files.items():
        data=data.encode("utf-8")
        info=tarfile.TarInfo(f"{name}-{version}/{rel}")
        info.size=len(data)
        info.mode=0o644
        tar.addfile(info,io.BytesIO(data))
digest=hashlib.sha256(archive.read_bytes()).hexdigest()
entry={"name":name,"vers":version,"deps":[],"cksum":digest,"features":{},"yanked":False}
indexfile.write_bytes(bytes([3,2,0,0,0])+b'etag: "owned"\x00'+version.encode()+b"\x00"+json.dumps(entry,separators=(",",":")).encode()+b"\x00")
staged=root/"staged"
(staged/"src").mkdir(parents=True)
(root/"results").mkdir()
(staged/"Cargo.toml").write_text('[package]\nname="owned-cold-registry-probe"\nversion="0.1.0"\nedition="2024"\n[dependencies]\ncomposer-owned-cold-dep="=0.1.0"\n',encoding="utf-8")
(staged/"Cargo.lock").write_bytes(f'''version = 4

[[package]]
name = "{name}"
version = "{version}"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{digest}"

[[package]]
name = "owned-cold-registry-probe"
version = "0.1.0"
dependencies = [
 "{name}",
]
'''.encode("utf-8"))
(staged/"src/lib.rs").write_text(r'''
#[test]
fn owned_archive_contract() {
    assert_eq!(composer_owned_cold_dep::value(), 42);
    assert!(std::path::Path::new("/tmp/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/composer-owned-cold-dep-0.1.0/src/lib.rs").is_file());
    assert!(std::fs::write("/registry-input/host-write-probe", "no").is_err());
    assert_eq!(std::env::var("CARGO_NET_OFFLINE").unwrap(), "true");
    assert_eq!(std::fs::read_to_string("/proc/net/route").unwrap().lines().count(), 1);
}
''',encoding="utf-8")
print("Owned archive fixture SHA256",digest)
print("Host extraction directory absent",not (reg/"src").exists())
