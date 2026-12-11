"""Reviewed, offline native package resolution preflight for Composer.

Uses existing package managers, not a second solver. No application checkout,
build script, source distribution, lifecycle script, or installation is run.
Inputs are explicit reviewed local caches; output is an advisory resolution
report, not supply-chain approval or behavioral integration evidence.
"""
from __future__ import annotations

import argparse
import base64
import binascii
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys
import tempfile
import tomllib
import zipfile
import uuid
from email.parser import BytesParser
from urllib.parse import urlsplit
from urllib.request import url2pathname

LIMIT = 8 * 1024 * 1024
NAME = r"[A-Za-z0-9][A-Za-z0-9_.-]{0,127}"
PY_REQ = re.compile(NAME + r"(?:\s*(?:==|!=|>=|<=|~=|>|<)\s*[A-Za-z0-9.*+!-]+(?:\s*,\s*(?:==|!=|>=|<=|~=|>|<)\s*[A-Za-z0-9.*+!-]+)*)?")
NPM_NAME = re.compile(r"(?:@[a-z0-9][a-z0-9._-]*/)?[a-z0-9][a-z0-9._-]{0,127}")
NPM_VERSION = re.compile(r"[~^]?\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?")
GO_NAME = re.compile(r"[a-z0-9][a-z0-9.-]*(?:/[A-Za-z0-9][A-Za-z0-9_.-]*)+")
GO_VERSION = re.compile(r"v\d+\.\d+\.\d+(?:[-+][A-Za-z0-9.+-]+)?")
PC_REQ = re.compile(NAME + r"(?:\s*(?:>=|<=|=|>|<)\s*[A-Za-z0-9._+-]+)?")
MAX_PACKAGES = 4096


class NativeResolutionConflict(RuntimeError):
    """A native solver reported unsatisfiable or unavailable dependency constraints."""


def require(condition, message):
    if not condition:
        raise ValueError(message)


def read_json(path):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= LIMIT,
            "missing, unsafe or oversized JSON file")
    return json.loads(path.read_text(encoding="utf-8"))


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def cargo_dependency(value):
    # JSON object is a backwards-compatible encoded reviewed dependency spec.
    # Cargo itself remains responsible for semver and feature resolution.
    def unique(pairs):
        out = {}
        for k, v in pairs:
            require(k not in out, "duplicate Cargo dependency field")
            out[k] = v
        return out
    if value.startswith("{"):
        d = json.loads(value, object_pairs_hook=unique)
        require(isinstance(d, dict) and set(d) <= {"version", "features", "default-features"},
                "unsupported Cargo dependency fields")
        require(isinstance(d.get("version"), str), "Cargo version required")
        require(type(d.get("default-features", True)) is bool, "invalid default-features")
        features = d.get("features", [])
        require(isinstance(features, list) and len(features) <= 32
                and all(isinstance(f, str) and re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_.+-]{0,63}", f) for f in features)
                and len(set(features)) == len(features), "invalid Cargo features")
        version = d["version"]
    else:
        d, version = value, value
    require(re.fullmatch(r"[0-9A-Za-z.*+^~<>=, -]{1,128}", version), "invalid Cargo version")
    return d

def cargo_toml_dependency(value):
    d = cargo_dependency(value)
    if isinstance(d, str):
        return json.dumps(d)
    return "{ " + ", ".join(k + " = " + json.dumps(v) for k,v in sorted(d.items())) + " }"


def validate(ecosystem, requirements, root_manifest=None):
    require(isinstance(requirements, dict) and 1 <= len(requirements) <= 64,
            "provide 1-64 explicit dependency constraints")
    for name, version in requirements.items():
        require(isinstance(name, str) and isinstance(version, str) and len(version) <= 128,
                "dependency names and constraints must be bounded strings")
        if ecosystem == "python":
            valid = (re.fullmatch(NAME, name) and (not version or version.lstrip().startswith(("=", "!", "<", ">", "~")))
                     and PY_REQ.fullmatch(name + version))
        elif ecosystem == "cargo":
            valid = (re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", name)
                     and (root_manifest is not None or cargo_dependency(version) is not None)
                     and name != "composer-native-resolver-probe")
        elif ecosystem == "npm":
            valid = NPM_NAME.fullmatch(name) and NPM_VERSION.fullmatch(version)
        elif ecosystem == "go":
            valid = GO_NAME.fullmatch(name) and GO_VERSION.fullmatch(version)
        elif ecosystem == "cpp":
            valid = re.fullmatch(NAME, name) and PC_REQ.fullmatch(name + " " + version if version else name)
        elif ecosystem in ("conan", "vcpkg"):
            valid = (re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", name)
                     and re.fullmatch(r"[0-9][A-Za-z0-9.\-_]{0,63}", version))
        else:
            valid = False
        require(valid, f"unsupported dependency constraint for {ecosystem}: {name!r}")


def isolated_env(root):
    # Do not pass registry credentials, package manager configuration, or
    # developer project settings to native tools.
    env = {key: os.environ[key] for key in ("PATH", "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT")
           if key in os.environ}
    home = root / "home"
    home.mkdir()
    scratch = root / "scratch"
    scratch.mkdir()
    env.update(HOME=str(home), USERPROFILE=str(home), APPDATA=str(home),
               LOCALAPPDATA=str(home), TEMP=str(scratch), TMP=str(scratch), TMPDIR=str(scratch),
               CI="true", NO_COLOR="1", GIT_ALLOW_PROTOCOL="", GIT_TERMINAL_PROMPT="0")
    return env


def run(args, root, env):
    tool = shutil.which(args[0])
    require(tool is not None, f"native tool unavailable: {args[0]}")
    proc = subprocess.run([tool, *args[1:]], cwd=root, env=env, capture_output=True,
                          timeout=120, encoding="utf-8", errors="replace")
    require(len(proc.stdout) <= LIMIT and len(proc.stderr) <= LIMIT, "native output exceeded limit")
    if proc.returncode:
        message = f"{args[0]} rejected resolution: {proc.stderr[-1800:]}"
        tool_name = Path(args[0]).stem.lower()
        diagnostic = proc.stderr.lower()
        markers = {
            "cargo": ("failed to select a version", "no matching package named", "failed to select a version for the requirement"),
            "npm": ("eresolve", "enotcached", "etarget"),
            "python": ("resolutionimpossible", "no matching distribution found", "conflicting dependencies"),
            "python3": ("resolutionimpossible", "no matching distribution found", "conflicting dependencies"),
            "go": ("unknown revision",),
        }
        if any(m in diagnostic for m in markers.get(tool_name, ())):
            raise NativeResolutionConflict(message)
        raise RuntimeError(message)
    return proc.stdout.strip()


def inspect_wheelhouse(cache):
    # pip --no-index still accepts direct-URL requirements from wheel metadata.
    # Refuse them before invoking the resolver, and admit wheel files only.
    entries = list(cache.iterdir())
    require(0 < len(entries) <= MAX_PACKAGES, "wheelhouse outside bounded inventory")
    for wheel in entries:
        require(wheel.is_file() and not wheel.is_symlink() and wheel.suffix == ".whl",
                "wheelhouse must contain only regular reviewed wheel files")
        with zipfile.ZipFile(wheel) as archive:
            metadata = [i for i in archive.infolist() if i.filename.endswith(".dist-info/METADATA")]
            require(len(metadata) == 1 and metadata[0].file_size <= 1024 * 1024,
                    "invalid or oversized wheel metadata")
            parsed = BytesParser().parsebytes(archive.read(metadata[0]))
            for dependency in parsed.get_all("Requires-Dist", []):
                require("@" not in dependency and "://" not in dependency,
                        "direct URL dependency in wheel metadata refused")


def python_resolve(req, cache, root, env):
    inspect_wheelhouse(cache)
    env.update(PIP_CONFIG_FILE=os.devnull, PIP_DISABLE_PIP_VERSION_CHECK="1")
    report = root / "report.json"
    run([sys.executable, "-I", "-m", "pip", "--isolated", "install", "--dry-run",
         "--ignore-installed", "--no-index", "--only-binary=:all:", "--no-cache-dir",
         "--find-links", str(cache), "--report", str(report), *[n + v for n, v in req.items()]],
        root, env)
    packages = []
    for row in read_json(report)["install"]:
        info = row["download_info"]
        url = urlsplit(info["url"])
        require(url.scheme == "file" and not url.netloc, "wheel must be a local file")
        wheel = Path(url2pathname(url.path)).resolve()
        require(wheel.is_relative_to(cache) and wheel.suffix == ".whl" and wheel.is_file(),
                "resolved wheel outside reviewed wheelhouse")
        sha = info.get("archive_info", {}).get("hashes", {}).get("sha256")
        require(isinstance(sha, str) and sha == digest(wheel), "wheel digest mismatch")
        packages.append({"name": row["metadata"]["name"], "version": row["metadata"]["version"],
                         "wheel": wheel.name, "sha256": sha, "requested": row.get("requested", False),
                         "requires": row["metadata"].get("requires_dist", [])})
    return packages, {"wheel_only": True, "target": "native Python interpreter",
                      "native_report_sha256": digest(report)}


def npm_resolve(req, cache, root, env):
    manifest = {"name": "composer-resolution", "version": "0.0.0", "private": True,
                "dependencies": req}
    (root / "package.json").write_text(json.dumps(manifest), encoding="utf-8")
    # Offline npm can write cache bookkeeping. Caller supplies a disposable
    # cache, never a project checkout or a private shared cache.
    env.update(NPM_CONFIG_USERCONFIG=str(root / "home" / "empty-user.npmrc"),
               NPM_CONFIG_GLOBALCONFIG=str(root / "home" / "empty-global.npmrc"))
    run(["npm", "install", "--offline", "--package-lock-only", "--ignore-scripts",
         "--no-audit", "--no-fund", "--registry=https://registry.npmjs.org/",
         "--cache", str(cache)], root, env)
    lock = root / "package-lock.json"
    packages = []
    for path, row in read_json(lock)["packages"].items():
        if not path:
            continue
        require(path.startswith("node_modules/") and ".." not in path.split("/"),
                "unexpected npm lock path")
        resolved = urlsplit(row.get("resolved", ""))
        require(resolved.scheme == "https" and resolved.netloc == "registry.npmjs.org",
                "non-public npm registry dependency refused")
        require(isinstance(row.get("integrity"), str) and
                re.fullmatch(r"sha(?:512|384|256|1)-[A-Za-z0-9+/=]+", row["integrity"]),
                "registry lock integrity missing")
        archive_sha512 = None
        if row["integrity"].startswith("sha512-"):
            try:
                raw = base64.b64decode(row["integrity"][7:], validate=True)
                if len(raw) == 64:
                    archive_sha512 = raw.hex()
            except (ValueError, binascii.Error):
                pass
        packages.append({"path": path, "version": row["version"],
                         "integrity": row["integrity"], "requires": row.get("dependencies", {}),
                         "archive_sha512": archive_sha512,
                         "optional": row.get("optional", False)})
    require(not (root / "node_modules").exists(), "unexpected npm installation")
    return packages, {"lock_sha256": digest(lock), "lock": read_json(lock), "manifest": manifest,
                      "lifecycle_scripts_disabled": True, "archive_bytes_verified": False}


def json_stream(text):
    decoder = json.JSONDecoder()
    while text.strip():
        text = text.lstrip()
        obj, pos = decoder.raw_decode(text)
        yield obj
        text = text[pos:]


def go_resolve(req, cache, root, env):
    version = run(["go", "version"], root, env)
    minor = re.search(r"\bgo(\d+\.\d+)", version)
    require(minor is not None, "unsupported Go version")
    target = os.environ.get("COMPOSER_NATIVE_GO_TARGET", minor[1])
    require(re.fullmatch(r"1\.\d{1,3}", target) and
            tuple(map(int, target.split("."))) <= tuple(map(int, minor[1].split("."))),
            "invalid operator-configured Go target version")
    env.update(GOPROXY=cache.as_uri(), GOSUMDB="off", GONOPROXY="none", GONOSUMDB="none",
               GOPRIVATE="", GOINSECURE="", GOTOOLCHAIN="local", GOWORK="off",
               GOENV="off", GOVCS="*:off", GOPATH=str(root / "gopath"),
               GOMODCACHE=str(root / "modcache"))
    (root / "go.mod").write_text("module composer.invalid/resolution\n\ngo " + target +
        "\n\nrequire (\n" + "".join(f"\t{n} {v}\n" for n, v in req.items()) + ")\n",
        encoding="utf-8")
    run(["go", "mod", "download", "all"], root, env)
    graph = run(["go", "mod", "graph"], root, env)
    modules = list(json_stream(run(["go", "list", "-m", "-json", "all"], root, env)))
    packages = []
    for row in modules:
        if row.get("Main"):
            continue
        require(not row.get("Replace") and not row.get("Error"), "unresolved or replaced Go module")
        packages.append({"name": row["Path"], "version": row["Version"],
                         "sum": row.get("Sum"), "go_mod_sum": row.get("GoModSum")})
    require(all(row["sum"] and row["go_mod_sum"] for row in packages),
            "Go module checksum evidence missing")
    # Retain exact bytes needed by the isolated Go compiler, including
    # lower-version go.mod metadata fetched during minimum-version selection.
    downloads = root / "modcache" / "cache" / "download"
    proxy_files = {}
    total = 0
    for path in sorted(downloads.rglob("*")):
        if path.suffix not in (".mod", ".info", ".zip") or not path.is_file():
            continue
        require(not path.is_symlink(), "unsafe Go download cache file")
        relative = path.relative_to(downloads).as_posix()
        original = cache.joinpath(*relative.split("/"))
        require(original.is_file() and not original.is_symlink() and original.resolve().is_relative_to(cache),
                "Go proxy artifact outside reviewed cache")
        size = original.stat().st_size
        total += size
        require(0 < size <= 32 * 1024 * 1024 and total <= 64 * 1024 * 1024
                and len(proxy_files) < 512, "Go proxy artifacts exceed build bounds")
        sha = digest(original)
        if path.suffix == ".info":
            # Go serializes .info metadata to compact JSON when caching it.
            # Verify semantic version/time and freeze the original proxy bytes.
            a, b = read_json(original), read_json(path)
            require(all(a.get(k) == b.get(k) for k in ("Version", "Time")),
                    "Go downloaded version metadata differs from reviewed proxy")
        else:
            require(path.stat().st_size == size and digest(path) == sha,
                    "Go downloaded artifact differs from reviewed proxy")
        proxy_files[relative] = sha
    require(proxy_files, "Go proxy archive inventory missing")
    return packages, {"graph": graph.splitlines(), "go_sum_sha256": digest(root / "go.sum"),
                      "go_mod": (root / "go.mod").read_text(encoding="utf-8"),
                      "proxy_files": proxy_files,
                      "go_sum": (root / "go.sum").read_text(encoding="utf-8"),
                      "sumdb_online_verified": False, "trusted_local_proxy_only": True}


def cpp_resolve(req, cache, root, env):
    # pkg-config resolves installed native metadata; this does not fetch or
    # solve alternative package versions, build recipes, or install binaries.
    env.update(PKG_CONFIG_PATH="", PKG_CONFIG_LIBDIR=str(cache))
    pending = [n + (" " + v if v else "") for n, v in req.items()]
    packages = {}
    checked = set()
    while pending:
        constraint = pending.pop(0).strip()
        require(PC_REQ.fullmatch(constraint), "unsupported pkg-config dependency expression")
        if constraint in checked:
            continue
        checked.add(constraint)
        require(len(checked) <= MAX_PACKAGES, "native dependency bound exceeded")
        run(["pkg-config", "--exists", constraint], root, env)
        name = re.match(NAME, constraint)[0]
        if name in packages:
            continue
        public = run(["pkg-config", "--print-requires", name], root, env).splitlines()
        private = run(["pkg-config", "--print-requires-private", name], root, env).splitlines()
        packages[name] = {"name": name, "version": run(["pkg-config", "--modversion", name], root, env),
                          "requires": public, "requires_private": private}
        pending.extend(public + private)
    return list(packages.values()), {"installed_metadata_only": True,
                                    "package_install_or_version_selection": False}


def cpp_container_plan(ecosystem, req, cache, root, env):
    # Conan graph evaluation may execute recipe Python even without building.
    # Never invoke it on the host. The operator supplies a reviewed immutable
    # local Linux image containing the relevant trusted package manager.
    image = os.environ.get("COMPOSER_NATIVE_CPP_IMAGE_ID", "")
    require(re.fullmatch(r"sha256:[0-9a-f]{64}", image), "reviewed local C++ resolver image ID required")
    require(run(["docker", "image", "inspect", "--format", "{{.Id}}", image], root, env) == image,
            "C++ resolver image identity mismatch")
    # Single manifest file is mounted read-only, not the host work directory.
    manifest = root / "manifest"
    if ecosystem == "conan":
        manifest.write_text("[requires]\n" + "".join(f"{n}/{v}\n" for n, v in sorted(req.items())), encoding="utf-8")
        script = ('set -eu; mkdir -p /work/conan; cp -R /cache/. /work/conan/; '
                  'export CONAN_HOME=/work/conan; cp /manifest /work/conanfile.txt; '
                  'exec conan graph info /work/conanfile.txt --no-remote --format=json')
    else:
        baseline = cache / "composer-baseline.txt"
        require(baseline.is_file() and not baseline.is_symlink() and baseline.stat().st_size <= 64,
                "vcpkg reviewed registry baseline file required")
        pin = baseline.read_text(encoding="ascii").strip()
        require(re.fullmatch(r"[0-9a-f]{40}", pin), "invalid vcpkg baseline commit")
        manifest.write_text(json.dumps({"name": "composer-native-resolution", "version-string": "0",
            "builtin-baseline": pin,
            "dependencies": [{"name": name, "version>=": ver} for name, ver in sorted(req.items())]}),
            encoding="utf-8")
        script = ('set -eu; mkdir -p /work/vcpkg /work/project; cp -R /cache/. /work/vcpkg/; '
                  'cp /manifest /work/project/vcpkg.json; cd /work/project; '
                  'export VCPKG_DISABLE_METRICS=1 VCPKG_BINARY_SOURCES=clear; '
                  'exec /usr/local/bin/vcpkg install --dry-run --no-downloads --disable-metrics '
                  '--vcpkg-root=/work/vcpkg --triplet=x64-linux --host-triplet=x64-linux')
    def mount(path, target):
        source = str(path)
        if source.startswith("\\\\?\\UNC\\"):
            raise ValueError("UNC Docker mounts refused")
        if source.startswith("\\\\?\\"):
            source = source[4:]
        require(not any(c in source for c in ",\r\n"), "unsupported Docker mount path")
        return f"type=bind,source={source},target={target},readonly"
    name = "composer-native-plan-" + uuid.uuid4().hex
    command = ["docker", "run", "--rm", "--pull=never", "--name", name,
               "--network=none", "--read-only", "--cap-drop=ALL", "--security-opt=no-new-privileges",
               "--user=65534:65534", "--memory=1024m", "--cpus=1", "--pids-limit=64",
               "--tmpfs=/work:rw,nosuid,nodev,mode=1777,size=768m",
               "--tmpfs=/tmp:rw,nosuid,nodev,mode=1777,size=128m",
               "--env=HOME=/tmp", "--workdir=/work",
               "--mount", mount(cache, "/cache"), "--mount", mount(manifest, "/manifest"),
               "--entrypoint=/bin/sh", image, "-c", script]
    try:
        output = run(command, root, env)
    finally:
        # Clean up only the UUID-named container owned by this request,
        # including after a timeout; never stop other user containers.
        try:
            subprocess.run(["docker", "rm", "-f", name], cwd=root, env=env,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)
        except (OSError, subprocess.TimeoutExpired):
            pass
    if ecosystem == "conan":
        graph = json.loads(output)["graph"]
        require(not graph.get("error"), "Conan reported unresolved graph")
        packages = []
        for node in graph["nodes"].values():
            if node.get("recipe") in ("Cli", "Consumer", "Virtual") or node.get("ref") == "conanfile":
                continue
            require(not node.get("invalid_build") and not node.get("info_invalid"),
                    "invalid Conan recipe graph node")
            ref = node.get("ref", "")
            require(isinstance(ref, str) and "/" in ref and "#" in ref, "Conan recipe revision missing")
            name_version = ref.split("#", 1)[0].split("@", 1)[0].split("/", 1)
            packages.append({"name": name_version[0], "version": name_version[1],
                             "ref": ref, "package_id": node.get("package_id"),
                             "binary_status": node.get("binary"), "requires": node.get("dependencies", {})})
        require(all(any(p["name"] == n and p["version"] == v for p in packages)
                    for n, v in req.items()), "Conan graph did not retain exact direct versions")
    else:
        # vcpkg dry-run text is intentionally not treated as a lockfile.
        # Refuse unknown output or incomplete direct package plan.
        packages = []
        for line in output.splitlines():
            match = re.match(r"^\s*\*?\s*([a-z0-9-]+)(?:\[[^\]]+\])?:x64-linux@([^\s]+)", line)
            if match:
                name, version = match.groups()
                packages.append({"name": name, "version": version, "triplet": "x64-linux"})
        require(all(any(p["name"] == n and p["version"].split("#", 1)[0] == v
                        for p in packages) for n, v in req.items()),
                "vcpkg dry-run omitted exact requested versions or format unsupported")
    return packages, {"image_id": image, "container_network_disabled_requested": True, "build_executed": False,
                      "binary_availability_verified": False, "package_plan_only": True,
                      "native_output_sha256": hashlib.sha256(output.encode()).hexdigest(),
                      "native_output": output}


def cargo_resolve(req, cache, root, env, root_manifest=None):
    # A reviewed local-registry (index/ and .crate archives), not a user's
    # Cargo home. Do not load project manifests, registry credentials or
    # execute build scripts. Native resolution remains advisory.
    require((cache / "index").is_dir() and not (cache / "index").is_symlink(),
            "Cargo requires a reviewed local registry with an index directory")
    cargo = Path(os.environ.get("COMPOSER_NATIVE_CARGO", ""))
    require(cargo.is_absolute() and cargo.is_file(),
            "configure COMPOSER_NATIVE_CARGO with the absolute toolchain Cargo executable")
    home = root / "cargo-home"
    home.mkdir()
    env.update(CARGO_HOME=str(home), CARGO_NET_OFFLINE="true",
               CARGO_TERM_COLOR="never")
    config = home / "config.toml"
    config.write_text('[source.crates-io]\nreplace-with = "composer-reviewed"\n'
                      '[source.composer-reviewed]\nlocal-registry = '
                      + json.dumps(str(cache)) + '\n', encoding="utf-8")
    manifest = '[package]\nname = "composer-native-resolver-probe"\nversion = "0.0.0"\n'
    manifest += 'edition = "2021"\npublish = false\n[dependencies]\n'
    if root_manifest is None:
        manifest += ''.join(json.dumps(n) + ' = ' + cargo_toml_dependency(v) + '\n'
                            for n, v in sorted(req.items()))
    root_evidence = None
    if root_manifest is not None:
        validator = runpy.run_path(str(Path(__file__).with_name("cargo_root_features.py")))
        root_evidence = validator["manifest_evidence"](root_manifest, req)
        validator["verify_runtime"](root_manifest, root_evidence)
        manifest = root_manifest
    (root / "Cargo.toml").write_bytes(manifest.encode("utf-8"))
    (root / "src").mkdir()
    (root / "src" / "lib.rs").touch()
    run([str(cargo), "generate-lockfile", "--offline", "--manifest-path",
         str(root / "Cargo.toml")], root, env)
    lock = root / "Cargo.lock"
    require(lock.is_file() and lock.stat().st_size <= LIMIT, "invalid Cargo lock size")
    lock_bytes = lock.read_bytes()
    lock_text = lock_bytes.decode("utf-8")
    data = tomllib.loads(lock_text)
    packages = []
    for node in data["package"]:
        name, version = node["name"], node["version"]
        if name == (root_evidence["plan"]["package"]["name"] if root_evidence else "composer-native-resolver-probe") and "source" not in node:
            continue
        require(node.get("source") == "registry+https://github.com/rust-lang/crates.io-index"
                and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}", name)
                and re.fullmatch(r"[0-9][A-Za-z0-9.+-]{0,127}", version)
                and re.fullmatch(r"[0-9a-f]{64}", node.get("checksum", "")),
                "Cargo lock contains unsupported package identity")
        archive = cache / f"{name}-{version}.crate"
        require(archive.is_file() and not archive.is_symlink()
                and digest(archive) == node["checksum"],
                f"missing or mismatched Cargo archive: {name} {version}")
        lower = name.lower()
        index_path = (Path(str(len(lower))) / lower if len(lower) <= 2 else
                      Path("3") / lower[0] / lower if len(lower) == 3 else
                      Path(lower[:2]) / lower[2:4] / lower)
        index = cache / "index" / index_path
        require(index.is_file() and not index.is_symlink() and index.stat().st_size <= LIMIT,
                "invalid Cargo index file")
        records = [json.loads(line) for line in index.read_text(encoding="utf-8").splitlines() if line]
        matches = [r for r in records if r.get("name") == name and r.get("vers") == version
                   and r.get("cksum") == node["checksum"]]
        require(len(matches) == 1, "Cargo selected index record missing or ambiguous")
        packages.append({"name": name, "version": version, "sha256": node["checksum"],
                         "source": node["source"], "dependencies": node.get("dependencies", []),
                         "index_record": matches[0]})
    require(all(any(p["name"] == n for p in packages) for n in req),
            "Cargo lock omitted a requested dependency")
    evidence = {"cargo_lock": lock_text, "cargo_lock_sha256":
                hashlib.sha256(lock_bytes).hexdigest(),
                "archive_checksums_verified": True, "build_executed": False}
    if root_evidence is not None:
        evidence["cargo_root_manifest"] = root_evidence
    return packages, evidence


RESOLVERS = {"cargo": cargo_resolve, "python": python_resolve, "npm": npm_resolve, "go": go_resolve, "cpp": cpp_resolve,
             "conan": lambda req, cache, root, env: cpp_container_plan("conan", req, cache, root, env),
             "vcpkg": lambda req, cache, root, env: cpp_container_plan("vcpkg", req, cache, root, env)}


def resolve(ecosystem, requirements, cache, root_manifest=None):
    require(root_manifest is None or ecosystem == 'cargo', 'root manifest only admitted for Cargo')
    validate(ecosystem, requirements, root_manifest)
    require(cache.is_dir() and not cache.is_symlink(), "reviewed local cache directory required")
    cache = cache.resolve()
    # Rust canonicalize() returns extended-length Windows drive paths, whereas
    # pip reports conventional file URIs. Keep the identity check, not the prefix.
    if os.name == "nt" and str(cache).startswith("\\\\?\\"):
        ordinary = str(cache)[4:]
        require(re.fullmatch(r"[A-Za-z]:\\.*", ordinary) is not None,
                "native resolver requires a local Windows drive cache")
        candidate = Path(ordinary).resolve(strict=True)
        require(candidate.samefile(cache), "Windows cache identity changed")
        cache = candidate
    with tempfile.TemporaryDirectory(prefix="composer-native-resolution-") as temp:
        root = Path(temp)
        if root_manifest is not None:
            packages, evidence = cargo_resolve(requirements, cache, root, isolated_env(root), root_manifest)
        else:
            packages, evidence = RESOLVERS[ecosystem](requirements, cache, root, isolated_env(root))
    require(0 < len(packages) <= MAX_PACKAGES, "missing or oversized native package closure")
    return {"schema_version": 1, "ecosystem": ecosystem, "requirements": requirements,
            "packages": packages, "package_count": len(packages), "evidence": evidence,
            "resolution_only": True, "behavior_verified": False, "production_ready": False,
            "os_network_isolation_verified": False,
            "container_network_disabled_requested": ecosystem in ("conan", "vcpkg")}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ecosystem", choices=RESOLVERS)
    parser.add_argument("requirements", type=Path, help="JSON object of reviewed package constraints")
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--reviewed-local-cache", action="store_true", required=True)
    parser.add_argument("--cargo-root-manifest", type=Path)
    args = parser.parse_args()
    try:
        manifest = None
        if args.cargo_root_manifest is not None:
            require(args.cargo_root_manifest.is_file() and args.cargo_root_manifest.stat().st_size <= 1024*1024, "invalid Cargo root manifest file")
            manifest = args.cargo_root_manifest.read_bytes().decode("utf-8")
        report = resolve(args.ecosystem, read_json(args.requirements), args.cache, manifest)
        print(json.dumps(report, indent=2, sort_keys=True))
        return 0
    except NativeResolutionConflict as exc:
        print(f"dependency resolution conflict: {exc}", file=sys.stderr)
        return 1
    except (ValueError, RuntimeError, OSError, KeyError, zipfile.BadZipFile, subprocess.TimeoutExpired) as exc:
        print(f"dependency resolution refused: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
