"""Explicit real upstream libpng -> zlib planning acceptance, no downloads/builds.

Use already reviewed Conan and vcpkg caches and exact local image IDs.
No skip is considered success: missing environment is an error.
"""
import importlib.util
import json
import os
from pathlib import Path
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "resolve-native-dependencies.py"
SPEC = importlib.util.spec_from_file_location("native_resolver", SCRIPT)
resolver = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(resolver)


class RealPackagePlannerTests(unittest.TestCase):
    def verify(self, ecosystem):
        prefix = "COMPOSER_" + ecosystem.upper()
        cache = Path(os.environ[prefix + "_CACHE"])
        version = os.environ[prefix + "_LIBPNG_VERSION"]
        image = os.environ[prefix + "_IMAGE_ID"]
        with mock.patch.dict(os.environ, {"COMPOSER_NATIVE_CPP_IMAGE_ID": image}):
            report = resolver.resolve(ecosystem, {"libpng": version}, cache)
            self.assertTrue(report["resolution_only"])
            self.assertFalse(report["behavior_verified"])
            self.assertTrue(report["evidence"]["package_plan_only"])
            packages = report["packages"]
            self.assertTrue(any(p["name"] == "libpng" and
                                p["version"].split("#", 1)[0] == version for p in packages))
            self.assertTrue(any(p["name"] == "zlib" for p in packages),
                            "real libpng transitive zlib dependency missing")
            print("EVIDENCE_JSON " + json.dumps(report, sort_keys=True), flush=True)
            # A missing package must never be reported as a complete plan.
            with self.assertRaises((ValueError, RuntimeError)):
                resolver.resolve(ecosystem, {"composer-nonexistent-test-port": "999.0.0"}, cache)

    def test_real_conan_libpng_graph(self):
        self.verify("conan")

    def test_real_vcpkg_libpng_plan(self):
        self.verify("vcpkg")


if __name__ == "__main__":
    unittest.main(verbosity=2)
