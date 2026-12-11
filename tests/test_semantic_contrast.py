"""General contrast parsing and score adjustment; experimental ranking only."""
import math
import re
import unittest

def contrast_parts(query):
    # Conservative single-clause split. Never use API-specific keywords,
    # negated terms inside quoted strings, or compound exclusions.
    if any(c in query for c in ('"', "'", "`")):
        return None
    matches=list(re.finditer(r"\s+(?:rather than|instead of|without|not)\s+",query,re.I))
    if len(matches)!=1:
        return None
    m=matches[0]
    positive,negative=query[:m.start()].strip(),query[m.end():].strip(" .?!")
    if len(positive.split())<3 or not negative or re.search(r"\b(?:and|or|but)\b",negative,re.I):
        return None
    return positive,negative

def contrast_scores(full,positive,negative):
    if not (len(full)==len(positive)==len(negative)) or not full:
        raise ValueError("inconsistent contrast scores")
    if any(not math.isfinite(x) for row in (full,positive,negative) for x in row):
        raise ValueError("non-finite contrast scores")
    return [(a+b)/2 - 0.25*c for a,b,c in zip(full,positive,negative)]

class ContrastTests(unittest.TestCase):
    def test_conservative_split(self):
        self.assertEqual(contrast_parts("Measure exact arithmetic rather than approximate arithmetic"),
                         ("Measure exact arithmetic","approximate arithmetic"))
        self.assertIsNone(contrast_parts("Calculate a polynomial checksum"))
        self.assertIsNone(contrast_parts("Choose a value without a prefix or suffix"))
        self.assertIsNone(contrast_parts("Return the literal 'not' without a suffix"))
        self.assertIsNone(contrast_parts("Match names without a prefix not a suffix"))
    def test_penalty_and_invalid_scores(self):
        self.assertGreater(*contrast_scores([0.7,0.7],[0.7,0.7],[0.2,0.8]))
        with self.assertRaises(ValueError): contrast_scores([0.2],[0.2,0.3],[0.4])
        with self.assertRaises(ValueError): contrast_scores([0.2],[0.2],[float("nan")])
if __name__=="__main__":
    unittest.main()