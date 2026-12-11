# Large JavaScript module export-root recovery

Trial 3 imported both exact reviewed bundles and passed the Python component preflight, but JavaScript materialization rejected a module containing 12 top-level function/class symbols under the eight-seed cap.

The fix uses existing syntactic default-export binding evidence when a large JavaScript module exceeds the cap. It requires one uniquely resolved top-level function and retains the original full-file capsule boundary and independent behavioral contract gates. Small-module selection remains unchanged. This is a narrow default-binding recovery, not proof of general export enumeration or runtime behavior.

Validation on Windows: after rebasing onto concurrent main 44049d2, cargo test -p composer-orchestration --lib --locked --offline -j 1 returned 335 passed, 0 failed, 96 ignored. The new first-party test covers late public exports, ambiguous/nested-only exports and exact whole-file preservation. The opt-in static reviewed bundle test passed separately in 1.32s (one test; 430 filtered), using the exact previously authorized source bytes, without executing them.

Static proof: repository https://github.com/miktam/sizeof.git, pin eea97ce853db3820e55eb219d41510698b72fca3, tree c50aa739daffb48b2ff427cfeaeeb59bae0d3f4f, bundle SHA-256 23552aa771ca0f0b09fa4336a4c55ff713c0dd35d204e610878c8619c8c2d77d. Observed 12 top-level symbols, selected one seed (sizeof), statically mapped runtime export default, one source file and three verified capsule files. Commit/tree/origin, reviewed file hashes, license evidence and cleanup verified. Final capsule manifest SHA-256 6bfd12458b349501708d3d1c745e3902829f1624c5a43361c5841405bd3a1159; the earlier static run also passed with a different manifest hash, so this does not establish byte-reproducible capsule manifests.

No new application trial, upstream execution, dependency changes or authorization consumption. Application acceptance remains 0/15. No deployment; CI skipped. Next: freeze a rebuilt constructor and fresh packet for an explicitly authorized trial.
