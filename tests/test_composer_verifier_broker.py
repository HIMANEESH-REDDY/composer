"""Exercise exact broker admission, with no Docker daemon needed."""
import pathlib
import sys
import tempfile
import unittest
from unittest.mock import patch
from subprocess import CompletedProcess

sys.path.insert(0,str(pathlib.Path(__file__).resolve().parents[1]/"scripts"))
from composer_verifier_broker import Policy, Rejected, RUNTIME, SCRIPTS, REGISTRY_STAGE

class BrokerPolicy(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root=pathlib.Path(self.tmp.name).resolve()
        self.stage=self.root/".composer-upstream-a1b2.tmp"
        self.results=self.root/".composer-upstream-results-a1b2.tmp"
        self.registry=self.root/"cargo"/"registry"
        self.vendor=self.root/"composer-runtime-vendor-test"
        self.bundle=self.root/"assembled"
        for p in (self.stage,self.results,self.registry,self.vendor,self.bundle):
            p.mkdir(parents=True)
        self.verifier="sha256:"+"a"*64
        self.engine="sha256:"+"b"*64
        self.policy=Policy(self.root,self.verifier,self.engine,1001,1001)
        self.name="composer-verify-"+"1"*32
        self.runtime_name="composer-combined-"+"2"*32

    def mount(self,path,target,readonly=True):
        return ["--mount",f"type=bind,source={path},target={target}"+(",readonly" if readonly else "")]

    def build(self,script=None):
        return ["run","--detach","--pull=never","--name",self.name,
                "--network=none","--ipc=none","--ulimit=nofile=1024:1024",
                "--read-only","--cap-drop=ALL","--security-opt=no-new-privileges",
                "--pids-limit=64","--memory=1024m","--cpus=1","--user","1001:1001",
                "--workdir=/work","--tmpfs=/tmp:rw,nosuid,nodev,mode=1777,size=256m",
                "--tmpfs=/work:rw,nosuid,nodev,exec,mode=1777,size=1024m",
                "--log-driver=local","--log-opt=max-size=5m","--log-opt=max-file=2",
                "--env=CARGO_HOME=/tmp/cargo","--env=CARGO_NET_OFFLINE=true",
                "--env=CARGO_BUILD_JOBS=1","--env=RUSTFLAGS=-C debuginfo=0",
                *self.mount(self.stage,"/input"),*self.mount(self.results,"/results",False),
                *self.mount(self.registry,"/registry-input"),
                "--entrypoint","sh",self.verifier,"-c",REGISTRY_STAGE + (script or sorted(SCRIPTS)[0])]

    def runtime(self):
        return ["run","--rm","-i","--pull=never","--name",self.runtime_name,
                "--network=none","--ipc=none","--read-only","--cap-drop=ALL",
                "--security-opt=no-new-privileges","--pids-limit=128","--memory=1536m","--cpus=2",
                "--user","65534:65534","--tmpfs","/tmp:rw,nosuid,nodev,mode=1777,size=128m",
                "--tmpfs","/work:rw,nosuid,nodev,exec,mode=1777,size=1024m",
                *self.mount(self.bundle,"/input"),*self.mount(self.vendor,"/vendor"),
                "--env","CARGO_HOME=/tmp/cargo","--env","CARGO_NET_OFFLINE=true",
                "--env","CARGO_BUILD_JOBS=1","--workdir","/work",
                "--entrypoint","sh",self.engine,"-c",RUNTIME]

    def reject(self,args,stdin=""):
        with self.assertRaises(Rejected):self.policy.authorize(args,stdin)

    def test_allowed_commands(self):
        for script in SCRIPTS:
            self.policy.active.clear()
            args=self.build(script)
            self.assertEqual(self.policy.authorize(args,""),(args,None))
            self.assertEqual(self.policy.authorize(["logs","--tail","120",self.name],"" )[0][-1],self.name)
            self.assertEqual(self.policy.authorize(["inspect","--format","{{.State.Status}} {{.State.ExitCode}}",self.name],"" )[0][-1],self.name)
            self.assertEqual(self.policy.authorize(["rm","-f",self.name],"" )[0][-1],self.name)
        args=self.runtime()
        self.assertEqual(self.policy.authorize(args,"abc\n"),(args,None))
        self.assertEqual(self.policy.authorize(["image","inspect","--format","{{.Id}}","rust:1.99-slim"],""),(None,self.verifier+"\n"))

    def test_privilege_and_network_controls(self):
        for old,new in [("--network=none","--network=host"),("--cap-drop=ALL","--privileged"),
                        ("--user","--pid=host"),("1001:1001","0:0"),("--read-only","--privileged"),
                        ("--pull=never","--pull=always"),("--memory=1024m","--memory=0")]:
            args=self.build()
            args[args.index(old)]=new
            self.reject(args)
        self.reject(self.build("echo unapproved"))
        args=self.runtime();args[-1]="echo unapproved";self.reject(args)
        self.reject(["exec","-it",self.name,"sh"])
        self.reject(["rm","-f","unrelated-container"])
        self.reject(["image","inspect","--format","{{.Id}}","unapproved:latest"])

    def test_registry_staging_policy(self):
        args=self.build()
        self.assertEqual(self.policy.authorize(args,""),(args,None))
        self.policy.active.clear()
        legacy=args.copy()
        legacy[-1]=legacy[-1].removeprefix(REGISTRY_STAGE)
        self.reject(legacy)
        modified=args.copy()
        modified[-1]=modified[-1].replace("cache index", "cache index src")
        self.reject(modified)
        modified=args.copy()
        modified[-1]+="; echo unexpected"
        self.reject(modified)
        i=next(i for i,a in enumerate(args) if "target=/registry-input" in a)
        for value in (
            args[i].replace("target=/registry-input","target=/tmp/cargo/registry"),
            args[i].removesuffix(",readonly"),
            args[i].replace(str(self.registry),str(self.vendor)),
        ):
            modified=args.copy()
            modified[i]=value
            self.reject(modified)
        self.assertEqual(self.policy.active,set())

    def test_collision_cannot_remove_unrelated_worker(self):
        self.policy.active.add(self.name)
        with patch("composer_verifier_broker.subprocess.run") as call:
            call.return_value=CompletedProcess([],0,"c"*64+" foreign-session\n","")
            with self.assertRaises(Rejected):
                self.policy.dispatch(["rm","-f",self.name],"")
            self.assertEqual(call.call_count,1)
            self.assertEqual(call.call_args.args[0][1],"inspect")
        self.policy.active.add(self.name)
        with patch("composer_verifier_broker.subprocess.run") as call:
            call.side_effect=[CompletedProcess([],0,"c"*64+" "+self.policy.session+"\n",""),
                              CompletedProcess([],0,"","")]
            self.policy.dispatch(["rm","-f",self.name],"")
            self.assertEqual(call.call_args.args[0],["docker","rm","-f","c"*64])

    def test_mount_controls(self):
        args=self.build()
        i=args.index("--mount")+1
        for path in (self.root,self.root.parent,self.registry):
            modified=args.copy();modified[i]=f"type=bind,source={path},target=/input,readonly"
            self.reject(modified)
        modified=args.copy();modified[i]=modified[i].removesuffix(",readonly");self.reject(modified)
        modified=args.copy();modified[i]=modified[i].replace("target=/input","target=/var/run/docker.sock");self.reject(modified)
        self.reject(args,"unexpected input")

if __name__=="__main__":
    unittest.main()
