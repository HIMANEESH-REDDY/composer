# Coordinated actions, objects and conditional scope (2026-12-06)

## Scope and red-green evidence

The hybrid CLI remains experimental and opt-in. The original and staged APIs and the construction admission gates are unchanged. The new regression hybrid_rejects_object_split_and_retains_actor_and_conditional_evidence initially failed because preceding source evidence was absent. After the change all eight atomic tests passed. The classifier receives original preceding and following source spans, with examples distinguishing inherited actions from context. Candidate boundaries exclude bare coordinated words; this conservative restriction preserves a simple shared-object clause but also leaves single-word intransitive actions unsplit. It is not a general linguistic parser. Actor identity is not separately extracted or verified.

Verification: cargo test -p composer-orchestration --lib atomic_requirements::tests --locked --offline: 8 passed. CLI build: exit 0. Fresh orchestration binary: 231 passed, 0 failed, 65 ignored. cargo fmt --all -- --check and git diff --check passed. Python benchmark compilation passed. Full workspace test invocation started after inference; final result unconfirmed at report cutoff.

## Live benchmark

Three fresh authored specifications (tool library, garden cooperative, music archive), with 8 expected distinct atoms each. Expected labels were withheld from inference. Actual Qwen3.5 0.8B CLI runtime 123.47 seconds, exit 1, 3/3 source-valid, 18/24 correct distinct atoms, 0/3 complete cases. Each case scored 6/8. All six coordinated actions were correctly split and classified. All three shared-object clauses and all three conditional actions remained intact but were classified context instead of functional. All twelve scope-related expected atoms matched, including the qualified exclusion retained as unresolved. No new application construction occurred.

Raw evidence: coordination-requirements-live-20261206.json. Reproduce using:
    python tests/test_live_coordination_requirements.py target/debug/composer-decompose-requirements.exe qwen3.5:0.8b <new-report.json>

The 49/62 previous report uses a different corpus and cannot establish a before/after improvement on this fresh set. The prior nine cases were not rerun in this slice. Review against repository standards: isolated advisory change, no new dependencies or weakened construction gates. Spec review: narrow coordination safeguard verified, general classification of intact shared-object and conditional clauses failed. No independent reviewer or human-adjudicated labels. Do not promote the hybrid engine. Next: distinguish stated product behavior from context in intact clauses, verify condition preservation and independently labeled holdout performance.
