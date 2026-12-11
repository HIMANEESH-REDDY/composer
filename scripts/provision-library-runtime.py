"""Offline, reviewed package-cache provisioning for Composer library adapters.

Returns a local immutable image ID for the existing isolated graph runtime.
Does not approve upstream source or infer behavior from package installation.
"""
import argparse
import importlib.util
import json
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import uuid
import os

RESOLVER=Path(__file__).resolve().with_name("resolve-native-dependencies.py")
spec=importlib.util.spec_from_file_location("native_resolver",RESOLVER)
resolver=importlib.util.module_from_spec(spec)
spec.loader.exec_module(resolver)
IMAGE=re.compile(r"sha256:[0-9a-f]{64}")

def require(condition,message):
    if not condition:
        raise ValueError(message)

def docker(*args,timeout=180):
    result=subprocess.run(["docker",*map(str,args)],capture_output=True,text=True,
                          encoding="utf-8",errors="replace",timeout=timeout)
    require(result.returncode==0,f"Docker {args[0]} failed: {result.stderr[-1500:]} {result.stdout[-800:]}")
    require(len(result.stdout)<=8*1024*1024,"oversized Docker response")
    return result.stdout.strip()

def regular(path,directory=False):
    s=path.lstat()
    return (stat.S_ISDIR(s.st_mode) if directory else stat.S_ISREG(s.st_mode)) and not (getattr(s,"st_file_attributes",0)&0x400)

def copy_cache(source,dest):
    require(regular(source,True),"reviewed cache directory required")
    count=total=0
    for base,dirs,files in os.walk(source,followlinks=False):
        base=Path(base)
        target=dest/base.relative_to(source)
        target.mkdir(parents=True,exist_ok=True)
        for name in dirs:
            require(regular(base/name,True),"linked cache directory refused")
        for name in files:
            f=base/name
            require(regular(f),"linked cache file refused")
            count+=1
            total+=f.stat().st_size
            require(count<=12000 and total<=256*1024*1024,"cache exceeds budget")
            shutil.copyfile(f,target/name)
    require(count>0,"empty cache")

PY_INSTALL=r'''import importlib.util,json,pathlib,re,subprocess,sys
from pathlib import Path
s=importlib.util.spec_from_file_location("resolver","/review/resolve-native-dependencies.py")
r=importlib.util.module_from_spec(s);s.loader.exec_module(r)
report=r.resolve("python",json.loads(Path("/review/requirements.json").read_text()),Path("/review/cache"))
target=Path("/opt/composer-deps/python")
target.mkdir(parents=True,exist_ok=False)
lines=[]
for row in report["packages"]:
    name,version,digest=row["name"],row["version"],row["sha256"]
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,127}",name) or not re.fullmatch(r"[A-Za-z0-9.+!-]+",version) or not re.fullmatch(r"[0-9a-f]{64}",digest):
        raise ValueError("invalid pinned wheel identity")
    lines.append(f"{name}=={version} --hash=sha256:{digest}")
lock=target.parent/"requirements.lock"
lock.write_text("\n".join(lines)+"\n")
subprocess.run([sys.executable,"-I","-m","pip","--isolated","install","--no-index","--no-deps","--only-binary=:all:","--require-hashes","--no-cache-dir","--no-compile","--ignore-installed","--find-links","/review/cache","--target",str(target),"-r",str(lock)],check=True,stdout=sys.stderr,timeout=120)
(target.parent/"resolution.json").write_text(json.dumps(report,sort_keys=True))
print(json.dumps(report))
'''
NPM_INSTALL=r'''set -eu
test ! -e /opt/composer-deps
mkdir -p /opt/composer-deps /tmp/composer-npm-cache /tmp/composer-npm-home
cp -R /review/cache/. /tmp/composer-npm-cache/
cp /review/package.json /review/package-lock.json /review/resolution.json /opt/composer-deps/
cd /opt/composer-deps
export HOME=/tmp/composer-npm-home NPM_CONFIG_USERCONFIG=/tmp/composer-npm-home/user.npmrc NPM_CONFIG_GLOBALCONFIG=/tmp/composer-npm-home/global.npmrc
export GIT_ALLOW_PROTOCOL='' GIT_TERMINAL_PROMPT=0
npm ci --offline --ignore-scripts --no-audit --no-fund --registry=https://registry.npmjs.org/ --cache /tmp/composer-npm-cache
rm -rf /tmp/composer-npm-cache /tmp/composer-npm-home
'''

def provision(ecosystem,requirements,cache,base_image):
    require(ecosystem in ("python","npm"),"unsupported runtime")
    resolver.validate(ecosystem,requirements)
    require(IMAGE.fullmatch(base_image),"immutable local base image ID required")
    require(docker("image","inspect",base_image,"--format","{{.Id}}")==base_image,"base image identity mismatch")
    name="composer-deps-"+uuid.uuid4().hex
    report=None
    with tempfile.TemporaryDirectory(prefix="composer-deps-") as tmp:
        stage=Path(tmp)
        copy_cache(cache,stage/"cache")
        if ecosystem=="python":
            shutil.copyfile(RESOLVER,stage/RESOLVER.name)
            (stage/"requirements.json").write_text(json.dumps(requirements),encoding="utf-8")
            (stage/"install.py").write_text(PY_INSTALL,encoding="utf-8")
            command=["python3","-I","/review/install.py"]
            environment="PYTHONPATH=/opt/composer-deps/python"
        else:
            report=resolver.resolve("npm",requirements,stage/"cache")
            lock=report["evidence"]["lock"]
            (stage/"package-lock.json").write_text(json.dumps(lock),encoding="utf-8")
            (stage/"package.json").write_text(json.dumps({"name":"composer-resolution","version":"0.0.0","private":True,"dependencies":requirements}),encoding="utf-8")
            (stage/"resolution.json").write_text(json.dumps(report),encoding="utf-8")
            (stage/"install.sh").write_text(NPM_INSTALL,encoding="utf-8",newline="\n")
            command=["sh","/review/install.sh"]
            environment="NODE_PATH=/opt/composer-deps/node_modules"
        require("," not in str(stage),"unsupported staging path")
        try:
            docker("create","--name",name,"--pull=never","--network=none","--ipc=none",
                   "--cap-drop=ALL","--security-opt=no-new-privileges","--pids-limit=64",
                   "--memory=512m","--cpus=1","--user","0:0",
                   "--mount",f"type=bind,source={stage},target=/review,readonly",
                   "--env","PIP_CONFIG_FILE=/dev/null","--env","PIP_DISABLE_PIP_VERSION_CHECK=1",
                   "--entrypoint",command[0],base_image,*command[1:])
            require(docker("inspect",name,"--format","{{.HostConfig.NetworkMode}}")=="none","provisioner network isolation missing")
            output=docker("start","-a",name,timeout=240)
            require(docker("inspect",name,"--format","{{.State.ExitCode}}")=="0","dependency installation failed")
            if ecosystem=="python":
                report=json.loads(output.splitlines()[-1])
            require(report and report.get("resolution_only") is True and report["package_count"]>0,"resolution evidence missing")
            runtime=docker("commit","--change",f"ENV {environment}",name)
            require(IMAGE.fullmatch(runtime) and docker("image","inspect",runtime,"--format","{{.Id}}")==runtime,"runtime identity mismatch")
            return {"schema_version":1,"ecosystem":ecosystem,"base_image_id":base_image,
                    "runtime_image_id":runtime,"resolution":report,"installation_exit_code":0,
                    "network_disabled_during_installation":True,
                    "behavior_verified":False,"source_license_review_required":True,
                    "adapter_runtime_field":"python_image_id" if ecosystem=="python" else "node_image_id",
                    "scope":"reviewed offline wheel/hash or npm lock installation; npm CommonJS NODE_PATH only"}
        finally:
            subprocess.run(["docker","rm","-f",name],capture_output=True,timeout=30)

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("ecosystem",choices=["python","npm"])
    p.add_argument("requirements",type=Path)
    p.add_argument("--cache",required=True,type=Path)
    p.add_argument("--base-image-id",required=True)
    p.add_argument("--reviewed-local-cache",required=True,action="store_true")
    args=p.parse_args()
    try:
        result=provision(args.ecosystem,resolver.read_json(args.requirements),args.cache,args.base_image_id)
        print(json.dumps(result,indent=2,sort_keys=True))
        return 0
    except (ValueError,RuntimeError,OSError,KeyError,subprocess.TimeoutExpired) as e:
        print(f"runtime provisioning refused: {e}",file=sys.stderr)
        return 1
if __name__=="__main__":
    raise SystemExit(main())
