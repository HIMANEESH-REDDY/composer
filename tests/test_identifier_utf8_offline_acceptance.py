"""Independent fixture and refusal tests; no upstream code is executed."""
import contextlib
import copy
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import run_identifier_utf8_offline_acceptance as runner


class IdentifierAcceptanceTests(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)
        self.evidence=runner.load(runner.ROOT,runner.EVIDENCE)
        self.exe=self.root/"unused.exe"; self.exe.write_bytes(b"first-party test marker")
        self.output=self.root/"out"
        self.py=self.root/"py"; self.py.mkdir()
        self.npm=self.root/"npm"; self.npm.mkdir()
        self.review={runner.NAME:{
            "python_image_id":self.evidence["candidates"][0]["runtime_image_id"],
            "node_image_id":self.evidence["candidates"][1]["runtime_image_id"],
            "approved_sources":[dict(repository=s["repository"],commit=s["commit"],entrypoint=s["entrypoint"],license_reviewed=True) for s in self.evidence["candidates"]],
            "manifest_provisioning":{"python_cache":str(self.py),"npm_cache":str(self.npm)}}}
        self.review[runner.NAME]["reviewed_bundles"]=[]
        for i, source in enumerate(self.evidence["candidates"]):
            bundle=self.root/f"source-{i}.bundle"
            bundle.write_bytes(b"# v2 git bundle\nowned synthetic test bytes "+str(i).encode())
            self.review[runner.NAME]["reviewed_bundles"].append(
                dict(repository=source["repository"],commit=source["commit"],entrypoint=source["entrypoint"],
                     tree=source["tree"],sha256=runner.sha(bundle.read_bytes()),path=str(bundle)))
        self.reviews=self.root/"reviews.json"; self.reviews.write_text(json.dumps(self.review),encoding="utf-8")
        self.argv=["--exe",str(self.exe),"--reviews",str(self.reviews),"--output",str(self.output)]

    def test_fixture_contains_all_component_and_graph_cases(self):
        f,edges,req=runner.fixture_request(self.evidence)
        self.assertEqual([len(s["contract_cases"]) for s in req["slots"]],[3,7])
        self.assertEqual(len(req["graph_cases"]),5)
        self.assertFalse(req["allow_single_runtime"])
        self.assertEqual(req["graph_cases"][-1]["expected_output"],{"0":{"converted":"two_words"},"1":{"bytes":9}})
        broken=copy.deepcopy(self.evidence)
        broken["fixture"]["case"][-1][-1][-1]=99
        with self.assertRaisesRegex(ValueError,"oracle mismatch"):
            runner.fixture_request(broken)

    def test_check_only_emits_packet_without_launch_or_publication(self):
        with patch.object(runner.subprocess,"run") as proc, contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(runner.main(self.argv+["--check-only"]),0)
        packet=json.loads(out.getvalue())
        self.assertFalse(packet["execution_authorized"])
        self.assertEqual(packet["packet"]["requested_construction_attempts"],1)
        self.assertEqual(len(packet["packet"]["bound_files"]),6)
        self.assertEqual(len(packet["packet"]["reviewed_bundles"]),2)
        proc.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_mutated_bundle_refused_before_launch(self):
        packet=self.packet()
        path=Path(self.review[runner.NAME]["reviewed_bundles"][0]["path"])
        path.write_bytes(path.read_bytes()+b"mutation")
        with patch.object(runner.subprocess,"run") as proc, contextlib.redirect_stderr(io.StringIO()) as err:
            self.assertEqual(runner.main(self.argv+["--check-only"]),1)
        self.assertIn("reviewed bundle digest mismatch",err.getvalue())
        proc.assert_not_called()
        self.assertFalse(self.output.exists())
        self.assertEqual(len(packet["packet"]["reviewed_bundles"]),2)

    def test_wrong_tree_duplicate_or_missing_bundle_refused(self):
        for mutation in ("wrong_tree","duplicate","missing"):
            review=copy.deepcopy(self.review)
            rows=review[runner.NAME]["reviewed_bundles"]
            if mutation=="wrong_tree":
                rows[0]["tree"]="0"*40
            elif mutation=="duplicate":
                rows[1]=rows[0]
            else:
                rows.pop()
            with self.subTest(mutation=mutation), self.assertRaisesRegex(ValueError,"reviewed bundle source or tree mismatch|exact offline bundle inventory required"):
                runner.preflight(self.exe,review,self.evidence)

    def test_changed_reviewed_bundle_changes_packet(self):
        first=self.packet()["packet_sha256"]
        row=self.review[runner.NAME]["reviewed_bundles"][0]
        path=Path(row["path"])
        path.write_bytes(path.read_bytes()+b"new reviewed bytes")
        row["sha256"]=runner.sha(path.read_bytes())
        self.reviews.write_text(json.dumps(self.review),encoding="utf-8")
        self.assertNotEqual(first,self.packet()["packet_sha256"])

    def test_missing_owner_authorization_refused(self):
        with patch.object(runner.subprocess,"run") as proc:
            self.assertEqual(runner.main(self.argv),1)
        proc.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_nonempty_cache_and_wrong_source_refused(self):
        (self.py/"unexpected").write_text("test",encoding="utf-8")
        with self.assertRaisesRegex(ValueError,"nonempty or changed"):
            runner.preflight(self.exe,self.review,self.evidence)
        (self.py/"unexpected").unlink()
        self.review[runner.NAME]["approved_sources"][0]["entrypoint"]="other.py"
        with self.assertRaisesRegex(ValueError,"exact source"):
            runner.preflight(self.exe,self.review,self.evidence)

    def packet(self, argv=None):
        with patch.object(runner.subprocess, "run") as proc, contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(runner.main((argv or self.argv) + ["--check-only"]), 0)
        proc.assert_not_called()
        return json.loads(out.getvalue())

    def test_packet_changes_with_executable_review_bytes_and_destination(self):
        original = self.packet()["packet_sha256"]
        self.exe.write_bytes(b"different first-party marker")
        self.assertNotEqual(self.packet()["packet_sha256"], original)
        self.exe.write_bytes(b"first-party test marker")
        self.assertEqual(self.packet()["packet_sha256"], original)
        self.reviews.write_text(self.reviews.read_text(encoding="utf-8") + "\n", encoding="utf-8")
        changed = self.packet()["packet_sha256"]
        self.assertNotEqual(changed, original)
        other = self.root / "different-output"
        argv = ["--exe", str(self.exe), "--reviews", str(self.reviews), "--output", str(other)]
        self.assertNotEqual(self.packet(argv)["packet_sha256"], changed)
        self.assertFalse(self.output.exists())
        self.assertFalse(other.exists())

    def test_stale_packet_refused_before_model_or_process(self):
        # This is a synthetic test attestation inside a temporary directory,
        # not an owner authorization for any real executable or source.
        packet = self.packet()
        auth = self.root / "test-attestation.json"
        auth.write_text(json.dumps({
            "scope": "owner-authorized-development", "owner": "test-fixture",
            "decision": "authorize-isolated-development", "date": "2026-12-09",
            "reviews_sha256": packet["packet"]["reviews_sha256"],
            "cache_sha256": {runner.NAME: packet["packet"]["cache_sha256"]},
            "evidence": packet["packet_sha256"],
        }), encoding="utf-8")
        self.exe.write_bytes(b"changed first-party test marker")
        with patch.object(runner, "verify_model") as model, patch.object(runner.subprocess, "run") as proc, contextlib.redirect_stderr(io.StringIO()) as err:
            self.assertEqual(runner.main(self.argv + ["--owner-authorization", str(auth)]), 1)
        self.assertIn("exact packet and cache authorization required", err.getvalue())
        model.assert_not_called()
        proc.assert_not_called()
        self.assertFalse(self.output.exists())
        self.assertFalse(auth.with_name(auth.name + ".consumed").exists())

    def test_consumed_attestation_refused_without_launch_or_output(self):
        packet = self.packet()
        auth = self.root / "test-consumed.json"
        auth.write_text(json.dumps({
            "scope": "owner-authorized-development", "owner": "test-fixture",
            "decision": "authorize-isolated-development", "date": "2026-12-09",
            "reviews_sha256": packet["packet"]["reviews_sha256"],
            "cache_sha256": {runner.NAME: packet["packet"]["cache_sha256"]},
            "evidence": packet["packet_sha256"],
        }), encoding="utf-8")
        marker = auth.with_name(auth.name + ".consumed")
        marker.write_bytes(b"existing first-party marker")
        with patch.object(runner, "verify_model"), patch.object(runner.subprocess, "run") as proc, contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(runner.main(self.argv + ["--owner-authorization", str(auth)]), 1)
        proc.assert_not_called()
        self.assertEqual(marker.read_bytes(), b"existing first-party marker")
        self.assertFalse(self.output.exists())

    def test_capsule_manifest_review_requires_exact_source_hash_and_entrypoint(self):
        # Manifest-only first-party fixture; not an upstream capsule or acceptance result.
        publication = self.root / "publication"
        base = publication / "application/.composer/polyglot/components"
        manifests = []
        for i, source in enumerate(self.evidence["candidates"]):
            capsule = base / f"discovered-process-{i}/capsule"
            capsule.mkdir(parents=True)
            generated = "composer_library_process.py" if i == 0 else "composer_library_process.cjs"
            row = {"source_path": source["entrypoint"], "capsule_path": "source/" + source["entrypoint"],
                   "sha256": source["files_sha256"][source["entrypoint"]]}
            manifest = {"files": [row, {"source_path": generated, "capsule_path": "source/" + generated,
                                      "sha256": runner.sha(b"owned fixture")}]}
            path = capsule / "manifest.json"
            path.write_text(json.dumps(manifest), encoding="utf-8")
            manifests.append((path, manifest))
        runner.verify_capsule_sources(publication, self.evidence)
        for path, original in manifests:
            for mutation, expected in (
                ("wrong_hash", "unreviewed capsule source bytes"),
                ("unknown_path", "unreviewed capsule source bytes"),
                ("missing_entrypoint", "reviewed callable file absent"),
                ("wrong_generated_location", "unreviewed capsule source bytes"),
            ):
                with self.subTest(path=path.name, mutation=mutation):
                    bad = copy.deepcopy(original)
                    if mutation == "wrong_hash":
                        bad["files"][0]["sha256"] = "0" * 64
                    elif mutation == "unknown_path":
                        bad["files"][0]["source_path"] = "unreviewed.py"
                    elif mutation == "missing_entrypoint":
                        bad["files"].pop(0)
                    else:
                        bad["files"][1]["capsule_path"] = "other/" + bad["files"][1]["source_path"]
                    path.write_text(json.dumps(bad), encoding="utf-8")
                    try:
                        with self.assertRaisesRegex(ValueError, expected):
                            runner.verify_capsule_sources(publication, self.evidence)
                    finally:
                        path.write_text(json.dumps(original), encoding="utf-8")
        runner.verify_capsule_sources(publication, self.evidence)

    def test_failed_constructor_retains_failure_only_and_consumes_test_attempt(self):
        import subprocess
        packet = self.packet()
        # Synthetic attestation for a nonexecutable first-party marker; no actual
        # owner decision, source launch, model inference or Docker invocation.
        auth = self.root / "failure-test-attestation.json"
        auth.write_text(json.dumps({
            "scope": "owner-authorized-development", "owner": "test-fixture",
            "decision": "authorize-isolated-development", "date": "2026-12-09",
            "reviews_sha256": packet["packet"]["reviews_sha256"],
            "cache_sha256": {runner.NAME: packet["packet"]["cache_sha256"]},
            "evidence": packet["packet_sha256"],
        }), encoding="utf-8")
        with patch.object(runner, "verify_model"), patch.object(runner.subprocess, "run",
                return_value=subprocess.CompletedProcess([], 1, "", "owned failure marker")) as proc,                 contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(runner.main(self.argv + ["--owner-authorization", str(auth)]), 1)
        proc.assert_called_once()
        self.assertTrue(auth.with_name(auth.name + ".consumed").is_file())
        report = json.loads((self.output / (runner.NAME + ".json")).read_text(encoding="utf-8"))
        self.assertEqual(report["status"], "failed")
        self.assertEqual(report["reason"], "native constructor failed")
        self.assertFalse(report["independent_release_certified"])
        self.assertNotIn("retained_bundle", report)
        self.assertFalse((self.output / "bundles").exists())
        self.assertIn("owned failure marker", (self.output / "constructor.stderr.log").read_text(encoding="utf-8"))
        self.assertEqual(sorted(p.name for p in self.output.iterdir()),
                         ["constructor.stderr.log", runner.NAME + ".json"])

    def test_exact_empty_closure_proof_and_mutations(self):
        sources=self.evidence["candidates"]
        model={"upstream_discovery":{"manual_component_catalog_supplied":False,
               "selected":[{k:s[k] for k in ("repository","commit","entrypoint")} for s in sources],
               "manifest_provisioning":[{"ecosystem":eco,"manifest":{"path":m,"sha256":s["files_sha256"][m]},
                   "manifest_requirements":{},"no_runtime_dependencies_declared":True,
                   "dependency_requirements_inferred_from_static_manifest":True,
                   "installation_exit_code":0,"runtime_image_id":s["runtime_image_id"]}
                   for s,eco,m in zip(sources,("python","npm"),("pyproject.toml","package.json"))]}}
        runner.verify_provisioning(model,self.evidence)
        for field,value in (("manifest_requirements",{"unexpected":"1"}),("runtime_image_id","bad"),("installation_exit_code",1),("no_runtime_dependencies_declared",False)):
            bad=copy.deepcopy(model)
            bad["upstream_discovery"]["manifest_provisioning"][0][field]=value
            with self.subTest(field=field),self.assertRaisesRegex(ValueError,"closure mismatch"):
                runner.verify_provisioning(bad,self.evidence)


if __name__=="__main__":
    unittest.main()
