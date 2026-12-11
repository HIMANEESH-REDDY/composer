"""Real root graph resolution and manifest tamper tests; no upstream host execution."""
import importlib.util
import json
import os
from pathlib import Path
import unittest

ROOT=Path(__file__).resolve().parents[1]
def load(name,path):
    spec=importlib.util.spec_from_file_location(name,path)
    module=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module
validator=load("root_features",ROOT/"scripts/cargo_root_features.py")
resolver=load("native_resolver",ROOT/"scripts/resolve-native-dependencies.py")
RAW='''[package]
name="composer-feature-check"
version="0.1.0"
edition="2021"
rust-version="1.80"
[dependencies]
serde={version="=1.0.229",default-features=false,optional=true}
serde_json="=1.0.154"
[features]
default=["enabled"]
enabled=["dep:serde","serde?/alloc"]
'''
REQ={"serde":'{"version":"=1.0.229","default-features":false,"optional":true}',"serde_json":"=1.0.154"}
class RootFeatures(unittest.TestCase):
    def test_evidence_roundtrip(self):
        e=validator.manifest_evidence(RAW,REQ)
        self.assertEqual(validator.verify_runtime(RAW,e)["features"]["enabled"],["dep:serde","serde?/alloc"])
        self.assertEqual(e["plan"]["package"]["rust-version"],"1.80")
        with self.assertRaisesRegex(ValueError,"manifest bytes changed"):
            validator.verify_runtime(RAW.replace('default=["enabled"]','default=[]'),e)
    def test_reject_changed_constraints(self):
        with self.assertRaisesRegex(ValueError,"reviewed dependencies differ"):
            validator.manifest_evidence(RAW,{**REQ,"serde":"2"})
    def test_reject_unsafe_graph(self):
        for raw in (RAW.replace("serde?/alloc","absent?/alloc"),RAW.replace("dep:serde","dep:serde_json"),RAW+"\\n[workspace]\\n",RAW.replace("optional=true",'optional=true,path="../bad"')):
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                validator.validate_manifest(raw)
    @unittest.skipUnless(os.environ.get("COMPOSER_ROOT_TEST_CACHE") and os.environ.get("COMPOSER_NATIVE_CARGO"),"reviewed Cargo fixture not configured")
    def test_actual_native_lock(self):
        cache=Path(os.environ["COMPOSER_ROOT_TEST_CACHE"])
        report=resolver.resolve("cargo",REQ,cache,RAW)
        evidence=report["evidence"]
        self.assertEqual(validator.verify_runtime(RAW,evidence["cargo_root_manifest"])["package"]["name"],"composer-feature-check")
        self.assertIn('name = "composer-feature-check"',evidence["cargo_lock"])
        self.assertNotIn('name = "composer-native-resolver-probe"',evidence["cargo_lock"])
        self.assertFalse(report["behavior_verified"])
        self.assertTrue(evidence["archive_checksums_verified"])
        self.assertIn("serde", {p["name"] for p in report["packages"]})
        changed=RAW.replace('default=["enabled"]','default=["enabled","extra"]').replace('enabled=["dep:serde","serde?/alloc"]','enabled=["dep:serde","serde?/alloc"]\nextra=[]')
        alternate=resolver.resolve("cargo",REQ,cache,changed)
        self.assertNotEqual(evidence["cargo_root_manifest"]["runtime_manifest_sha256"],alternate["evidence"]["cargo_root_manifest"]["runtime_manifest_sha256"])
if __name__=="__main__":
    unittest.main(verbosity=2)
