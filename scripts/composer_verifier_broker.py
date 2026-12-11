#!/usr/bin/env python3
"""Scoped Unix-socket launcher for the bounded reviewed Rust engine acceptance.

Not a generic Docker proxy. The engine decides assembly; the trusted launcher
only admits fixed verifier commands in a dedicated job directory.
"""
import json
import os
from pathlib import Path
import re
import socket
import socketserver
import signal
import subprocess
import sys
import uuid

MAX_REQUEST = 256 * 1024
MAX_REPLY = 2 * 1024 * 1024
DIGEST = re.compile(r"sha256:[0-9a-f]{64}")
NAME = re.compile(r"composer-verify-[0-9a-f]{32}")
RUNTIME_NAME = re.compile(r"composer-combined-[0-9a-f]{32}")
REGISTRY_STAGE = "set -eu; mkdir -p /tmp/cargo/registry; for d in cache index; do if [ -d /registry-input/$d ]; then cp -R /registry-input/$d /tmp/cargo/registry/; fi; done; "
SCRIPTS = {
    "set -eu; cp -R /input/. /work/; cargo generate-lockfile --offline; cp Cargo.lock /results/Cargo.lock",
    "set -eu; cp -R /input/. /work/; cargo tree --offline --depth 2; cp Cargo.lock /results/Cargo.lock",
    "set -eu; cp -R /input/. /work/; cargo check --locked --offline --all-targets; cp Cargo.lock /results/Cargo.lock",
    "set -eu; cp -R /input/. /work/; cargo test --locked --offline --all-targets; cargo tree --locked --offline --depth 2; cp Cargo.lock /results/Cargo.lock",
}
RUNTIME = """set -eu; cp -R /input/. /work/; cargo test --locked --offline --all-targets --quiet --config 'source.crates-io.replace-with="reviewed"' --config 'source.reviewed.directory="/vendor"' >&2; cargo run --locked --offline --quiet --config 'source.crates-io.replace-with="reviewed"' --config 'source.reviewed.directory="/vendor"'"""

class Rejected(ValueError):
    pass

def require(condition, message):
    if not condition:
        raise Rejected(message)

class Policy:
    def __init__(self, root, verifier, engine, uid, gid):
        self.root = Path(root).resolve(strict=True)
        self.verifier, self.engine = verifier, engine
        self.user = f"{uid}:{gid}"
        require(DIGEST.fullmatch(verifier) and DIGEST.fullmatch(engine), "exact image IDs required")
        require(uid > 0 and gid > 0, "non-root user required")
        self.active = set()
        self.session = uuid.uuid4().hex

    def mount(self, value, target, readonly):
        match = re.fullmatch(r"type=bind,source=([^,]+),target=([^,]+)(,readonly)?", value)
        require(match is not None and match[2] == target and bool(match[3]) == readonly,
                "invalid mount format or permissions")
        path = Path(match[1])
        require(path.is_absolute() and path.is_dir() and path.resolve(strict=True) == path,
                "mount must be canonical directory")
        require(path != self.root and path.is_relative_to(self.root), "mount outside dedicated job")
        require(not path.is_symlink(), "symlink mount rejected")
        # No broad job mount, no broker socket, no credentials.
        if target == "/registry-input":
            require(path == self.root / "cargo" / "registry", "unexpected registry path")
        elif target == "/input":
            require(path.name == "assembled" or re.fullmatch(r"\.composer-upstream-[0-9a-f-]+\.tmp", path.name),
                    "unexpected input directory")
        elif target == "/results":
            require(re.fullmatch(r"\.composer-upstream-results-[0-9a-f-]+\.tmp", path.name),
                    "unexpected result directory")
        elif target == "/vendor":
            require(path.parent == self.root and path.name.startswith("composer-runtime-vendor-"),
                    "unexpected vendor directory")
        return value

    def authorize(self, args, stdin):
        require(isinstance(args,list) and len(args)<=80 and all(isinstance(x,str) and len(x)<=8192 for x in args),
                "invalid argv")
        require(isinstance(stdin,str) and len(stdin.encode())<=32768, "invalid input")
        if args[:3] == ["image","inspect","--format"] and len(args)==5 and args[3]=="{{.Id}}":
            require(not stdin, "unexpected stdin")
            names={"rust:1.99-slim":self.verifier,"composer-engine:acceptance":self.engine}
            require(args[4] in names,"image not approved")
            return None, names[args[4]]+"\n"
        if len(args)==4 and args[:3]==["inspect","--format","{{.State.Status}} {{.State.ExitCode}}"]:
            require(args[3] in self.active and not stdin,"unknown worker")
            return args,None
        if len(args)==4 and args[:3]==["logs","--tail","120"]:
            require(args[3] in self.active and not stdin,"unknown worker")
            return args,None
        if len(args)==3 and args[:2]==["rm","-f"]:
            require(args[2] in self.active and not stdin,"unknown worker")
            return args,None
        if args[:2]==["run","--detach"]:
            require(not stdin,"unexpected stdin")
            require(len(args)>8 and NAME.fullmatch(args[4]),"invalid verifier name")
            name=args[4]
            prefix=["run","--detach","--pull=never","--name",name,
                    "--network=none","--ipc=none","--ulimit=nofile=1024:1024",
                    "--read-only","--cap-drop=ALL","--security-opt=no-new-privileges",
                    "--pids-limit=64","--memory=1024m","--cpus=1","--user",self.user,
                    "--workdir=/work","--tmpfs=/tmp:rw,nosuid,nodev,mode=1777,size=256m",
                    "--tmpfs=/work:rw,nosuid,nodev,exec,mode=1777,size=1024m",
                    "--log-driver=local","--log-opt=max-size=5m","--log-opt=max-file=2",
                    "--env=CARGO_HOME=/tmp/cargo","--env=CARGO_NET_OFFLINE=true",
                    "--env=CARGO_BUILD_JOBS=1","--env=RUSTFLAGS=-C debuginfo=0"]
            n=len(prefix)
            require(args[:n]==prefix and len(args)==n+11,"unexpected verifier flags")
            require(args[n:n+1]==["--mount"] and args[n+2:n+3]==["--mount"] and args[n+4:n+5]==["--mount"],
                    "expected three restricted mounts")
            self.mount(args[n+1],"/input",True)
            self.mount(args[n+3],"/results",False)
            self.mount(args[n+5],"/registry-input",True)
            require(args[n+6:n+10]==["--entrypoint","sh",self.verifier,"-c"] and args[-1] in {REGISTRY_STAGE + script for script in SCRIPTS},
                    "unexpected verifier program")
        elif args[:3]==["run","--rm","-i"]:
            require(len(args)>6 and RUNTIME_NAME.fullmatch(args[5]),"invalid runtime name")
            name=args[5]
            prefix=["run","--rm","-i","--pull=never","--name",name,"--network=none",
                    "--ipc=none","--read-only","--cap-drop=ALL","--security-opt=no-new-privileges",
                    "--pids-limit=128","--memory=1536m","--cpus=2","--user","65534:65534",
                    "--tmpfs","/tmp:rw,nosuid,nodev,mode=1777,size=128m",
                    "--tmpfs","/work:rw,nosuid,nodev,exec,mode=1777,size=1024m"]
            n=len(prefix)
            require(args[:n]==prefix and len(args)==n+17,"unexpected runtime flags")
            require(args[n]=="--mount" and args[n+2]=="--mount","expected runtime mounts")
            self.mount(args[n+1],"/input",True)
            self.mount(args[n+3],"/vendor",True)
            require(args[n+4:]==["--env","CARGO_HOME=/tmp/cargo","--env","CARGO_NET_OFFLINE=true",
                                "--env","CARGO_BUILD_JOBS=1","--workdir","/work",
                                "--entrypoint","sh",self.engine,"-c",RUNTIME],
                    "unexpected runtime program")
        else:
            raise Rejected("unsupported Docker operation")
        require(name not in self.active and len(self.active)<4,"worker name or budget exceeded")
        self.active.add(name)
        return args,None

    def owned_id(self, name):
        # A rejected Docker launch can collide with an unrelated container.
        # Never inspect logs or remove by caller-supplied name alone. Resolve
        # our private session label to an immutable container ID first.
        p = subprocess.run(
            ["docker","inspect","--format",'{{.Id}} {{index .Config.Labels "com.composer.verifier.session"}}',name],
            text=True,capture_output=True,timeout=15,
        )
        fields = p.stdout.strip().split()
        if p.returncode or len(fields)!=2 or not re.fullmatch(r"[0-9a-f]{64}",fields[0]) or fields[1]!=self.session:
            return None
        return fields[0]

    def cleanup_worker(self, name):
        owned = self.owned_id(name)
        if owned is not None:
            subprocess.run(["docker","rm","-f",owned],capture_output=True,timeout=15)
        self.active.discard(name)

    def dispatch(self, args, stdin):
        command, immediate=self.authorize(args,stdin)
        if command is None:
            return {"code":0,"stdout":immediate,"stderr":""}
        original = command
        if command[0]=="run":
            command = [command[0],"--label=com.composer.verifier.session="+self.session,*command[1:]]
        else:
            owned = self.owned_id(command[-1])
            if owned is None:
                if command[:2]==["rm","-f"]:
                    self.active.discard(command[-1])
                raise Rejected("worker ownership not established")
            command = [*command[:-1],owned]
        try:
            p=subprocess.run(["docker",*command],input=stdin,text=True,capture_output=True,timeout=200)
            require(len(p.stdout.encode())+len(p.stderr.encode())<MAX_REPLY//2,"worker output exceeds bound")
            return {"code":p.returncode,"stdout":p.stdout,"stderr":p.stderr}
        finally:
            if original[:2]==["rm","-f"]:
                self.active.discard(original[-1])

class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        self.connection.settimeout(210)
        try:
            raw=self.rfile.readline(MAX_REQUEST+1)
            require(len(raw)<=MAX_REQUEST and raw.endswith(b"\n"),"invalid request size")
            request=json.loads(raw)
            require(isinstance(request,dict) and set(request)=={"args","stdin"},"invalid request fields")
            response=self.server.policy.dispatch(request["args"],request["stdin"])
        except (ValueError,OSError,subprocess.SubprocessError,TypeError) as e:
            response={"code":1,"stdout":"","stderr":f"restricted verifier: {e}\n"}
        self.wfile.write(json.dumps(response).encode()+b"\n")

def serve(path, root, verifier, engine):
    require(os.getuid()>0 and os.getgid()>0,"broker must run non-root")
    policy=Policy(root,verifier,engine,os.getuid(),os.getgid())
    old=os.umask(0o077)
    def terminate(_signum, _frame):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, terminate)
    try:
        with socketserver.UnixStreamServer(path,Handler) as server:
            server.policy=policy
            print("READY",flush=True)
            server.serve_forever()
    finally:
        os.umask(old)
        for name in list(policy.active):
            policy.cleanup_worker(name)
        Path(path).unlink(missing_ok=True)

def client():
    stdin=sys.stdin.read(32769) if sys.argv[1:4]==["run","--rm","-i"] else ""
    request=json.dumps({"args":sys.argv[1:],"stdin":stdin}).encode()+b"\n"
    require(len(request)<=MAX_REQUEST,"request too large")
    with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as conn:
        conn.settimeout(215)
        conn.connect(os.environ["COMPOSER_VERIFIER_SOCKET"])
        conn.sendall(request)
        with conn.makefile("rb") as f:
            raw=f.readline(MAX_REPLY+1)
    require(len(raw)<=MAX_REPLY,"reply too large")
    result=json.loads(raw)
    sys.stdout.write(result["stdout"])
    sys.stderr.write(result["stderr"])
    sys.exit(result["code"])

if __name__=="__main__":
    if Path(sys.argv[0]).name=="docker":
        client()
    else:
        require(len(sys.argv)==5,"usage: broker SOCKET JOB_ROOT VERIFIER_ID ENGINE_ID")
        serve(*sys.argv[1:])
