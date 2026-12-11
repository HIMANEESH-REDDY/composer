# Hybrid atomic decomposition: individual fragment classification (2026-12-06)

## Scope
The previous one-pass and staged API defaults remain unchanged. Hybrid inference is opt-in via --hybrid. Rust selects source-linked candidate boundaries and retains original UTF-8 byte offsets. Explicit scope rules are narrow and advisory. Ambiguous fragments now receive one schema-constrained kind response each rather than requiring the model to emit a complete batch of labels. No execution authorization or independent certification is inferred.

## Verification
- Red: hybrid_classifies_each_fragment_without_requiring_a_batch_reply failed with "provider cannot return batch labels".
- Green: cargo test -p composer-orchestration --lib atomic_requirements::tests --locked --offline: 7 passed, 0 failed.
- CLI build: cargo build -p composer-cli --bin composer-decompose-requirements --locked --offline: exit 0.
- Fresh orchestration test binary: 230 passed, 0 failed, 65 ignored.
- cargo fmt --all -- --check and git diff --check passed.
- Full workspace test invocation launched, final result not yet confirmed at evidence cutoff. Another Composer build was active.

## Real local model replay
All nine authored specifications were evaluated via the actual compiled CLI, using Qwen3.5 0.8B and unchanged expected anchors and types. The prior batch hybrid report recovered 16/62 distinct correctly typed atoms (0/9 complete); 4/9 source-valid drafts, three missing-label failures, two transport failures; runtime 272.66s. The individual classifier report recovered 49/62 (79.0%), 2/9 complete, 9/9 source-valid drafts, no missing-label or transport failures in this run; runtime 224.09s.

| Specification | Correct distinct atoms | Complete |
|---|---:|---|
| Ceramic workshop | 5/6 | No |
| Seed library | 5/7 | No |
| Acoustic survey | 6/6 | Yes |
| Museum loan | 6/6 | Yes |
| Irrigation cooperative | 4/7 | No |
| Repair workshop | 6/8 | No |
| Municipal tree care | 7/8 | No |
| Community theatre | 5/7 | No |
| Archive digitization | 5/7 | No |

Raw outputs, exact source spans, model, binary hashes and timings are retained in hybrid-atomic-requirements-qwen08b-20261206.json and hybrid-atomic-single-fragment-qwen08b-20261206.json. Reproduce with:
    python tests/test_live_hybrid_atomic_requirements.py target/debug/composer-decompose-requirements.exe qwen3.5:0.8b <new-report.json>

Both benchmark runs exit 1 because full semantic acceptance fails. The seed-library case no longer fails for missing labels. Multiple coordinated actions remain wrongly classified as context, and a shared-object conjunction is incorrectly split. Conditional actions also remain unresolved or misclassified. The larger model was not run due to the RAM gate. Model-runtime availability differed between runs; do not attribute transport improvement solely to code. Standards and spec review performed by the implementing assistant, not an independent reviewer. The oracle is authored, not independently human-adjudicated. No new runnable application was constructed. Do not promote this engine to construction or claim general semantic acceptance. Next: resolve inherited actor/action semantics and distinguish action coordination from object coordination, then run fresh independently labelled cases.
