"""Unit contracts for the offline scoring and prompt boundary."""
import unittest
from candidate_selection_benchmark import classify, make_prompt, summarize, deterministic_singleton
from run_cross_registry_remaining import split_stage_timing

class SelectionBenchmarkTest(unittest.TestCase):
    def setUp(self):
        self.case = {"id":"case-a", "purpose":"Count letters", "candidates":[
            {"candidate_id":"x", "symbol":"count_letters"},
            {"candidate_id":"y", "symbol":"count_words"}], "expected":"x"}

    def test_prompt_is_allowlisted_and_oracle_free(self):
        case = dict(self.case, private_oracle="never send")
        prompt = make_prompt(case)
        self.assertEqual(set(prompt), {"input","validation_feedback"})
        self.assertEqual(set(prompt["input"]), {"purpose","candidates"})
        self.assertNotIn("expected", str(prompt))
        self.assertNotIn("never send", str(prompt))

    def test_distinguishes_wrong_abstention_invalid_and_correct(self):
        self.assertEqual(classify(self.case, {"candidate_id":"x"}), "correct")
        self.assertEqual(classify(self.case, {"candidate_id":"y"}), "incorrect")
        self.assertEqual(classify(self.case, {"candidate_id":None}), "abstained")
        self.assertEqual(classify(self.case, {"candidate_id":"z"}), "invalid")
        self.assertEqual(classify(self.case, {"candidate_id":"x","extra":True}), "invalid")
        no_match = dict(self.case, expected=None)
        self.assertEqual(classify(no_match, {"candidate_id":None}), "correct_abstention")

    def test_singleton_never_guesses_ambiguous_choices(self):
        self.assertEqual(deterministic_singleton(self.case), {"candidate_id":None})
        only = dict(self.case, candidates=self.case["candidates"][:1])
        self.assertEqual(deterministic_singleton(only), {"candidate_id":"x"})
        self.assertEqual(deterministic_singleton(dict(self.case,candidates=[])), {"candidate_id":None})

    def test_stage_telemetry_preserves_failure_message(self):
        raw = 'COMPOSER_STAGE_TIMING {"stage":"discovery","elapsed_ms":12,"ok":true}\n' + 'COMPOSER_STAGE_TIMING {"stage":"component_preflight","elapsed_ms":3,"ok":false}\n' + 'actual failure'
        events, error = split_stage_timing(raw)
        self.assertEqual([e["stage"] for e in events], ["discovery","component_preflight"])
        self.assertEqual([e["ok"] for e in events], [True,False])
        self.assertEqual(error,"actual failure")

    def test_summary_counts_failures_in_denominator(self):
        rows=[{"verdict":"correct","seconds":1.0},{"verdict":"incorrect","seconds":2.0},
              {"verdict":"correct_abstention","seconds":3.0},{"verdict":"error","seconds":4.0}]
        s=summarize(rows)
        self.assertEqual(s["accuracy"],0.5)
        self.assertEqual(s["total"],4)
        self.assertEqual(s["counts"]["error"],1)
        self.assertEqual(s["p95_seconds"],4.0)

if __name__ == "__main__":
    unittest.main()
