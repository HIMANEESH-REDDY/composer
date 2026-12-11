"""Package-root planning must operate on verified inventory, never import source."""
import sys
import unittest
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from python_package_roots import detect_roots


class RootTests(unittest.TestCase):
    def test_split_namespace_and_src_layout(self):
        sources = ["components/engine/flow/engine.py",
                   "components/storage/src/flow/storage.py",
                   "components/rules/flow/rules/__init__.py"]
        manifests = ["components/engine/pyproject.toml",
                     "components/storage/pyproject.toml",
                     "components/rules/setup.cfg"]
        self.assertEqual(detect_roots(sources, manifests),
                         ["components/engine", "components/rules", "components/storage/src"])

    def test_nearest_manifest_and_root_package(self):
        self.assertEqual(detect_roots(["pkg/core.py", "vendor/child/src/child/api.py"],
                                      ["pyproject.toml", "vendor/child/pyproject.toml"]),
                         [".", "vendor/child/src"])

    def test_reject_duplicate_modules(self):
        with self.assertRaisesRegex(ValueError, "conflicting Python module"):
            detect_roots(["a/shared/api.py", "b/shared/api.py"],
                         ["a/pyproject.toml", "b/pyproject.toml"])

    def test_reject_package_shadowing(self):
        with self.assertRaisesRegex(ValueError, "namespace shadowing"):
            detect_roots(["a/shared/__init__.py", "b/shared/api.py"],
                         ["a/pyproject.toml", "b/pyproject.toml"])

    def test_reject_unanchored_and_unsafe(self):
        for source, manifests in [("orphan/pkg.py", []),
                                  ("../pkg.py", ["pyproject.toml"]),
                                  ("a/pkg.py", ["../pyproject.toml"])]:
            with self.subTest(source=source, manifests=manifests), self.assertRaises(ValueError):
                detect_roots([source], manifests)


if __name__ == "__main__":
    unittest.main()
