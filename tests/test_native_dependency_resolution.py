"""Native solver acceptance with controlled, independent dependency constraints."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest import mock
import zipfile

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "resolve-native-dependencies.py"
SPEC = importlib.util.spec_from_file_location("native_resolver", SCRIPT)
resolver = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(resolver)


def wheel(root, name, version, dependencies=()):
    normalized = name.replace("-", "_")
    base = f"{normalized}-{version}"
    metadata = ("Metadata-Version: 2.1\nName: " + name + "\nVersion: " + version + "\n" +
                "".join("Requires-Dist: " + d + "\n" for d in dependencies) + "\n")
    with zipfile.ZipFile(root / f"{base}-py3-none-any.whl", "w") as z:
        z.writestr(f"{base}.dist-info/METADATA", metadata)
        z.writestr(f"{base}.dist-info/WHEEL", "Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: py3-none-any\n")
        z.writestr(f"{base}.dist-info/RECORD", "")


class NativeResolutionTests(unittest.TestCase):
    def test_native_temp_root_is_separate_from_workspace(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            env = resolver.isolated_env(root)
            for key in ("TEMP", "TMP", "TMPDIR"):
                scratch = Path(env[key]).resolve()
                self.assertNotEqual(scratch, root)
                self.assertTrue(scratch.is_relative_to(root))
                self.assertTrue(scratch.is_dir())

    def test_unsafe_input_refused(self):
        for ecosystem, req in [
            ("python", {"foo": "@https://example.com/x"}),
            ("python", {"foo": "bar"}),
            ("npm", {"foo": "git+https://example.com/x"}),
            ("npm", {"../foo": "1.0.0"}),
            ("go", {"example.org/../foo": "v1.0.0"}),
            ("cpp", {"foo": "--libs"}),
        ]:
            with self.subTest(ecosystem=ecosystem, req=req), self.assertRaises(ValueError):
                resolver.validate(ecosystem, req)

    def test_cpp_package_planners_refuse_unconfigured_image(self):
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp)
            with mock.patch.dict(os.environ, {"COMPOSER_NATIVE_CPP_IMAGE_ID": ""}):
                for ecosystem in ("conan", "vcpkg"):
                    with self.subTest(ecosystem=ecosystem), self.assertRaisesRegex(ValueError, "image ID"):
                        resolver.resolve(ecosystem, {"zlib": "1.3.1"}, cache)
            for ecosystem in ("conan", "vcpkg"):
                for version in ("https://example.invalid/x", "1.0;echo", "../1"):
                    with self.assertRaises(ValueError):
                        resolver.validate(ecosystem, {"zlib": version})

    def test_python_real_solver_transitive_and_conflict(self):
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp)
            wheel(cache, "composer-alpha", "1.0.0", ["composer-beta>=1,<2"])
            wheel(cache, "composer-beta", "1.0.0")
            wheel(cache, "composer-beta", "2.0.0")
            wheel(cache, "composer-gamma", "1.0.0", ["composer-beta==2.0.0"])
            original = {p.name: resolver.digest(p) for p in cache.iterdir()}
            result = resolver.resolve("python", {"composer-alpha": "==1.0.0"}, cache)
            self.assertEqual({p["name"]: p["version"] for p in result["packages"]},
                             {"composer-alpha": "1.0.0", "composer-beta": "1.0.0"})
            with self.assertRaisesRegex(RuntimeError, "rejected resolution"):
                resolver.resolve("python", {"composer-alpha": "==1.0.0", "composer-gamma": "==1.0.0"}, cache)
            self.assertEqual(original, {p.name: resolver.digest(p) for p in cache.iterdir()})

    @unittest.skipUnless(os.name == "nt", "Windows extended-length path regression")
    def test_python_extended_length_cache_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp).resolve()
            wheel(cache, "composer-alpha", "1.0.0")
            extended = Path("\\\\?\\" + str(cache))
            normal_report = resolver.resolve("python", {"composer-alpha": "==1.0.0"}, cache)
            extended_report = resolver.resolve("python", {"composer-alpha": "==1.0.0"}, extended)
            self.assertEqual(normal_report["packages"], extended_report["packages"])

    def test_direct_url_wheel_rejected_before_pip(self):
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp)
            wheel(cache, "composer-alpha", "1.0.0", ["composer-beta @ https://example.invalid/a.whl"])
            with self.assertRaisesRegex(ValueError, "direct URL"):
                resolver.resolve("python", {"composer-alpha": "==1.0.0"}, cache)

    @unittest.skipUnless(shutil.which("go"), "Go unavailable")
    def test_go_local_proxy_minimum_version_selection(self):
        with tempfile.TemporaryDirectory() as tmp:
            proxy = Path(tmp)
            def module(name, version, requirements=""):
                dest = proxy / name / "@v"
                dest.mkdir(parents=True, exist_ok=True)
                mod = f"module {name}\n\ngo 1.20\n{requirements}\n"
                (dest / (version + ".mod")).write_text(mod, encoding="utf-8")
                (dest / (version + ".info")).write_text(json.dumps(
                    {"Version": version, "Time": "2024-01-01T00:00:00Z"}), encoding="utf-8")
                with zipfile.ZipFile(dest / (version + ".zip"), "w") as archive:
                    archive.writestr(f"{name}@{version}/go.mod", mod)
                    archive.writestr(f"{name}@{version}/sample.go", "package sample\n")
            module("example.org/beta", "v1.0.0")
            module("example.org/beta", "v1.1.0")
            module("example.org/alpha", "v1.0.0", "require example.org/beta v1.1.0")
            result = resolver.resolve("go", {
                "example.org/alpha": "v1.0.0", "example.org/beta": "v1.0.0"}, proxy)
            self.assertEqual({p["name"]: p["version"] for p in result["packages"]},
                             {"example.org/alpha": "v1.0.0", "example.org/beta": "v1.1.0"})
            self.assertTrue(all(p["sum"] and p["go_mod_sum"] for p in result["packages"]))
            self.assertIn("example.org/beta v1.1.0", result["evidence"]["go_mod"])
            self.assertTrue(any(p.endswith("v1.1.0.zip") for p in result["evidence"]["proxy_files"]))
            for path, sha in result["evidence"]["proxy_files"].items():
                self.assertEqual(resolver.digest(proxy / path), sha)
            with self.assertRaises(RuntimeError):
                resolver.resolve("go", {"example.org/alpha": "v9.0.0"}, proxy)

    @unittest.skipUnless(shutil.which("npm") and os.getenv("COMPOSER_NPM_LIVE") == "1",
                         "explicit public npm metadata prefetch not enabled")
    def test_npm_real_registry_transitive_and_peer_conflict(self):
        # Prefetch PUBLIC metadata into a new disposable cache; no source
        # checkout, installation, lifecycle script or user npm cache.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cache = root / "cache"
            cache.mkdir()
            env = resolver.isolated_env(root)
            env.update(NPM_CONFIG_USERCONFIG=str(root / "home" / "empty-user.npmrc"),
                       NPM_CONFIG_GLOBALCONFIG=str(root / "home" / "empty-global.npmrc"))
            for i, deps in enumerate([
                {"is-odd": "3.0.1"},
                {"react": "17.0.2"},
                {"react": "18.2.0", "react-dom": "18.2.0"},
            ]):
                work = root / f"prefetch-{i}"
                work.mkdir()
                (work / "package.json").write_text(json.dumps({
                    "name": "composer-npm-fixture", "version": "1.0.0", "private": True,
                    "dependencies": deps}), encoding="utf-8")
                resolver.run(["npm", "install", "--package-lock-only", "--ignore-scripts",
                              "--no-audit", "--no-fund", "--registry=https://registry.npmjs.org/",
                              "--cache", str(cache)], work, env)
                self.assertFalse((work / "node_modules").exists())
            result = resolver.resolve("npm", {"is-odd": "3.0.1"}, cache)
            self.assertEqual({p["path"]: p["version"] for p in result["packages"]},
                             {"node_modules/is-odd": "3.0.1", "node_modules/is-number": "6.0.0"})
            with self.assertRaisesRegex(RuntimeError, "ERESOLVE"):
                resolver.resolve("npm", {"react": "17.0.2", "react-dom": "18.2.0"}, cache)

    @unittest.skipUnless(shutil.which("pkg-config"), "pkg-config unavailable")
    def test_native_cpp_public_private_and_conflict(self):
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp)
            for name, version, requires, private in [
                ("alpha", "1.0", "beta >= 1.0", "gamma >= 2.0"),
                ("beta", "1.2", "", ""), ("gamma", "2.1", "", "")
            ]:
                (cache / (name + ".pc")).write_text(
                    f"Name: {name}\nDescription: fixture\nVersion: {version}\nRequires: {requires}\nRequires.private: {private}\n", encoding="utf-8")
            result = resolver.resolve("cpp", {"alpha": ">= 1.0"}, cache)
            self.assertEqual({p["name"] for p in result["packages"]}, {"alpha", "beta", "gamma"})
            with self.assertRaises(RuntimeError):
                resolver.resolve("cpp", {"alpha": ">= 1.0", "beta": ">= 3.0"}, cache)

    @unittest.skipUnless(shutil.which("cargo"), "Cargo unavailable")
    def test_real_cargo_cached_registry_conflict(self):
        # Metadata resolution only: no downloaded code is compiled or executed.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src" / "lib.rs").write_text("", encoding="utf-8")
            manifest = root / "Cargo.toml"
            base = '[package]\nname="composer-resolver-probe"\nversion="0.1.0"\nedition="2021"\n[dependencies]\n'
            manifest.write_text(base + 'itoa="=1.0.18"\n', encoding="utf-8")
            def cargo():
                return subprocess.run(["cargo", "tree", "--offline"], cwd=root,
                                      capture_output=True, text=True, timeout=60)
            seed = cargo()
            if seed.returncode:
                self.skipTest("reviewed itoa 1.0.18 metadata unavailable: " + seed.stderr[-300:])
            lock = root / "Cargo.lock"
            old = lock.read_bytes()
            manifest.write_text(base + 'itoa="1"\nserde_json="=1.0.154"\n', encoding="utf-8")
            positive = cargo()
            self.assertEqual(positive.returncode, 0, positive.stderr)
            text = lock.read_text(encoding="utf-8")
            self.assertIn('name = "itoa"\nversion = "1.0.18"', text)
            self.assertIn('name = "serde_json"', text)
            self.assertNotEqual(old, lock.read_bytes())
            accepted_lock = lock.read_bytes()
            helper = root / "helper"
            (helper / "src").mkdir(parents=True)
            (helper / "src/lib.rs").write_text("", encoding="utf-8")
            (helper / "Cargo.toml").write_text(base.replace("composer-resolver-probe", "helper")
                + 'itoa="=1.0.19"\n', encoding="utf-8")
            manifest.write_text(base + 'itoa="=1.0.18"\nhelper={path="helper"}\n', encoding="utf-8")
            negative = cargo()
            self.assertNotEqual(negative.returncode, 0)
            self.assertIn("failed to select a version", negative.stderr)
            self.assertEqual(accepted_lock, lock.read_bytes())


if __name__ == "__main__":
    unittest.main(verbosity=2)
