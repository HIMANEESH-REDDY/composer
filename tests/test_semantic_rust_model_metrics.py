"""No-model regression checks for Rust model evaluation metrics."""
import unittest
from test_semantic_rust_model_replay import rank_rows, split_metrics, evaluation_fingerprint

class EvaluationMetrics(unittest.TestCase):
    def setUp(self):
        self.corpus=[dict(signature="A",package="p",symbol="x"),
                     dict(signature="A",package="p",symbol="y"),
                     dict(signature="B",package="q",symbol="z")]
        self.cases=[("A","first","p","x"),("A","second","p","y")]
    def test_type_eligibility_and_mrr(self):
        rows=rank_rows(self.corpus,self.cases,[[0.8,0.5,1.0],[0.8,0.5,1.0]])
        self.assertEqual([r["rank"] for r in rows],[1,2])
        self.assertEqual([r["eligible_count"] for r in rows],[2,2])
        self.assertEqual(split_metrics(rows),dict(count=2,top1=1,top3=2,mrr=0.75))
    def test_invalid_scores_fail_closed(self):
        for scores in ([[float("nan"),0,0],[0,0,0]], [[0,0]], [[0,0,0],[0,0,float("inf")]]):
            with self.assertRaises(ValueError):
                rank_rows(self.corpus,self.cases,scores)
    def test_missing_or_duplicate_expected_api(self):
        with self.assertRaises(ValueError):
            rank_rows(self.corpus,[("A","q","q","z")],[[0,0,0]])
        with self.assertRaises(ValueError):
            rank_rows(self.corpus+[self.corpus[0]],self.cases,[[0]*4,[0]*4])
    def test_fingerprint_binds_corpus_and_queries(self):
        baseline=evaluation_fingerprint(self.corpus,self.cases)
        self.assertEqual(baseline,evaluation_fingerprint(self.corpus,self.cases))
        self.assertNotEqual(baseline,evaluation_fingerprint(list(reversed(self.corpus)),self.cases))
        self.assertNotEqual(baseline,evaluation_fingerprint(self.corpus,list(reversed(self.cases))))
    def test_empty_split_rejected(self):
        with self.assertRaises(ValueError):
            split_metrics([])
if __name__=="__main__":
    unittest.main()