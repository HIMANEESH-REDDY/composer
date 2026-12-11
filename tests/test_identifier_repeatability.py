"""Platform-neutral comparison tests; no Docker, models, or upstream execution."""
import copy
import unittest
from verify_identifier_repeatability import compare

class RepeatabilityTests(unittest.TestCase):
    def setUp(self):
        self.observed = {
            "graph_cases": 5,
            "component_outputs": [{"input":i,"output":i} for i in range(10)],
            "node_outputs": [{"input":i,"output":i} for i in range(10)],
            "manifests": [
                {"manifest_sha256":str(i)*64,"capsule_id":str(i),"created_at_unix":0,
                 "boundary_warnings":["parent manifest "+str(i)],
                 "file_inventory":[{"capsule_path":"source.py","sha256":"a"*64}]}
                for i in (1,2)
            ]
        }
        self.spec = {
            "required_graph_cases":5,"required_component_contracts":10,"required_node_outputs":10,
            "baseline_component_outputs":copy.deepcopy(self.observed["component_outputs"]),
            "baseline_node_outputs":copy.deepcopy(self.observed["node_outputs"]),
            "baseline_manifests":copy.deepcopy(self.observed["manifests"])
        }

    def test_exact_match(self):
        compare(self.observed,self.spec)

    def test_manifest_differences(self):
        for field,value in [
            ("manifest_sha256","0"*64),("capsule_id","other"),("created_at_unix",1),
            ("boundary_warnings",["parent changed"]),("file_inventory",[])]:
            with self.subTest(field=field):
                obj=copy.deepcopy(self.observed)
                obj["manifests"][0][field]=value
                with self.assertRaises(ValueError):
                    compare(obj,self.spec)

    def test_output_differences(self):
        for field in ("component_outputs","node_outputs"):
            for key in ("input","output"):
                with self.subTest(field=field,key=key):
                    obj=copy.deepcopy(self.observed)
                    obj[field][0][key]="changed"
                    with self.assertRaises(ValueError):
                        compare(obj,self.spec)

    def test_missing_cases_or_manifests(self):
        for field in ("component_outputs","node_outputs","manifests"):
            with self.subTest(field=field):
                obj=copy.deepcopy(self.observed)
                obj[field].pop()
                with self.assertRaises(ValueError):
                    compare(obj,self.spec)
        obj=copy.deepcopy(self.observed)
        obj["graph_cases"]=4
        with self.assertRaises(ValueError):
            compare(obj,self.spec)

if __name__ == "__main__":
    unittest.main(verbosity=2)
