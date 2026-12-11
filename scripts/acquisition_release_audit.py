"""Bounded metadata-only review of exact public release pins.

No archive extraction, package installation, subprocesses, imports of candidate
code, or execution authorization. A matching archive does not prove behavior.
"""
import base64
import concurrent.futures
import hashlib
import gzip
import io
import json
import pathlib
import re
import sys
import tarfile
import time
import urllib.parse
import urllib.request
import unittest

MAX_ARCHIVE = 2 * 1024 * 1024
MAX_MEMBER = 256 * 1024
MAX_TOTAL = 4 * 1024 * 1024
MAX_FILES = 96
REPO = re.compile(r"https://github\.com/([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)\.git")
PIN = re.compile(r"[0-9a-f]{40}")
PATH = re.compile(r"[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*")
RELEASE = re.compile(r"(npm|PyPI) ((?:@[a-z0-9_.-]+/)?[a-z0-9_.-]+)@([A-Za-z0-9.+-]{1,64}) \(release source pin; archive equivalence unverified\):")

def digest(raw):
    return hashlib.sha256(raw).hexdigest()

def safe_path(path):
    return bool(PATH.fullmatch(path)) and all(part not in (".", "..") for part in path.split("/"))

def fetch(url, host, limit, deadline):
    left = deadline - time.monotonic()
    if left <= 0:
        raise TimeoutError("audit deadline")
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme != "https" or parsed.netloc != host or parsed.username:
        raise ValueError("unexpected URL")
    request = urllib.request.Request(url, headers={"User-Agent": "Composer-static-review"})
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            raise ValueError("redirect refused")
    with urllib.request.build_opener(NoRedirect()).open(request, timeout=min(5,left)) as response:
        actual = urllib.parse.urlparse(response.geturl())
        if actual.scheme != "https" or actual.netloc != host:
            raise ValueError("unexpected redirect")
        raw = response.read(limit + 1)
    if len(raw) > limit:
        raise ValueError("response byte bound")
    return raw

def archive_members(raw, npm):
    """Inspect regular files only, without extraction or following links."""
    files, seen, total, roots = {}, set(), 0, set()
    with gzip.GzipFile(fileobj=io.BytesIO(raw)) as gz:
        expanded=gz.read(MAX_TOTAL+512*1024+1)
    if len(expanded)>MAX_TOTAL+512*1024:
        raise ValueError("archive expansion bound")
    with tarfile.open(fileobj=io.BytesIO(expanded), mode="r:") as tf:
        for index, member in enumerate(tf):
            if index>=MAX_FILES*2:
                raise ValueError("archive header bound")
            name = member.name.rstrip("/")
            if not safe_path(name):
                raise ValueError("unsafe member path")
            root, sep, rel = name.partition("/")
            roots.add(root)
            if len(roots) > 1 or (npm and root != "package"):
                raise ValueError("unexpected archive root")
            if member.isdir():
                continue
            if not sep or not member.isfile() or rel.lower() in seen:
                raise ValueError("nonregular or duplicate archive member")
            seen.add(rel.lower())
            total += member.size
            if len(seen) > MAX_FILES or member.size > MAX_MEMBER or total > MAX_TOTAL:
                raise ValueError("archive expansion bound")
            data = tf.extractfile(member).read(MAX_MEMBER+1)
            if len(data) != member.size:
                raise ValueError("archive size mismatch")
            files[rel] = data
    if not files:
        raise ValueError("empty archive")
    return files

def compare_members(files, retrieve):
    rows=[]
    for path, raw in sorted(files.items()):
        row={"path":path,"archive_sha256":digest(raw),"same_bytes":False}
        try:
            source=retrieve(path)
            row.update(pinned_sha256=digest(source),same_bytes=raw==source)
        except Exception as error:
            row["blocker"]=type(error).__name__
        rows.append(row)
    return rows

def manifest_dependencies(raw):
    m=json.loads(raw)
    groups={}
    for key in ("dependencies","optionalDependencies","peerDependencies","bundledDependencies","bundleDependencies"):
        value=m.get(key,{})
        if not isinstance(value,(dict,list)):
            raise ValueError("invalid dependency declaration")
        if value:
            groups[key]=value
    return groups

def exact_npm_lock_plan(manifest, lock):
    """Fail closed for unsupported npm lock structures/ranges/peers.
    This is an archive verification plan, not execution/security approval.
    """
    if lock.get("lockfileVersion") not in (2,3):
        raise ValueError("unsupported npm lock format")
    packages=lock.get("packages")
    if not isinstance(packages,dict) or len(packages)>33 or "" not in packages:
        raise ValueError("lock package bound or root absent")
    if manifest_dependencies(json.dumps(manifest).encode())!=manifest_dependencies(json.dumps(packages[""]).encode()):
        raise ValueError("lock root dependency mismatch")
    plan={}
    for path, record in packages.items():
        if not path or record.get("dev"):
            continue
        # Only root node_modules layout, no links, workspaces, or nested versions.
        match=re.fullmatch(r"node_modules/((?:@[a-z0-9_.-]+/)?[a-z0-9_.-]+)",path)
        if not match or record.get("link") or record.get("inBundle"):
            raise ValueError("unsupported lock layout")
        name=match.group(1)
        version=record.get("version","")
        integrity=record.get("integrity","")
        if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?",version) or not re.fullmatch(r"sha512-[A-Za-z0-9+/]{86}==",integrity):
            raise ValueError("missing exact lock identity")
        if record.get("hasInstallScript"):
            raise ValueError("install lifecycle script")
        plan[name]=record
    for record in [manifest,*plan.values()]:
        if any(record.get(k) for k in ("optionalDependencies","peerDependencies","bundledDependencies","bundleDependencies")):
            raise ValueError("unsupported conditional or bundled dependency")
        for name,version in record.get("dependencies",{}).items():
            if name not in plan or plan[name]["version"]!=version:
                raise ValueError("unverified exact dependency edge")
    return plan

def review_exact_npm_closure(manifest, lock, deadline, keep):
    plan=exact_npm_lock_plan(manifest,lock)
    rows=[]
    for name,record in sorted(plan.items()):
        version=record["version"]
        raw=fetch(f"https://registry.npmjs.org/{urllib.parse.quote(name,safe='')}/{version}","registry.npmjs.org",MAX_MEMBER,deadline)
        meta=json.loads(raw)
        if meta.get("name")!=name or meta.get("version")!=version:
            raise ValueError("dependency registry identity mismatch")
        url=meta["dist"]["tarball"]
        expected_path=f"/{name}/-/{name.split('/')[-1]}-{version}.tgz"
        if urllib.parse.urlparse(url).path!=expected_path or url!=record.get("resolved") or meta["dist"]["integrity"]!=record["integrity"]:
            raise ValueError("dependency archive identity mismatch")
        archive=fetch(url,"registry.npmjs.org",MAX_ARCHIVE,deadline)
        if "sha512-"+base64.b64encode(hashlib.sha512(archive).digest()).decode()!=record["integrity"]:
            raise ValueError("dependency archive digest mismatch")
        files=archive_members(archive,True)
        published=json.loads(files["package.json"])
        if published.get("name")!=name or published.get("version")!=version or manifest_dependencies(files["package.json"])!=manifest_dependencies(json.dumps(record).encode()):
            raise ValueError("published dependency graph mismatch")
        if any(k in published.get("scripts",{}) for k in ("preinstall","install","postinstall")):
            raise ValueError("dependency lifecycle script")
        rows.append({"name":name,"version":version,"archive":keep("dependency.tgz",archive),"metadata":keep("dependency.json",raw),"license_declared":published.get("license"),"advisory_review_complete":False})
    return {"status":"exact_registry_archive_graph_verified","dependencies":rows,"full_dependency_closure_verified":False,"limitations":"Archive graph only; local imports, advisories, notices and source equivalence remain separate."}

def audit(candidate, directory, deadline):
    repo=REPO.fullmatch(candidate["repository"])
    pin=candidate["commit"]
    entry=candidate["entrypoint"]
    if not repo or not PIN.fullmatch(pin) or not safe_path(entry):
        raise ValueError("unsafe candidate identity")
    repo=repo.group(1)
    if not safe_path(repo):
        raise ValueError("unsafe repository")
    row={"repository":candidate["repository"],"commit":pin,"entrypoint":entry,"slot":candidate["slot"],
         "qualified":False,"archive_equivalence_verified":False,"full_dependency_closure_verified":False,"security_qualified":False}
    def keep(label, raw):
        dest=directory/(digest(raw)+"-"+label)
        if not dest.exists():
            try:
                with dest.open("xb") as f:f.write(raw)
            except FileExistsError:
                pass
        if dest.read_bytes()!=raw:
            raise ValueError("retained evidence mismatch")
        return {"file":dest.name,"sha256":digest(raw),"bytes":len(raw)}
    def source(path):
        if not safe_path(path):raise ValueError("unsafe source path")
        return fetch(f"https://raw.githubusercontent.com/{repo}/{pin}/{path}","raw.githubusercontent.com",MAX_MEMBER,deadline)
    try:
        row["entrypoint_evidence"]=keep("source.bin",source(entry))
        for path in ("LICENSE","LICENSE.md","LICENSE.txt","license","COPYING"):
            try:
                row["license_evidence"]=dict(keep("license.bin",source(path)),path=path)
                break
            except Exception:
                continue
        manifest="package.json" if candidate["language"]=="JavaScript" else "pyproject.toml"
        try:
            manifest_raw=source(manifest)
            row["manifest"]=keep("manifest.bin",manifest_raw)
            if manifest=="package.json":
                row["runtime_dependency_declarations"]=manifest_dependencies(manifest_raw)
                try:
                    root=json.loads(manifest_raw)
                    if row["runtime_dependency_declarations"]:
                        lock=source("package-lock.json")
                        row["lockfile"]=keep("package-lock.json",lock)
                        row["dependency_archive_graph"]=review_exact_npm_closure(root,json.loads(lock),deadline,keep)
                    else:
                        row["dependency_archive_graph"]={"status":"no_declared_runtime_dependencies","dependencies":[],"full_dependency_closure_verified":False}
                except Exception as error:
                    row["dependency_archive_graph"]={"status":"blocked","reason":type(error).__name__+":"+str(error),"full_dependency_closure_verified":False}

            else:
                import tomllib
                project=tomllib.loads(manifest_raw.decode("utf8")).get("project",{})
                row["runtime_dependency_declarations"]={"dependencies":project.get("dependencies",[]),"dynamic":project.get("dynamic",[])}
        except Exception as error:
            row["manifest_blocker"]=type(error).__name__
        release=RELEASE.match(candidate.get("description",""))
        if not release:
            row["archive_blocker"]="no exact registry release identity"
            return row
        ecosystem,name,version=release.groups()
        if ecosystem=="npm":
            key=urllib.parse.quote(name,safe="")
            raw=fetch(f"https://registry.npmjs.org/{key}/{version}","registry.npmjs.org",MAX_MEMBER,deadline)
            m=json.loads(raw)
            if m.get("name")!=name or m.get("version")!=version:
                raise ValueError("registry identity mismatch")
            url=m["dist"]["tarball"]
            urlpath=urllib.parse.urlparse(url).path
            if urlpath!=f"/{name}/-/{name.split('/')[-1]}-{version}.tgz":
                raise ValueError("unexpected npm archive path")
            archive=fetch(url,"registry.npmjs.org",MAX_ARCHIVE,deadline)
            if "sha512-"+base64.b64encode(hashlib.sha512(archive).digest()).decode()!=m["dist"]["integrity"]:
                raise ValueError("registry integrity mismatch")
            pin_matches=m.get("gitHead")==pin
            row["registry_git_head_matches"]=pin_matches
            row["registry_license_matches"]=m.get("license")==candidate["declared_license"]
        else:
            raw=fetch(f"https://pypi.org/pypi/{name}/{version}/json","pypi.org",MAX_MEMBER,deadline)
            m=json.loads(raw)
            if m["info"]["name"].lower().replace("_","-")!=name.lower().replace("_","-") or m["info"]["version"]!=version:
                raise ValueError("PyPI release mismatch")
            sdists=[x for x in m["urls"] if x.get("packagetype")=="sdist" and x["filename"].endswith(".tar.gz")]
            if len(sdists)!=1:raise ValueError("unique source archive unavailable")
            archive=fetch(sdists[0]["url"],"files.pythonhosted.org",MAX_ARCHIVE,deadline)
            if digest(archive)!=sdists[0]["digests"]["sha256"]:raise ValueError("registry digest mismatch")
            # PyPI metadata has no gitHead binding. A tag hint cannot establish it.
            pin_matches=False
            row["registry_git_head_matches"]=False
        row["registry_metadata"]=keep("registry.json",raw)
        row["archive"]=keep("release.tgz",archive)
        row["registry_archive_integrity_verified"]=True
        members=archive_members(archive,ecosystem=="npm")
        compared=compare_members(members,source)
        row["archive_member_comparisons"]=compared
        row["archive_equivalence_verified"]=pin_matches and all(x["same_bytes"] for x in compared) and entry in members
        if ecosystem=="npm" and "package.json" in members:
            row["published_dependency_declarations"]=manifest_dependencies(members["package.json"])
    except Exception as error:
        row["blocker"]=type(error).__name__+":"+str(error)
    return row

class Tests(unittest.TestCase):
    def make(self, rows):
        f=io.BytesIO()
        with tarfile.open(fileobj=f,mode="w:gz") as t:
            for name,raw in rows:
                member=tarfile.TarInfo(name);member.size=len(raw);t.addfile(member,io.BytesIO(raw))
        return f.getvalue()
    def test_archive_identity_requires_exact_bytes(self):
        files=archive_members(self.make([("package/index.js",b"first-party fixture")]),True)
        self.assertTrue(compare_members(files,lambda _:b"first-party fixture")[0]["same_bytes"])
        self.assertFalse(compare_members(files,lambda _:b"different")[0]["same_bytes"])
    def test_unsafe_paths_and_duplicate_members_are_refused(self):
        for rows in [[("package/../outside",b"x")],[("package/a.js",b"x"),("package/A.js",b"y")]]:
            with self.assertRaises(ValueError):archive_members(self.make(rows),True)
    def test_exact_lock_rejects_unproven_edges(self):
        root={"dependencies":{"sample":"1.0.0"}}
        record={"version":"1.0.0","integrity":"sha512-"+base64.b64encode(bytes(64)).decode()}
        lock={"lockfileVersion":3,"packages":{"":root,"node_modules/sample":record}}
        self.assertEqual(set(exact_npm_lock_plan(root,lock)),{"sample"})
        root["dependencies"]["sample"]="^1.0.0"
        with self.assertRaises(ValueError):exact_npm_lock_plan(root,lock)
    def test_lock_rejects_nested_or_conditional_dependencies(self):
        root={"optionalDependencies":{"sample":"1.0.0"}}
        with self.assertRaises(ValueError):exact_npm_lock_plan(root,{"lockfileVersion":3,"packages":{"":root}})
    def test_optional_dependencies_are_not_ignored(self):
        self.assertEqual(manifest_dependencies(b'{"dependencies":{},"optionalDependencies":{"sample":"1.0.0"}}'),{"optionalDependencies":{"sample":"1.0.0"}})

def main():
    report=pathlib.Path(sys.argv[1]);out=pathlib.Path(sys.argv[2]);out.mkdir(exist_ok=False)
    data=json.loads(report.read_bytes())
    if not data.get("discovery_only") or data.get("execution_authorized") or data.get("behavior_verified"):raise ValueError("not metadata-only report")
    candidates=[dict(c,slot=s["slot"]) for s in data["slots"] for c in s["candidates"]]
    if len(candidates)>60:raise ValueError("candidate audit bound")
    deadline=time.monotonic()+120
    rows=[]
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as ex:
        for future in concurrent.futures.as_completed([ex.submit(audit,c,out,deadline) for c in candidates]):
            rows.append(future.result())
    result={"report_sha256":digest(report.read_bytes()),"rows":rows,"qualified_components":0,"candidate_code_executed":False,"limitations":"Static archive/source/manifest evidence; full transitive closure, behavioral and advisory qualification require independent review."}
    with (out/"review.json").open("x",encoding="utf8") as f:json.dump(result,f,indent=2)
    print("audited",len(rows),"archive_equivalence",sum(r["archive_equivalence_verified"] for r in rows))
if __name__=="__main__":
    if sys.argv[1:]==["--self-test"]:unittest.main(argv=[sys.argv[0]])
    else:main()
