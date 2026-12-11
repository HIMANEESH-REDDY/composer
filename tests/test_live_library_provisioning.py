"""Real public-package dependency provisioning diagnostic.

Acquisition uses only public PyPI/npm endpoints in disposable caches; no
package installation or lifecycle scripts run on the host. Actual dependency
installation and behavioral checks are in network-disabled containers.
"""
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from urllib.parse import urlsplit

SCRIPT=Path(__file__).resolve().parents[1]/"scripts"/"provision-library-runtime.py"
spec=importlib.util.spec_from_file_location("provisioner",SCRIPT)
p=importlib.util.module_from_spec(spec)
spec.loader.exec_module(p)
r=p.resolver

def npm_prefetch(root,cache,req):
    work=root/"npm-acquisition"
    work.mkdir()
    env=r.isolated_env(work)
    env.update(NPM_CONFIG_USERCONFIG=str(work/"home"/"user.npmrc"),
               NPM_CONFIG_GLOBALCONFIG=str(work/"home"/"global.npmrc"))
    (work/"package.json").write_text(json.dumps({"name":"composer-resolution","version":"0.0.0","private":True,"dependencies":req}),encoding="utf-8")
    common=["--ignore-scripts","--no-audit","--no-fund","--registry=https://registry.npmjs.org/","--cache",str(cache)]
    r.run(["npm","install","--package-lock-only",*common],work,env)
    lock=r.read_json(work/"package-lock.json")
    for path,row in lock["packages"].items():
        if not path:
            continue
        url=row.get("resolved","")
        u=urlsplit(url)
        if u.scheme!="https" or u.netloc!="registry.npmjs.org" or not re.fullmatch(r"/[A-Za-z0-9@._/-]+\.tgz",u.path) or u.query or u.fragment:
            raise ValueError("non-public registry artifact refused")
        if not re.fullmatch(r"sha(?:512|384|256|1)-[A-Za-z0-9+/=]+",row.get("integrity","")):
            raise ValueError("missing archive integrity")
        r.run(["npm","cache","add",url,*common],work,env)
    print("NPM_PUBLIC_LOCK",len(lock["packages"])-1,flush=True)

def run_case(image,entry,code,expected):
    raw=p.docker("run","--rm","--pull=never","--network=none","--ipc=none","--read-only",
                 "--cap-drop=ALL","--security-opt=no-new-privileges","--pids-limit=32","--memory=256m","--cpus=1",
                 "--user","65534:65534","--entrypoint",entry,image,"-c" if entry=="python3" else "-e",code)
    assert json.loads(raw)==expected,(raw,expected)

def main():
    images=[]
    try:
        with tempfile.TemporaryDirectory(prefix="composer-live-provision-") as tmp:
            root=Path(tmp)
            wheelhouse=root/"wheels"
            wheelhouse.mkdir()
            work=root/"python-acquisition"
            work.mkdir()
            env=r.isolated_env(work)
            req={"python-dateutil":"==2.9.0.post0"}
            r.run([sys.executable,"-I","-m","pip","--isolated","download","--only-binary=:all:",
                   "--index-url","https://pypi.org/simple","--no-cache-dir","--dest",str(wheelhouse),
                   "python-dateutil==2.9.0.post0"],work,env)
            print("PYTHON_WHEELS",sorted(w.name for w in wheelhouse.iterdir()),flush=True)
            py=p.provision("python",req,wheelhouse,p.docker("image","inspect","python:3.13-slim","--format","{{.Id}}"))
            images.append(py["runtime_image_id"])
            packages={x["name"].lower():x["version"] for x in py["resolution"]["packages"]}
            assert packages.get("python-dateutil")=="2.9.0.post0" and "six" in packages
            run_case(images[-1],"python3","import json;from dateutil.parser import isoparse;print(json.dumps(isoparse('2024-02-29T12:30:00Z').isoformat()))","2024-02-29T12:30:00+00:00")
            print("PASS PYTHON",json.dumps(py),flush=True)
            cache=root/"npm-cache"
            cache.mkdir()
            req={"wrap-ansi":"7.0.0","word-regex":"^0.1.0","is-odd":"^0.1.2"}
            npm_prefetch(root,cache,req)
            node=p.provision("npm",req,cache,p.docker("image","inspect","node:22-alpine","--format","{{.Id}}"))
            images.append(node["runtime_image_id"])
            assert node["resolution"]["package_count"]>=4
            run_case(images[-1],"node","const wrap=require('wrap-ansi');console.log(JSON.stringify(wrap('alpha beta gamma',10)))","alpha beta\ngamma")
            print("PASS NPM",json.dumps(node),flush=True)
            print("PASS TWO REAL TRANSITIVE INSTALLATIONS AND BEHAVIOR CHECKS",flush=True)
            return 0
    finally:
        # Keep images for integration acceptance; report only IDs, not credentials.
        print("PROVISIONED_RUNTIME_IDS",json.dumps(images),flush=True)

if __name__=="__main__":
    raise SystemExit(main())
