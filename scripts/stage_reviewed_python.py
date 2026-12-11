"""Stage explicitly reviewed Python capability files; never execute candidate code.

This is a bounded composition primitive, not autonomous discovery or verification.
The trusted caller supplies the reviewed manifest and source directory.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import stat
import tempfile

MAX_FILES = 128
MAX_BYTES = 2_000_000
MAX_TOTAL_BYTES = 16_000_000

def relative(value):
    if not isinstance(value, str) or not value or "\\" in value or ":" in value:
        raise ValueError("invalid relative path")
    p = PurePosixPath(value)
    if p.is_absolute() or any(x in ("", ".", "..") for x in value.split("/")):
        raise ValueError("invalid relative path")
    if any(not part.isidentifier() for part in p.parts[:-1]):
        raise ValueError("invalid package path")
    if p.suffix != ".py" or not p.stem.isidentifier():
        raise ValueError("only Python source files admitted")
    if any(part.split('.')[0].upper() in {'CON','PRN','AUX','NUL', *[f'COM{i}' for i in range(1,10)], *[f'LPT{i}' for i in range(1,10)]} for part in p.parts):
        raise ValueError('reserved Windows path')
    return p

def stage(manifest, source_root, output):
    source_root = Path(source_root).resolve(strict=True)
    output = Path(output).absolute()
    if output.exists() or output.is_symlink():
        raise FileExistsError(output)
    if not isinstance(manifest, dict) or manifest.get("schema_version") != 1:
        raise ValueError("unsupported manifest")
    entries = manifest.get("files")
    if not isinstance(entries, list) or not 1 <= len(entries) <= MAX_FILES:
        raise ValueError("invalid file count")
    parent = output.parent.resolve(strict=True)
    output = parent / output.name
    seen = set()
    evidence = []
    total_bytes = 0
    with tempfile.TemporaryDirectory(prefix=".composer-python-", dir=parent) as tmp:
        candidate = Path(tmp) / "candidate"
        candidate.mkdir()
        for entry in entries:
            src = relative(entry["source"])
            dest = relative(entry["destination"])
            key = str(dest).casefold()
            if key in seen:
                raise ValueError("duplicate destination")
            seen.add(key)
            origin = entry.get("origin")
            license_id = entry.get("license")
            if not isinstance(origin, str) or not origin.strip() or not isinstance(license_id, str) or not license_id.strip():
                raise ValueError("missing origin or license review assertion")
            cursor = source_root
            for component in src.parts:
                cursor = cursor / component
                attributes = getattr(cursor.lstat(), 'st_file_attributes', 0)
                if cursor.is_symlink() or attributes & getattr(stat, 'FILE_ATTRIBUTE_REPARSE_POINT', 0):
                    raise ValueError("linked source denied")
            real = cursor.resolve(strict=True)
            if not real.is_relative_to(source_root) or not real.is_file():
                raise ValueError("source outside reviewed root")
            with real.open("rb") as stream:
                data = stream.read(MAX_BYTES + 1)
            if len(data) > MAX_BYTES:
                raise ValueError("source too large")
            total_bytes += len(data)
            if total_bytes > MAX_TOTAL_BYTES:
                raise ValueError('total source size exceeded')
            digest = hashlib.sha256(data).hexdigest()
            if digest != entry.get("sha256"):
                raise ValueError("source digest mismatch")
            compile(data, str(dest), "exec", dont_inherit=True)
            target = candidate.joinpath(*dest.parts)
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
            evidence.append({"destination": str(dest), "sha256": digest, "origin": origin, "license_review_assertion": license_id})
        (candidate / "composer-python-evidence.json").write_text(json.dumps({"status":"staged_not_verified","files": evidence}, indent=2), encoding="utf-8")
        # On Windows rename refuses an existing destination. On POSIX reserve
        # the destination with mkdir before moving files; publish only via CLI
        # on Windows until a portable no-clobber atomic primitive is available.
        if os.name != "nt":
            raise RuntimeError("atomic no-clobber publication currently Windows-only")
        candidate.rename(output)
    return evidence

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("source_root", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    stage(json.loads(args.manifest.read_text(encoding="utf-8")), args.source_root, args.output)
    print("STAGED_NOT_VERIFIED")

if __name__ == "__main__":
    main()
