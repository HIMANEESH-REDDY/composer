# Advisory engineering memory

The existing architecture scheduler supports optional local repair history:

```powershell
composer execute-architecture --plan plan.json --bindings bindings.json --repair-bindings alternatives.json --output execution.json --engineering-memory .composer-history
```

Only the order of already reviewed repair alternatives changes. A known verified
alternative is preferred over an unobserved one, which is preferred over a
known retryable failure. Conflicting observations are neutral; ties retain
the original order. Primary bindings, independent contracts, admission,
provenance checks, and execution budgets are unchanged. History does not
grant permissions, skip a fresh engine invocation, or establish verification.

The directory must be local and controlled by the operator, outside untrusted
source trees. Each observation is a deduplicated empty marker keyed by a
SHA-256 digest of the exact plan, decision, and binding fingerprint. No raw
requirements, diagnostics, paths, model outputs or credentials are written.
The hashes are not a confidentiality boundary. Observations are deliberately
not shared across different plan fingerprints. Infrastructure and policy
failures are not learned as repair failures. Non-verifier execution successes
are not learned as verified successes.

Reads are bounded by the reviewed alternative limit, with no directory scan.
Storage grows with distinct observations; periodically remove the directory
to clear history. No retention automation, cross-project learning or
model-assisted regeneration integration is included. The CLI rejects combining
this option with model-assisted regeneration. Existing CLI calls are unchanged
without the flag. History is advisory even if stale or tampered with.
