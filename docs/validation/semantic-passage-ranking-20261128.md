# Passage ranking follow-up

Original nine-candidate live text-source retry verified all nine compiler admissions and first-choice `textdistance::str::jaro_winkler` on pinned cfg-if. One full integration attempt; independent tests passed and original preserved. CLI time 55.8578789 s, versus earlier code-source 137.5125996 s and five attempts. This is one observed run per mode, not statistically controlled performance. Evidence semantic-text-source-large-pool-20261128.json.

Added tests/test_semantic_passage_ranking.py: bounded separate evidence passages, mean/max aggregation, fixed blend with whole-source embeddings, BM25 and reciprocal rank fusion. No target-oracle leakage or query-specific API rules. Evaluation uses 1 original development query, 8 previous regression descriptions, 7 fresh paraphrases (not unseen capabilities), and exact reviewed candidate corpus. Python syntax passed. Started model comparison at 2466320 KiB free; final result not yet recorded. Production ranking unchanged.

## Completed replay

Exit 0 means the experiment ran successfully, not that ranking acceptance passed. 13 distinct candidate entries, 16 queries. Code source 0/1 development, 5/8 regression, 5/7 fresh; code passage blend 0/1, 4/8, 6/7; text source 1/1, 4/8, 4/7; passage RRF 1/1, 4/8, 3/7; baseline RRF 1/1, 5/8, 3/7. No universal improvement; the passage blend trades one regression success for one fresh success. Do not promote or report P0 complete. Ranking replay only, not integration of the fresh queries. New strategy remains experimental. No commit or push.
