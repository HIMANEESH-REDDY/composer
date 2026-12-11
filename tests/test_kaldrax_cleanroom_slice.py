"""Behavioral tests of the trusted, staged clean-room prototype (not full parity)."""
import sys
from pathlib import Path
import tempfile
import unittest

import os
import importlib.util
import hashlib
import json

candidate_tmp = None

def setUpModule():
    global candidate_tmp, MemoryStore, run
    if os.name != 'nt':
        raise unittest.SkipTest('Python staging publication currently Windows-only')
    external = os.environ.get('COMPOSER_KALDRAX_CANDIDATE')
    if external:
        candidate = Path(external).resolve(strict=True)
    else:
        root = Path(__file__).resolve().parents[1]
        candidate_tmp = tempfile.TemporaryDirectory()
        unittest.addModuleCleanup(candidate_tmp.cleanup)
        candidate = Path(candidate_tmp.name) / 'candidate'
        stage_spec = importlib.util.spec_from_file_location('composer_fixture_stage', root / 'scripts' / 'stage_reviewed_python.py')
        stage = importlib.util.module_from_spec(stage_spec)
        stage_spec.loader.exec_module(stage)
        sources = root / 'tests' / 'fixtures' / 'kaldrax_cleanroom'
        stage.stage(json.loads((sources / 'manifest.json').read_text(encoding='utf-8')), sources, candidate)
    # Only execute the exact trusted fixture bytes, never arbitrary generated code.
    manifest = json.loads((Path(__file__).resolve().parent / 'fixtures' / 'kaldrax_cleanroom' / 'manifest.json').read_text(encoding='utf-8'))
    expected = {item['destination']: item['sha256'] for item in manifest['files']}
    loaded = {}
    for name in ('memory', 'engine'):
        rel = f'kaldrax_core/{name}.py'
        path = candidate / rel
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != expected[rel]:
            raise RuntimeError('candidate differs from trusted fixture')
        from types import ModuleType
        module = ModuleType(f'_composer_cleanroom_{name}')
        sys.modules[module.__name__] = module
        unittest.addModuleCleanup(sys.modules.pop, module.__name__, None)
        exec(compile(data, str(path), 'exec'), module.__dict__)
        loaded[name] = module
    MemoryStore, run = loaded['memory'].MemoryStore, loaded['engine'].run

class MemoryTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = Path(self.tmp.name)/"test.sqlite"
        self.store = MemoryStore(self.path)
        self.addCleanup(lambda: self.store.close())
    def add(self, project="p", owner="a", body="test query", shared=False, expires=100):
        return self.store.add(project, owner, body, shared=shared, expires=expires)
    def test_approval_gate_and_scope(self):
        record = self.add()
        self.assertEqual(self.store.search("p","a","query",now=1),[])
        self.assertFalse(self.store.review("other","a",record))
        self.assertFalse(self.store.review("p","b",record))
        self.assertTrue(self.store.review("p","a",record))
        self.assertEqual(self.store.search("p","a","query",now=1),["test query"])
        self.assertEqual(self.store.search("p","b","query",now=1),[])
        self.assertEqual(self.store.search("other","a","query",now=1),[])
    def test_shared_and_expired(self):
        record = self.add(shared=True)
        self.store.review("p","a",record)
        self.assertEqual(self.store.search("p","b","query",now=99),["test query"])
        self.assertEqual(self.store.search("p","b","query",now=100),[])
    def test_persistence_and_ranking(self):
        first = self.add(body="query")
        second = self.add(body="test query")
        for r in (first,second):
            self.store.review("p","a",r)
        self.store.close()
        self.store = MemoryStore(self.path)
        self.assertEqual(self.store.search("p","a","test query",now=1,limit=1),["test query"])

class ExecutionTests(unittest.TestCase):
    def test_independent_acceptance_and_feedback(self):
        calls = []
        def executor(objective, feedback):
            calls.append(feedback)
            return "bad" if not feedback else "correct"
        result = run("objective",executor,lambda o,c:(c=="correct","repair"))
        self.assertTrue(result.passed)
        self.assertEqual(result.attempts,2)
        self.assertEqual(calls,[(),("repair",)])
    def test_never_pass_without_evaluator(self):
        result = run("objective",lambda *a:"complete",lambda *a:(False,"rejected"),max_attempts=2)
        self.assertFalse(result.passed)
        self.assertEqual(result.attempts,2)
        self.assertEqual(result.status,"budget_exhausted")
    def test_evaluator_failure(self):
        def evaluator(*a):
            raise RuntimeError("failure")
        result = run("objective",lambda *a:"candidate",evaluator)
        self.assertFalse(result.passed)
        self.assertEqual(result.status,"execution_or_evaluation_error")
    def test_invalid_candidates_and_budget(self):
        result = run("objective",lambda *a:"",lambda *a:(True,""),max_attempts=1)
        self.assertFalse(result.passed)
        with self.assertRaises(ValueError):
            run("objective",lambda *a:"",lambda *a:(True,""),max_attempts=11)
if __name__ == "__main__":
    unittest.main(testRunner=unittest.TextTestRunner(stream=sys.stdout, verbosity=2))
