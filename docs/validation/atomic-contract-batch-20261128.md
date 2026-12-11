# Strict contract-driven batch (local acceptance)

## Command

```powershell
composer compose-discovered-batch C:\path\to\target --plan C:\path\to\plan.json --inventory C:\path\to\reviewed-inventory.json --registry-cache "$env:USERPROFILE\.cargo\registry" --output C:\path\to\new-output --license-reviewed
```

The input target must already contain each independent contract test. The plan is a JSON array of 2-5 distinct aliases and contract paths, for example:

```json
[
  {
    "query": "string similarity",
    "target_alias": "ported_similarity",
    "target_signature": "ported_similarity(&str,&str)->f64",
    "contract_test": "tests/composer_similarity_contract.rs",
    "api_kind": "scalar",
    "disable_default_features": true
  },
  {
    "query": "iterator equality",
    "target_alias": "ported_equal",
    "target_signature": null,
    "contract_test": "tests/composer_equal_contract.rs",
    "api_kind": "generic",
    "disable_default_features": true
  }
]
```

Use the existing reviewed inventory schema 2, with exact release digests for every resolved registry package, including target dependencies, optional dependencies and transitive dependencies. Review pins independently; never treat a discovery result or an observed cache hash as automatic approval. Prefetch required artifacts with Cargo without building upstream code on the host.

The batch resolves the lock in the restricted Docker runner, checks exact archive and extracted-source bytes against the approved pins, and runs the locked offline all-targets verifier without lock repair. It checks the lock and archive closure again before publication. Future contracts are held aside only in disposable staging copies, restored byte-for-byte in their stage, and included in the final full test suite. Only a final rename publishes the requested new directory. Prior source and target are not modified.

## Limits

- Compiler/behavior checks can select reviewed scalar functions that do not lexically match the query; query ranking is still advisory. No general intent inference.
- Only standalone registry-only packages with auto-discovered tests. Git/path/workspace dependencies are refused in this strict mode.
- Lockfile coverage includes optional packages, not proof of actual feature/target coverage or publisher signatures.
- Registry cache is read-only in Docker but remains mutable on the host. Before/after comparisons do not remove all host TOCTOU risks.
- Normal-error rollback is tested; no power-loss or process-abort crash recovery guarantee.
- The independent test benchmark deliberately asks for an incompatible lexical candidate and uses a different behavioral oracle. That tests recovery, not natural-language interpretation.

Machine-readable actual results are in `atomic-contract-batch-20261128.json`.
