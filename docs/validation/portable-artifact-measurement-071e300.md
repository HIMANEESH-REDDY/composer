# Portable pre-execution artifact measurement

Base 071e300bb534a6d719cff3d904b089bb011fe26c.

The integration layer measures actual regular files within two separate
trusted frozen staging directories: reviewed capsule and dependencies.
Inventory limits are 64 MiB aggregate per root, 32 MiB per file, 1 MiB
for the root manifest, 4096 entries, bounded depth and relative paths.
Hashes use bounded reads. Linked/reparse entries, nonregular files,
case-fold collisions, unsupported path names and overlapping roots are
rejected. Empty directories are not included in the fingerprint.
The exact reviewed manifest and existing capsule verifier are checked;
all listed files must match the measured inventory and no unlisted
files may remain. Repository/commit declarations, reviewed entrypoint
and independent contract-file digest must correspond to the review.
The implementation fingerprint binds the full file inventory, entrypoint
and source/target language. A separately domain-separated fingerprint
binds the staged dependency file inventory, including an explicit empty
directory. The runtime image must be pinned by immutable ID; bounded
read-only Docker inspection must return exactly that ID.

The orchestration layer exposes prepare_from_staged_artifacts, which
maps measured implementation and staging fingerprints plus the observed
runtime image digest into a candidate portable binding. The separate
approval gate remains mandatory. The wrapper is compiled but has no
dedicated end-to-end invocation test in this iteration.

Windows locked offline qualification:
- composer-integration --lib adapter_evidence::: 10 passed, 0 failed,
  one read-only runtime inspection test ignored in the default run.
- composer-integration --lib portable_measurement_inspects_actual_pinned_runtime
  -- --ignored --nocapture: 1 passed, 0 failed. Actual Docker 29.10.1
  inspected the cached image and rejected a nonexistent immutable ID.
- composer-orchestration --lib portable_execution_binding::: 13 passed,
  0 failed, one internal child entrypoint ignored by the parent harness.
- Combined exit zero: 24 passed, zero failed; enclosing command 130.78 s.

Observed first-party fixture capsule: 3 files, implementation SHA-256
0528040a7735d19a11813633fc14a5ab1930ca1eb97df2e4dccc8b4a8b88462e.
Empty dependency staging SHA-256
c606c3344c20328b02465bb21ddb99f9c3ef17748530683ea883d412f9cf57a4.
Observed local image ID
sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7.
Other first-party tests confirm deterministic repeated measurement,
changed dependency bytes change the dependency fingerprint, mismatched
runtime observation fails, and changed source/unlisted files/overlapping
roots are rejected. Source provenance in fixtures is synthetic.

Trust boundary: staging directories and ancestors must remain frozen
and trusted during measurement and subsequent use. This is not a
defense against concurrent hostile path replacement, proof of complete
dependency closure, upstream authenticity, remote attestation, runtime
loaded-code identity or behavioral verification. No container was started.
The new API is not wired into production dispatch. Storage quotas,
rollback and power-loss durability remain open. No dependency changes,
third-party execution or deployment. Remote CI skipped to avoid
additional unapproved upstream trials.

## Post-rebase qualification

Concurrent list-projection preflight commit 15b83eeeca4d154e54ecf475fddb9fe5405c81c3 preserved. Combined tested tree cafa78a2df90f06e5e12fab79b39a76e49496c8e passed 10 adapter-evidence tests, 1 explicitly run read-only Docker inspection, 13 portable binding tests and 7 library-process tests (31 passed, zero failed, 17 opt-in library runtime tests not run; internal child entrypoint invoked by its parent tests). Combined exit zero; 108.84 seconds. Fresh fixture implementation SHA-256 c0e7a8858617df58cb69aff37f2193e94529cdb2f292ec4b2c74ddeb5456615a. Dependency staging and immutable runtime digests unchanged. The fixture manifest contains per-creation metadata, so fresh fixture digests need not match. Receipt-only amendment does not modify compiled source.
