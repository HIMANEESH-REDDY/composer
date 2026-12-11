# Adapter selection P0

Select a candidate route for one capability edge with the integration crate's
select_adapter API. The caller provides a reviewed set of route candidates for
the same source/target languages and the evidence required by that route.
Ranking is deterministic: native Rust import (opt-in), isolated JSON process,
bounded C++/Python FFI. WebAssembly and API integration are explicitly blocked
until a verified execution runner exists. API code generation is not API runtime
acceptance. Missing evidence prevents selection; no unsafe fallback.

Selection is advisory: it does not verify a source hash, perform license review,
authorize execution, synthesize a contract, or attest that integration passed.
The caller must use the existing route-specific verifier and independent tests.
The process bridge assumes an already reviewed JSON interface; arbitrary
language pairs are not automatically converted. The FFI candidate assumes
a reviewed supported ABI inside the existing isolated harness.

Run:
    cargo run --offline --locked -p composer-cli --bin composer-select-adapter -- --spec examples/adapter-selection.json
    cargo test --offline --locked -p composer-integration --lib adapter_selection::tests

The example evidence is illustrative, not actual source review. CLI reports
a recommended or blocked plan; both explicitly report no authorization and
no integration verification. Full integration and live multi-repository
acceptance remain separate gates.

## Artifact-backed process selection

Use CLI mode observe_process with capsule, contracts (JSON array of
PolyglotContractCase), review (ProcessAdapterReview), and optional policy.
The observer hashes and checks the actual capsule, exact contract bytes,
entrypoint membership and the review's pinned revision, then inspects the
local immutable Docker image without running it. A stale review, tampering,
missing runtime, mutable tag or inconsistent contract blocks the route.
The review is still supplied by a reviewer; the observer does not attest
upstream authenticity or independently establish semantic/legal approval.
Policy-only mode remains explicitly unchecked and non-executing.
Other adapter routes still require route-specific artifact collectors.

## Artifact-backed bounded C++/Python FFI selection

The observe_ffi mode binds the review's exact capsule and contract hashes
to an OwnedNativeAbiSpec, ordered list of one to eight flat .cpp units,
and SHA256 of that spec, units, and generated ABI draft. A review supplies
source_review (the same fields as ProcessAdapterReview, with entrypoint set
to the reviewed header, source=cpp, target=python), signature,
translation_units, and abi_sha256. Use fingerprint_ffi with signature and
translation_units to obtain the digest before independent review.

The observer checks header/unit membership, generated path collisions,
contract JSON shape and arity, and an immutable local image ID.
It does not compile the ABI or establish that the image contains g++ and
Python. The actual isolated native ABI verifier must still run before any
integration claim. Runtime capability, dependency, license and contract
review assertions remain explicit. The fingerprint is not a signature.
Other routes and upstream Git object comparison remain separate tasks.

## Discovery integration: advisory boundary assessment

Public Python/JavaScript process discovery now evaluates all five route
kinds against the Rust JSON orchestration boundary. The report includes
adapter_assessment alongside pinned-candidate protocol hints. Exact source
license approval only supplies the license assertion; the remaining
evidence is deliberately unavailable at metadata inspection time.
No route is selected solely from discovery metadata. This performs no
additional source acquisition, runtime probing or execution.

After an existing approved process component passes independent preflight,
the construction report records the actual process_bridge route and
the count of verified cases under adapter_evidence, alongside the
original advisory assessment. This records the existing execution path;
it does not claim the new selector authorized execution, prove independent
upstream authenticity or enable native/FFI/WASM/API dispatch. Existing
approval matching, preflight gates and packet inputs are unchanged.

## Reviewed execution dispatch

The orchestration library exports dispatch_reviewed_adapter(packet,
approved_sha256). The exact JSON packet contains options (reviewed
PolyglotOptions for two to four surrounding components),
base_manifest_sha256 (one digest per surrounding component),
after_component (insertion index), contracts (one to 32 independent
cases), and routes (one or two alternatives with kind process_bridge
or ffi, capsule and the corresponding ProcessAdapterReview or
FfiAdapterReview). Both alternatives must describe the same repository,
commit, source language, Python JSON boundary and contract set.
The contracts hash is SHA256 of the serde_json::to_vec serialization
of the typed PolyglotContractCase array.

The caller must obtain the exact packet digest through independent
review. This digest is an integrity binding, not a signature or proof
of reviewer identity. The dispatch function copies only verified
manifest-listed artifacts into fresh scratch capsules, checks their
exact digests, observes route-specific evidence and uses the existing
offline-only selector. It prefers a reviewed process bridge over a
reviewed C++/Python owned ABI alternative. Missing evidence can block
one route; mismatched artifacts abort dispatch. Once execution starts,
a behavioral failure is returned rather than triggering another route.
The existing isolated verifier still controls publication.

This is a bounded library API, not yet called automatically by the
public discovery constructor. Process execution supports Python,
JavaScript and C++ in this slice; native FFI dispatch supports the
owned scalar/vector signature format. Structured ABI dispatch,
native imports, WASM, API and broader discovery integration are not
implemented here. No model or metadata can grant review authority.

## Explicit handoff from public process discovery

The discovery CLI retains its existing discover and construct modes.
The new explicit handoff command is:

    composer-discovered-graph dispatch <approved-packet-sha256> <packet.json> <discovery-report.json>

Use the exact saved JSON output of the existing discovery-only command.
After independent review of the capsule, source, interface, runtime,
contracts, surrounding components and destination, the dispatch packet
may include discovery_binding: {report_sha256, slot}. report_sha256 is
the SHA256 of the exact saved report bytes; slot is the candidate's
numeric discovery slot. Obtain the approved packet digest independently,
after including this binding. Do not generate approvals from discovery
or model output.

The handoff accepts exactly one Python or JavaScript process route whose
reviewed repository URL, commit, language and entrypoint match exactly
one candidate in that slot. Duplicate slots/candidates, missing or
changed reports and wrong packet digests are rejected. Discovery reports
must identify themselves as discovery-only, non-authorizing and
behavior-unverified. A discovery-bound packet cannot enter the older
dispatcher without its report. Successful validation calls the existing
reviewed dispatcher, which rechecks capsule hashes, contracts, runtime
and independent review before executing and publishing.

This is an explicit reviewed handoff, not autonomous acquisition or
review. The report is untrusted and its digest is not a signature;
a caller can fabricate a report but cannot thereby satisfy independent
artifact review. The existing graph constructor is unchanged. Current
public discovery inventories do not expose native ABI candidates.

## Static capsule preparation

    composer-discovered-graph prepare <discovery-report.json> <preparation-request.json>

PreparationRequest fields: report_sha256 (exact report bytes), slot,
candidate_index (zero-based), interface (description, input and output
described fields), output_root (new absolute destination).
Field kinds are text, integer and boolean. The slot description must
match the supplied interface description. Preparation selects a pinned
Python or JavaScript candidate from an unprivileged report, rejects
ambiguous identities and unsafe paths, and uses scoped public Git
acquisition and static capsule extraction. The output contains capsule/
and preparation.json with manifest hash, source commit/tree, license
evidence and unresolved imports. Checkout cleanup and re-verification
precede publication of the review bundle. This is not publication of an
executable application. The report is caller-supplied, not authenticated.
No model call, package installation, source execution or review grant
occurs. The human reviewer must still review the source, dependency
closure, interface, runtime and independent contracts before dispatch.
A library callable may require a separately reviewed generated bridge.

## Prepared callable draft

    composer-discovered-graph draft <callable-draft-request.json>

The request contains capsule_root, capsule_manifest_sha256, entrypoint,
interface (one scalar input and one scalar output), optional symbol, and
output_root (new absolute destination). The bounded static callable
inventory filters explicit type contradictions; unknown types remain
unverified. A unique compatible callable is selected automatically;
otherwise a compatible explicit symbol is required. The renderer emits
a deterministic Python or JavaScript bridge into a derived capsule,
preserving the parent files and recording parent and bridge digests.
No runtime, model or upstream code is invoked during drafting. The
generated entrypoint is not upstream commit content. Independent review
of the derived bytes, contracts, dependencies and runtime remains
mandatory. Discovery-bound dispatch of generated entrypoints still
requires a separate binding implementation.
Root-level regular-file LICENCE, LICENCE.* and LICENCE-* evidence is
now recognized alongside LICENSE; collection does not grant license review.

## Discovery binding for generated callable bridges

An explicitly reviewed dispatch packet may now include an optional
discovery_binding.derived object containing parent_capsule,
parent_manifest_sha256, source_entrypoint, interface, and symbol.
The discovery report must match the original source entrypoint and
slot interface description, not the generated executable filename.
The process route's review still binds the derived capsule manifest,
generated entrypoint, contracts, repository, revision and runtime.

Before invoking any runtime, the dispatcher snapshots the parent,
regenerates the bounded callable draft in a private temporary directory
and checks that the derived manifest, executable entrypoint, repository
and commit exactly match the approved route. The separately supplied
derived capsule must also pass the existing snapshot and observer
checks. The original report, parent and derived manifest hashes are
covered by the exact approved packet digest. Reproduction does not grant
approval, establish signer identity, independently certify Git provenance,
or establish behavior. No additional route is tried after execution
failure. Existing direct process and owned FFI dispatch remain unchanged.

The CLI uses its existing dispatch mode. This is an explicit reviewed
handoff, not autonomous public discovery, arbitrary signature inference,
or authenticated approval. Unknown type aliases remain unsupported.
