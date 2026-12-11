"""Compiler-only regressions: no model or upstream execution required."""
import unittest
import subprocess
import tempfile
import json
import shutil
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"scripts"))
from compile_reviewed_transport import compile_transport,encode_record

def proof():
    def step(name,signature):
        return dict(alias=name,verification=dict(target_alias=name,target_signature=signature,offline_tests_passed=True,reviewed_archive_verified=True,strict_registry_closure={}))
    return dict(completed=True,integrations_verified=2,steps=[step("similarity","similarity(&str,&str)->f64"),step("checksum","checksum(&[u8])->u32")])
class Transport(unittest.TestCase):
    def test_generated_calls(self):
        source=compile_transport("archive_audit",proof(),{"similarity":{"field":"score","scale":1000},"checksum":{"field":"fingerprint"}})
        self.assertIn("archive_audit::similarity(arg_0.as_str(),arg_1.as_str())",source)
        self.assertIn("archive_audit::checksum(arg_2.as_bytes())",source)
    def test_missing_proof(self):
        p=proof();p["steps"][0]["verification"]["offline_tests_passed"]=False
        with self.assertRaises(ValueError):compile_transport("archive_audit",p,{"similarity":{"field":"score","scale":1000},"checksum":{"field":"fingerprint"}})
    def test_injection(self):
        p=proof();p["steps"][0]["verification"]["target_signature"]="similarity(&str)->f64;evil"
        with self.assertRaises(ValueError):compile_transport("archive_audit",p,{"similarity":{"field":"score","scale":1000},"checksum":{"field":"fingerprint"}})
    def test_missing_scale(self):
        with self.assertRaises(ValueError):compile_transport("archive_audit",proof(),{"similarity":{"field":"score"},"checksum":{"field":"fingerprint"}})
    @unittest.skipUnless(shutil.which("rustc"),"Rust compiler required")
    def test_compiled_transport(self):
        with tempfile.TemporaryDirectory(prefix="composer-transport-test-") as tmp:
            root=Path(tmp)
            lib=root/"lib.rs"
            lib.write_text('pub fn similarity(a:&str,b:&str)->f64 {if a==b {1.0} else {0.25}}\npub fn checksum(a:&[u8])->u32 {a.iter().map(|x|*x as u32).sum()}\n',encoding="utf-8")
            # These are deliberately simple independent fixture implementations,
            # not substitutes for upstream library acceptance.
            subprocess.run(["rustc","--crate-name","archive_audit","--crate-type","rlib",str(lib),"-o",str(root/"libarchive_audit.rlib")],check=True,timeout=30)
            main=root/"main.rs"
            main.write_text(compile_transport("archive_audit",proof(),{"similarity":{"field":"score","scale":1000},"checksum":{"field":"fingerprint"}}),encoding="utf-8")
            exe=root/"bridge.exe"
            subprocess.run(["rustc","--edition=2024",str(main),"--extern",f"archive_audit={root/'libarchive_audit.rlib'}","-o",str(exe)],check=True,timeout=30)
            result=subprocess.run([str(exe)],input=encode_record(["abc","abc","AZ"])+encode_record(["x","y",""]),capture_output=True,text=True,check=True,timeout=10)
            self.assertEqual([json.loads(line) for line in result.stdout.splitlines()],[{"score":1000,"fingerprint":155},{"score":250,"fingerprint":0}])
    def test_record(self):
        self.assertEqual(encode_record(["abc","","xyz"]),"abc\n\nxyz\n")
        with self.assertRaises(ValueError):encode_record(["a\nb"])
if __name__=="__main__":unittest.main()
