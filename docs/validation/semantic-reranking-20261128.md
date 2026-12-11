# Cross-encoder reranking acceptance — 2026-11-28

Opt-in `--semantic-model <local encoder> --semantic-reranker <local cross-encoder>` uses all-MiniLM-L6-v2 snapshot 1110a243fdf4706b3f48f1d95db1a4f5529b4d41 and ms-marco-MiniLM-L6-v2 snapshot 233902d25c440f23af6f7d6e94d2946bac0bee0a. Both run locally using safetensors, with library download/remote-code options disabled. Cross-encoder raw logits are not confidence probabilities. Existing compiler and independent behavioral verification remain mandatory. The encoder-only and legacy defaults are unchanged; the two-model mode has a separate 180-second bounded inference deadline.

## Actual benchmark

Target: cfg-if 14432a28e180ec717933714aed7828fc7ed2fd29; reviewed source: strsim 0.11.1. Three fresh target copies, no requested API name. Four approved APIs; exact signature filter left three candidates. All original snapshots unchanged.

| Query | Embedding top | Reranker top | Verified selection | Integration |
|---|---|---|---|---|
| Compare two strings by shared adjacent character pairs | jaro | jaro | sorensen_dice | pass after two independent assertion failures |
| Quantify overlap of bigrams between two character sequences | sorensen_dice | sorensen_dice | sorensen_dice | pass on first attempt |
| Reward a shared leading substring when scoring approximate word matches | jaro_winkler | jaro_winkler | jaro_winkler | pass on first attempt |

Top-1 embedding: 2/3; reranker: 2/3; integration: 3/3. Strict combined acceptance test exit 1 because top-1 was not 3/3. No measured retrieval accuracy improvement. Unit tests: 87 passed, zero failed, one ignored; CLI build and formatting passed. Combined test runner wall time 67.23 seconds (not a model-only latency measure). Existing concurrent changes were preserved. No commit/push in this session.

Reproduce with explicit COMPOSER_SEMANTIC_MODEL and COMPOSER_SEMANTIC_RERANKER paths and `python tests/test_semantic_reranking_public.py`. The test does not download a model. Scope is one source package and one target project, not unfamiliar repositories or general intent understanding. Next: code-specific retrieval or richer source-derived semantic representations, then held-out multi-domain evaluation before default activation.
