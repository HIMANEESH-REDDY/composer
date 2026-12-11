# Live compiler admission — 2026-11-30

Original Composer working tree (HEAD 1bd18f5, uncommitted changes).
Command: python -u tests/test_live_compiler_admission.py with COMPOSER_SEMANTIC_MODEL
pointing to the pinned NightJar INT8 ONNX snapshot.
Docker image: rust:1.99-slim (local).

Target: rust-lang/cfg-if at 14432a28e180ec717933714aed7828fc7ed2fd29.
Reviewed upstream: num-traits 0.2.19. Signature: ported(u32,u32,u32)->u32.

- MulAddAssign::mul_add_assign: compiler admission rejected.
- MulAdd::mul_add: compiler admission accepted, sole semantic ranked candidate.
- Selected candidate: MulAdd::mul_add, independent target tests passed.
- Original source and target unchanged.
- Exit code 0, measured test-process duration 33.27 seconds (includes setup).
- Previous attempt failed closed at NightJar memory admission (1489 MiB available;
  minimum 1536 MiB). No guard changes made.

This is one live positive/negative pair, with reviewed pinned archives and offline
Docker verification. It is not an unrestricted candidate-discovery or universal
semantic-equivalence claim. The test uses temporary outputs, so it does not retain
the complete generated project or raw compiler logs.
