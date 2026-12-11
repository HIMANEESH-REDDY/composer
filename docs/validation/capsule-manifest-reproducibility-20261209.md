# Deterministic capsule manifests — 2026-12-09

## Design and compatibility

Source capsules use a domain-separated SHA-256 of the compact serialized schema-1 manifest with the ID empty and creation timestamp zero. Zero explicitly means wall-clock creation time not recorded. Unresolved imports and unfollowed references are sorted, preserving multiplicity. Existing random scratch directory names remain unchanged; existing schema-1 capsules remain readable. The derived scalar bridge identity and parent manifest hash remain bound to the exact parent manifest and generated bridge bytes. Neither content IDs nor file hashes are authenticity signatures or execution approvals. Historical trial artifacts and authorization packets remain untouched.

## Observed Windows validation

Base revision: c0404359e7558a2f032112d37580c78cf36651d1. Locked offline builds/tests. Intelligence: 32 passed, 0 failed. Orchestration: 335 passed, 0 failed, 97 ignored. Separate opt-in static test: 1 passed, 6.13 seconds. Two independent offline checkouts each of the previously reviewed casefy and sizeof bundles; all source provenance/file digests verified. Static scalar bridge preparation uses a fixed test-only selector, no model inference or upstream execution. Parent and derived manifest bytes matched across both repetitions for both languages.

| Component | Parent SHA-256 | Derived SHA-256 | Derived files verified per repetition |
|---|---|---|---:|
| Python | 06205a9d42a34efed0033b45ddcdad353e63098d9b369ed17b2f8768f50022c9 | 2c320e18425487c6148ad3c541db1244459d4c71a9512b825335067189f13f32 | 5 |
| JavaScript | 16ed7fc964d0a3cd17358b7dc4bb897d288b1e70bde72796bb48aa17bb94343f | ca23429c6d00394b11deb986534deb7a1ad00bb828c0b8a2f4198a2488564a24 | 4 |

The first-party regression also checks stable IDs despite graph order changes, and differing IDs after changing description or file bytes. Scope: same-platform static manifest reproducibility; cross-platform equivalence, live end-to-end reproducibility with the new binary, unfamiliar application generalization, full architecture acceptance, and production release certification remain unverified. Previous 3/3 identifier trials qualify only their frozen constructor. No new upstream execution, construction attempts, dependency changes or deployment. CI skipped.
