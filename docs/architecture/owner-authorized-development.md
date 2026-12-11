# LLM-assisted owner-authorized development acceptance

The project owner has selected a separate development authorization policy. LLM findings are advisory, not a human reviewer or automatic approval. Independent human certification remains mandatory for production release (issue #35 and independent-security-review-evidence.md); source review issue #40 remains open for independent certification. Historical review packets are evidence, not authorizations.

## Development gate

1. Retrieve exact source revisions and complete runtime dependency closures. Verify source/registry correspondence, archive and file digests, manifest identity, license and notices, known vulnerabilities, import/module-load behavior and relevant security findings. Resolve substantive findings or restrict scope with a documented owner decision. Review model claims against literal source; record unsupported claims and uncertainty. Never include independent expected output values in model prompts.
2. Owner reads the exact evidence and explicitly authorizes specific source revisions, dependency cache contents and immutable runtime image IDs for isolated development only. An assistant or review model must not produce an authorization decision on the owner's behalf. A policy change alone is not source approval.
3. Use the existing runner with externally supplied reviews, an owner-authored attestation, and the existing isolated Rust admission and verification gates. Actual execution, independent component and graph contracts, required dependency provisioning, and atomic publication determine development acceptance.
4. Retain successful bundles and repeat three times in separate report directories. The reports distinguish development scope from production certification. Do not call the product production-ready until separate independent human review and release gates pass.

## Operator inputs

The existing reviews JSON maps benchmark case names to python_image_id, node_image_id, approved_sources (exact repository/commit/license_reviewed), and manifest_provisioning (absolute python_cache and npm_cache directories). For owner mode, it must contain only externally authorized source revisions and reviewed cache roots. No real source approval or cache authorization is supplied by this document.

Create a separate owner attestation with these fields:

- scope: owner-authorized-development
- decision: authorize-isolated-development
- owner: actual authorizing owner identity
- date: ISO calendar date
- reviews_sha256: SHA-256 of the exact reviews JSON bytes
- evidence: bounded text identifying actual reviewed source/closure evidence, LLM advisory reports, deterministic checks and outstanding findings/limitations
- cache_sha256: map from each authorized case name to python_cache and npm_cache digests

Compute the review file digest with Get-FileHash -Algorithm SHA256 in PowerShell. From the repository root, compute a cache digest using:

    python -c "import sys; sys.path.insert(0, 'tests'); from run_cross_registry_remaining import cache_digest; print(cache_digest(sys.argv[1]))" "C:/absolute/reviewed/cache"

The cache digest is SHA-256 of compact JSON containing sorted relative regular file paths and their SHA-256 hashes. The runner copies the exact reviewed bytes to a bounded trial-local snapshot before launching the existing CLI; changed bytes, unsafe links or exceeded budgets fail closed. Empty cache snapshots are permitted for dependency-free slots, but required dependency caches must satisfy the existing provisioner. The attestation is a trusted local operator statement, not a digital signature, verified identity or automated legal/security certification. Keep the original owner decision and review evidence separately. No secrets in the attestation.

Run from the repository root after the owner has supplied and approved actual inputs:

    python tests/run_cross_registry_remaining.py <built-exe> <new-report-dir> --reviews <owner-reviewed.json> --owner-authorization <owner-attestation.json> --case <approved-case> --retain-bundles

The runner records authorization_scope and independent_release_certified=false; successful owner-mode retained bundles also contain development-authorization.json. Existing external-review inputs continue to work and are also reported as development outcomes, not production sign-off. The native CLI admission API is unchanged; this is a workflow/runner control, not a new identity or access-control security boundary.
