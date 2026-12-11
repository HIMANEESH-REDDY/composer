# Multi-level typed graph inference

The existing ordered graph compiler now accepts up to three conjunctive boolean guards per node, evaluated in order with short-circuit semantics. Static availability checks require the consumer guard to imply the producer guard. A typed select argument uses a boolean selector and two compatible references, checking availability in both complementary contexts before execution. Only the selected branch result is read. Existing single-guard graphs remain supported.

The new `infer_multilevel` advisory API enumerates three-node chains, three-node nested conditions and four-node complementary-branch convergence from reviewed scalar operation catalogs and described response exports. It refuses search beyond 48 candidates or 8192 visits, and delegates graph admission to the existing compiler. A local model selects a candidate or abstains; the result is not execution authorization or independent verification.

## Validation (2026-11-30)

- Seven new graph regressions and 29 existing workflow regressions passed (36 total).
- `python -B -u tests/test_live_multilevel_graph.py target/debug/composer-fullstack.exe lfm3:1.7b`: 3/3 live cases passed twice, in 23.63s and 29.21s.
- Calibration chain: six independent HTTP assertions; actual preceding results used at each stage. Nested quality: six HTTP assertions; short-circuiting checked with negative, intermediate and qualifying inputs. Tariff convergence: six HTTP assertions; both mutually exclusive branches exercised and only the selected value forwarded. Each case also passed independent SQLite final-state verification.
- Existing compiler SHA-256: `687b80c53d7ef88780971b641165166a99f947dcac6057732b8a21a265706ee0`; no fresh Rust build. One repeat attempt stopped at the 2 GiB free-memory guard; subsequent attempt passed. No independent expected results were sent to the model.

Scope: bounded scalar graphs over reviewed components, not unrestricted synthesis, parallel independent branch joins, arbitrary nested select expressions, loops, transactions or recovery. Runtime failures may leave previous effects committed. Independent behavioral acceptance is required before publication.
