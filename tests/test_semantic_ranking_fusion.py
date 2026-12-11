"""Fast regression checks for experimental fusion, no models or Docker."""
import unittest
from test_semantic_ranking_replay import add_fusion_strategies

class FusionTests(unittest.TestCase):
    def test_equal_weight_and_type_filter(self):
        corpus=[dict(signature="a",package="p",symbol="x"),dict(signature="a",package="p",symbol="y"),
                dict(signature="b",package="q",symbol="z")]
        cases=[("a","query","p","x")]
        values={"cross_docs":[[0,1,1000]],"cross_source":[[3,1,1000]],
                "cross_enriched":[[2,3,1000]],"code_source":[[2,1,1000]],"text_source":[[2,1,1000]]}
        out=add_fusion_strategies(values,corpus,cases)
        self.assertEqual(out["cross_dual_mean"][0][:2],[2.5,2.0])
        self.assertGreater(out["rrf_three"][0][0],out["rrf_three"][0][1])
        self.assertEqual(out["rrf_three"][0][2],0)
        self.assertAlmostEqual(out["rrf_dual"][0][0],out["rrf_dual"][0][1])

    def test_nonfinite_and_wrong_shapes_fail_closed(self):
        corpus=[dict(signature="a",package="p",symbol="x")]
        cases=[("a","query","p","x")]
        for bad in ([[float("nan")]], [[]]):
            values={name:[[1.0]] for name in ("cross_docs","cross_source","cross_enriched","code_source","text_source")}
            values["cross_source"]=bad
            with self.assertRaises(ValueError):
                add_fusion_strategies(values,corpus,cases)

if __name__=="__main__":
    unittest.main()
