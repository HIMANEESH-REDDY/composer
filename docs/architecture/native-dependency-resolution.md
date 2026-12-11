# Native dependency resolution execution binding

The existing scheduler accepts a manual `resolve_native_dependencies` binding
for an interface decision, with ecosystem, requirements (string-to-string map),
absolute cache path and reviewed_local_cache=true. The operator configures
COMPOSER_NATIVE_PYTHON (absolute trusted Python executable) and
COMPOSER_NATIVE_CACHE_ROOT (absolute root containing dedicated reviewed caches).
The integration crate embeds the repository resolver script at compile time.
Model-assisted binding admission explicitly refuses this operation. The engine
records resolution-only execution evidence, never independent behavioral
verification. Fresh decision IDs prevent reuse across separate resolution
decisions in one scheduler invocation. The report is not yet consumed by the
polyglot build runner; third-party package installation and ABI validation are
separate outstanding gates.

This path uses trusted local tools and reviewed caches. Native Python, npm,
Go, and pkg-config invocation is not OS-network-isolated; native offline
options and source restrictions are not a hostile-input security boundary.
C/C++ recipe evaluation must run inside an independently reviewed,
network-disabled container, not via host Conan recipe execution.

## C/C++ package planning

The explicit conan and vcpkg modes require COMPOSER_NATIVE_CPP_IMAGE_ID set
to a reviewed locally available immutable Linux image ID. A Conan cache must
contain approved recipes and profiles; recipe graph evaluation runs only in the
resource-bounded Docker container with network disabled and no host credentials.
A vcpkg cache must contain a reviewed local registry checkout, including its
Git objects and composer-baseline.txt (40-character baseline commit). The image
must contain /usr/local/bin/vcpkg. Manifest mode uses minimum constraints, not
overrides that could suppress transitive version constraints; the plan is
rejected if the requested direct version is not selected. Both produce planning
evidence only, not package installation, complete archive provenance, ABI or
behavioral verification. No independent containment or live Conan/vcpkg result
has been established. Cache copy may exceed the 768 MiB work tmpfs, in which
case resolution must fail, never expand resource limits automatically.

Native acceptance workflow exercises real pip/npm/Go/pkg-config tools and
requires no skips in the selected cases. C++ package-manager live acceptance
requires separately provisioned reviewed caches and images. The 30-repository
Rust behavioral jobs are separate from these resolver tests.

## Dependency-aware polyglot compiler (opt-in)

The CLI accepts `composer-polyglot --spec <options.json> --dependency-spec <requests.json>`.
The new manual scheduler binding is `verify_polyglot_with_dependencies` with
options and dependency_requests. Each request has component_index (zero-based),
ecosystem, requirements, cache, reviewed_local_cache. Model-assisted admission
refuses this binding. Each request is resolved through the existing resolver;
Python universal wheels are copied and SHA-256 checked, locked with hashes,
then installed offline inside the exact runtime container before each contract.
C/C++ pkg-config locks check package versions and public/private dependency
edges against metadata in the reviewed runtime image, then link using a bounded
set of include/library flags. Installed native binary content is trusted via
image ID, not independently package-hashed. Resolver host and runtime platforms
may differ; unsupported wheel types, unavailable packages, changed edges and
missing constraints fail closed. No build occurs on the host.

All component and pipeline cases must still pass before atomic publication.
Reports are embedded in evidence; cross-group replay deliberately refuses these
bundles until dependency identity inputs are wired into the replay API. Node,
Go, Conan and vcpkg are not yet admitted as compile-time dependencies. Real
Conan/vcpkg planning evidence is tested separately by
`python tests/test_live_cpp_package_planners.py` with operator-provisioned
COMPOSER_CONAN_CACHE, COMPOSER_CONAN_IMAGE_ID, COMPOSER_CONAN_LIBPNG_VERSION and
the analogous COMPOSER_VCPKG_* variables. The real package gate requires
libpng and its transitive zlib, and rejection of a nonexistent package.
The ignored Rust test live_dependency_aware_polyglot_real_packages exercises
requests/idna and zlib with independent contracts and wrong-oracle rollback.
It requires the existing native resolver environment, COMPOSER_REQUESTS_WHEELHOUSE,
COMPOSER_ZLIB_PC_CACHE, COMPOSER_ZLIB_VERSION, and exact reviewed Python/GCC
image IDs. These fixtures have no live result until executed successfully.

## npm and Go module archives

The dependency-aware binding also accepts npm for JavaScript/TypeScript and go
for a single Go source-file entrypoint (not a go.mod project). npm resolution
records SHA-512 archive identities, then stages only the corresponding content
files in a temporary npm cache. The immutable runtime executes npm ci offline,
with lifecycle scripts disabled, validates the lock and dependency tree, then
runs the copied source. Optional and platform-specific lock nodes are rejected.
Go resolution records the exact go.mod/go.sum, selected module graph, and
SHA-256 of downloaded proxy files. The runtime downloads exclusively from that
read-only local proxy, compares selected modules and lock bytes, runs go mod
verify, and compiles with -mod=readonly before executing the contract. No source
project go.mod is silently rewritten. Missing artifacts fail closed, even when
metadata-only planning succeeds. Package identity depends on operator-reviewed
caches; Go checksum-database verification is not established. These paths still
require real immutable-image contract acceptance.

The opt-in test `live_npm_go_dependency_aware_pipeline` exercises public
is-odd 3.0.1, its is-number dependency, and github.com/google/uuid v1.6.0
with two end-to-end cases and wrong-oracle rollback. It requires
COMPOSER_IS_ODD_NPM_CACHE, COMPOSER_UUID_GO_PROXY, COMPOSER_NODE_IMAGE_ID
and COMPOSER_GO_IMAGE_ID in addition to the operator resolver settings.
A Linux native smoke confirmed Go 1.23 normalizes whitespace in proxy
.info JSON; therefore the resolver compares Version and Time and freezes
the SHA-256 of the original proxy file rather than incorrectly comparing
raw cache bytes. No live Docker claim is made by this smoke test.

## Cargo resolution-only bridge

The manual native resolver now accepts ecosystem \`cargo\`. Configure
\`COMPOSER_NATIVE_CARGO\` with an absolute trusted toolchain Cargo executable
(not a rustup shim), and supply a reviewed local-registry directory with an
\`index/\` tree and matching \`.crate\` archives. The registry is not the user's
Cargo home. A temporary Cargo home replaces crates.io with that registry and
runs \`cargo generate-lockfile --offline\` against a generated manifest.
The resolver checks all selected archive SHA-256 values against the lockfile
and returns exact package identities, dependency references and the lockfile
hash. It does not compile crates, execute build scripts, install packages,
establish independent publisher authenticity, or provide OS-level network
isolation. Feature selection, Git/path requirements, and dependency-aware
Rust execution are not implemented by this bridge.

Run \`python tests/test_cargo_native_resolution.py\` using Python 3.11+.
To enable the opt-in real-cache case, configure \`COMPOSER_NATIVE_CARGO\` and
\`COMPOSER_CARGO_FIXTURE_HOME\` with an approved crates.io Cargo home containing
the test's pinned packages. The fixture copies only selected index records and
verified archives to a disposable local registry. It checks transitive
resolution, reproducibility, unchanged input cache, missing versions and
archive tampering. The scheduler bridge regression also tests rejection of
unreviewed Cargo requests. None of these tests substitutes for a compiled
application or full scheduler acceptance.

## Cargo locked execution and component-scoped closure graph

The dependency-aware runner accepts Cargo for a root Cargo.toml in a simple
edition-2021 single-package binary with string version constraints matching
the reviewed request. It stages only selected crate archives and index
records, checks archive and lock hashes, binds the probe lock to the
component package identity, and runs Cargo locked/offline inside the
existing resource-limited, network-disabled container. Workspace, feature,
path, Git and arbitrary manifest settings remain unsupported.
All closures are prepared before the first component contract executes.
The published evidence includes a component-scoped graph with pipeline-order
and closure-membership edges, package identities and native evidence.
Differing versions in separate components are retained rather than globally
unified; the graph reports those version variants. Native edge expressions
are not yet normalized to selected-version package edges. Native solver
failure aborts the transaction; no constraints are silently relaxed.
The live test live_cargo_dependency_contract requires COMPOSER_CARGO_LOCAL_REGISTRY,
COMPOSER_RUST_IMAGE_ID, COMPOSER_PYTHON_IMAGE_ID and the existing native resolver
configuration. It verifies an actual itoa dependency in a Rust-to-Python
pipeline and refusal to publish on a wrong final oracle.

## Normalized package references and bounded recovery

The component-scoped graph now includes Cargo lockfile references, Python
unconditional PEP 508 package-name references (PEP 503 normalization), npm
nearest-ancestor lockfile references including peers and optional dependencies,
Go selected module paths with original minimum-version references, and
pkg-config public/private edges. Conditional Python requirements and missing or
ambiguous targets are recorded under unresolved_native_references; the
package_edges_normalized flag is false if any such reference remains. This
does not assert that all graph conditions have been evaluated for every target.

For each supported runtime ecosystem, an operator may configure one alternate
reviewed cache through COMPOSER_NATIVE_FALLBACK_CARGO, _PYTHON, _NPM, _GO or
_CPP (full variable prefix COMPOSER_NATIVE_FALLBACK_). The primary native solver
must report an identified version/availability conflict before a retry is
allowed. The alternate cache must satisfy the existing reviewed-root checks;
the same requirements are passed unchanged to the solver, and only artifacts
from the successful cache are staged. No retry occurs for integrity or policy
refusals. An unsatisfiable set of constraints still fails closed. The evidence
records attempts, recovery status and unchanged constraints. This is bounded
candidate-cache recovery, not a general solver for unsatisfiable manifests.

Windows canonical extended-length drive paths are converted to ordinary paths
only after verifying identical filesystem identity, which keeps pip file-URI
containment checks working. The optional COMPOSER_NATIVE_GO_TARGET is an
operator-selected Go major/minor version no greater than the native tool's
version; the selected runtime must still accept the actual locked module.

## Five-ecosystem live gate

The ignored Rust test live_five_ecosystem_pipeline uses actual public
itoa 1.0.18, requests 2.32.5 (and its portable wheel closure), is-odd 3.0.1
(and is-number), google/uuid v1.6.0, and zlib 1.3.1. It expects
COMPOSER_CARGO_LOCAL_REGISTRY to be a reviewed local registry missing the
requested crate and COMPOSER_NATIVE_FALLBACK_CARGO to contain it, proving the
same pinned requirement recovers. Provide the existing native resolver
configuration plus COMPOSER_REQUESTS_WHEELHOUSE, COMPOSER_IS_ODD_NPM_CACHE,
COMPOSER_UUID_GO_PROXY, COMPOSER_ZLIB_PC_CACHE and the exact local image IDs
COMPOSER_RUST_IMAGE_ID, COMPOSER_PYTHON_IMAGE_ID, COMPOSER_NODE_IMAGE_ID,
COMPOSER_GO_IMAGE_ID, COMPOSER_GCC_IMAGE_ID. npm cache must contain both
public package metadata and archive bytes; Go proxy must contain the .mod,
.info and .zip files; pkg-config metadata must match the runtime image.
The host resolver needs pip, npm, Go, Cargo and pkg-config (a trusted local
container tool can supply pkg-config where absent on Windows).

Run cargo test --locked -p composer-integration --lib live_five_ecosystem_pipeline
with -- --ignored --nocapture. The test checks five component contracts,
two distinct pipeline outputs against precomputed CRC32 constants, actual
cache fallback evidence, a normalized npm transitive edge, and rollback on
a wrong final oracle. COMPOSER_FIVE_EVIDENCE optionally retains positive
execution evidence after the negative control passes. This is an authored
fixture and does not establish requirements-only autonomous application
construction, package publisher authenticity, or all-package compatibility.


## Python target marker normalization

Before application execution the reviewed Python image runs a fixed metadata
evaluator over the staged wheel closure, with read-only mounts, no network,
no elevated capabilities and bounded resources. It uses pip's vendored
packaging implementation to parse PEP 508 requirements, evaluate environment
markers, propagate requested extras, validate selected versions and enforce
Requires-Python. It reads wheel metadata without importing package code.
The recorded target environment determines active and inactive references.
A missing active target, incompatible version or surplus host-only package
causes refusal; it is not silently normalized to an unrelated dependency.
The actual pinned runtime is used rather than assuming that host and target
marker environments are identical. Cross-target resolution itself is still
host-based and fails closed if the selected closure differs. Other ecosystems'
unsupported platform/optional dependency conditions are not claimed complete.

The opt-in live_python_target_marker_graph test checks the retained real
requests closure in Docker. With the December 1, 2026 fixture it has four
active references and thirteen inactive extra references.
