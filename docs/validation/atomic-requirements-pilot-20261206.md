# Source-linked atomic requirements pilot — 2026-12-06

## Scope and design

Experimental advisory API and opt-in CLI only. It is not connected to source discovery, admission, architecture execution or application construction. Original text is retained verbatim with SHA-256 identity and ordered UTF-8 byte offsets. The model proposes exact source fragments and labels (functional, constraint, exclusion, dependency, optional, context, unresolved). Rust validates a bounded contiguous partition modulo inter-fragment whitespace; unknown output fields, fabricated or omitted text, reordering and empty fragments are rejected. The model has no execution or verification authority. Classification and safe semantic splitting are not established by source integrity.

Bounds: 4000 input bytes, 128 atoms, three schema/validation attempts, no cloud fallback in the CLI. Existing provider transport and structured schema are reused. Shared subject and conditional context remain in the retained source; a valid partition is not proof that each fragment is semantically atomic.

## Reproducible verification

- Red: cargo test -p composer-orchestration --lib atomic_requirements::tests --locked --offline: 1 passed, 1 failed (feature stub refused positive case).
- Green: same command: 2 passed, 0 failed.
- cargo build -p composer-cli --bin composer-decompose-requirements --locked --offline: exit 0.
- Ran freshly built orchestration test binary with --test-threads=2: 225 passed, 0 failed, 65 ignored; exit 0.
- Scoped rustfmt check and git diff --check: exit 0. Full workspace tests were not rerun in this slice because other local Cargo builds were active.
- Live: python tests/test_live_atomic_requirements.py target/debug/composer-decompose-requirements.exe qwen3.5:0.8b docs/validation/atomic-requirements-live-pilot-20261206.json
- First attempt blocked by local RAM guard (1.84 GiB free). Retried when 3.29 GiB was free. Live runner exited 1 after 57.83 seconds.

## Actual live results — failed semantic acceptance

Three authored application specifications, with hand-specified expected anchors and kinds withheld from model prompts. All three produced exact source-valid drafts. Complete case acceptance: 0/3; distinct correct atoms: 10/19. Ceramic workshop 4/6, seed library 3/7, acoustic survey 3/6. Functional 0/8; dependency 1/2; constraint 3/3; exclusion 3/3; optional 3/3. Raw drafts, expected anchors, observed matches, binary SHA-256 and per-case timings are retained in atomic-requirements-live-pilot-20261206.json.

The model labeled all compound actor/action sentences as context and did not split the required actions. One explicit dependency was labeled constraint. This is a failed pilot, not independent human-adjudicated evaluation or a proof of generalized capability. The model was not trained on the pilot; these authored specifications are not proven unseen by model pretraining. No new application was constructed or published. Do not integrate this prototype into construction or claim semantic acceptance until distinct functional actions, scope, and dependencies pass a fresh holdout with independent behavioral checks. Further live comparisons were deferred when available RAM again fell below 2 GiB and other tasks were running.

## Next experiment

Separate evidence-bounded clause segmentation from semantic classification; explicitly distinguish stated product behavior from background and preserve condition/negation scope. Compare against the retained 0/3 baseline and evaluate on new domains and independently labeled specs. Keep the existing application acceptance and source authorization gates unchanged.
