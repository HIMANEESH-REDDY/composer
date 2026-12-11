# Action evidence classification replay

The opt-in hybrid engine now reconsiders an initial context label using a separate exact-source action evidence response. Nonempty multiword evidence must occur verbatim in the fragment. Explicit scope rules and construction admission gates are unchanged. This is not independent semantic verification; literal evidence can still be misinterpreted, and the validator does not establish grammatical role or product intent.

## Verification

The previous turn's red-green regression reproduced context misclassification of a conditional action, then passed with the evidence check. Nine atomic tests passed and the CLI build exited 0. In the current turn the freshly built orchestration test binary returned 232 passed, 0 failed, 67 ignored. Workspace formatting and diff checks passed. The prior coordination revision's workspace test completed with exit 0; that does not establish the current candidate's workspace result.

## Live evaluation

The same three coordination cases and same Qwen3.5 0.8B model were replayed. Prior result: 18/24, 0/3 complete. New result: 21/24, 1/3 complete, 3/3 source-valid, 152.28 seconds including runner startup. Tool library 8/8, garden cooperative 7/8, music archive 6/8. The prior runtime was 123.47 seconds. Runtime conditions were not controlled, so this does not isolate the cost of the new inference pass.

Two new authored action-versus-context cases: textile repair 5/8, astronomy club 7/8, 12/16 total, 0/2 complete, 2/2 source-valid, 185.13 seconds including runner startup. Both background facts were correctly classified as context. Remaining errors: merged coordinated actions, shared-object clauses and conditional actions labeled context. No forbidden scope was promoted in these five cases. Across five cases 33/40 distinct correct atoms, 1/5 complete; both acceptance runners exited 1. Both new reports record the same binary digest. No independently human-adjudicated dataset or constructed application is claimed.

Reproduction:
    python tests/test_live_coordination_requirements.py target/debug/composer-decompose-requirements.exe qwen3.5:0.8b <new-report.json>
    python tests/test_live_action_evidence.py target/debug/composer-decompose-requirements.exe qwen3.5:0.8b <new-report.json>

Evidence: action-evidence-coordination-replay-20261206.json and action-evidence-fresh-20261206.json. Standards review: scoped opt-in change, no new dependencies or admission changes. Spec review: improved recovery on unchanged replay but failed semantic gate; independent review not performed. Keep the engine experimental. Further prompt tuning alone cannot establish independent semantic acceptance.

Current workspace verification: cargo test --workspace --locked --offline -j 1 completed with exit 0, 192.85 seconds; 489 passed, 0 failed, 101 ignored. Formatting and scoped diff checks passed.
