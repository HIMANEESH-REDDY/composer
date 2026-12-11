# Adapter selection and artifact observation verification

Base tested: 685da58ecf83466a8d765788c011b9c73acdf35b.

Windows, offline locked Cargo builds:
- composer-integration --lib adapter_: 17 passed, zero failed.
- composer-integration --lib polyglot_graph::tests: six passed, zero failed,
  one opt-in live Docker test ignored.
- composer-select-adapter CLI built and ran both modes (exit zero).

The first CLI execution on the preceding local revision failed because
JavaScript's serde enum spelling was java_script. Explicit stable spellings
and a regression test corrected this. The example policy-only invocation
selected process_bridge, blocked WebAssembly, and reported unchecked
evidence, execution_authorized=false, integration_verified=false.

Read-only observation of the retained H14 Python component from the
previously published application:
- Capsule manifest SHA256 f8ce623bcb19d27e4dc848b3091edd4e4779246cedd6fc95ff37c177e05b4ae5.
- 14 capsule files verified; three contract cases reconstructed from the
  historical acceptance record, SHA256
  6968f212b95199dbe478cf9e74c47eed84172ddaeb156a5ff7a0a772fd5d71e5.
- Recorded immutable local runtime present.
- Exact artifact/revision/entrypoint matching passed.
- Explicit negative control: all four human-review flags false; selection
  blocked. No historical consent was reused and no source code was executed.
- Upstream authenticity attested=false; execution authorized=false;
  integration verified=false.

This is static artifact verification, not a new H14 behavioral trial.
The five observer regression tests use locally authored fixtures and an
injected runtime probe. The real CLI observation uses Docker image inspect.
Route recommendations are advisory; the review record is not a signed
attestation, and source-revision metadata is not independently compared
against upstream Git objects. Only the process route has an artifact
collector. WebAssembly, generic APIs/gRPC, automatic discovery dispatch,
and fresh live multi-repository acceptance remain outstanding.
