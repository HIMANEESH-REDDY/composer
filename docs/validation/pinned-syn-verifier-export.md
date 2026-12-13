# Pinned Syn nightly verifier export

## Purpose

This manual GitHub Actions workflow rebuilds the exact-date rustc-dev verifier
and exports the pinned Syn test inputs as one offline bundle. It exists to
reproduce the verifier environment without relying on an undocumented runner
cache or a mutable Docker tag.

The workflow is intentionally restricted to manual runs on
HIMANEESH-REDDY/composer's main branch. It does not run Composer discovery,
does not publish a package or release, and does not execute Syn, its build
scripts, procedural macros, tests, or benchmarks.

## Rebuild and export sequence

1. Check out the exact GITHUB_SHA without persisting a repository credential.
2. Pull the verifier base by its immutable OCI digest.
3. Build scripts/Dockerfile.rustc-dev-verifier and record the source commit,
   Dockerfile SHA-256, base-image digest, Rust compiler version, pinned Rust
   source commit, source archive digest, and source-tree digests.
4. Clone the exact Syn and TheAlgorithms/Rust commits.
5. Add only the reviewed Git dependency to a disposable copy of Syn's manifest.
6. Use the committed tests/fixtures/syn-verifier.Cargo.lock seed, generated
   with pinned Cargo/rustc 1.100.1, then run cargo fetch --locked in a fresh
   Cargo home. No Cargo build, test, build script, procedural macro, or
   benchmark is run.
7. Verify every registry archive against the checksum in Cargo.lock, retain
   the corresponding sparse-index entry, and verify the pinned Git dependency
   in Cargo's Git object database and checkout cache.
8. Export the Docker image, lockfile, source checkouts, Cargo cache, and
   machine-readable provenance. Normalize tar ownership, timestamps, and file
   ordering for deterministic archive construction.
9. Re-open the exported archive and independently verify its paths, file
   manifest, source commits, Cargo checksums, Docker config digest, Docker
   layer diff IDs, and embedded provenance.
10. Create a GitHub Sigstore attestation for the final bundle. Verify the
    expected repository, workflow, ref, commit, run, and bundle digest before
    uploading the artifact.

## Workflow

Run **Build and export pinned Syn offline verifier** from the GitHub Actions
tab, selecting main. The workflow is manual-only and refuses other
repositories or refs.

The artifact composer-syn-verifier-offline-export contains:

- syn-verifier-export.tar.gz ? image, exact Dockerfile, and offline dependency bundle
- syn-verifier-export.tar.gz.sha256 ? bundle checksum sidecar
- syn-verifier-attestation.json ? verified GitHub attestation response

## Independent verification after download

Use the repository checkout corresponding to the attested commit:

~~~bash
python3 scripts/verify_syn_verifier_export.py \
  --bundle syn-verifier-export.tar.gz \
  --attestation-json syn-verifier-attestation.json \
  --expected-commit 40-character-commit-sha \
  --expected-run-id github-run-id \
  --expected-run-attempt run-attempt
~~~

The verifier checks the Sigstore certificate and SLSA predicate identity as
well as the archive's own checksums. A checksum-only pass is not an attestation
pass; omit --attestation-json only when explicitly performing an integrity
check without claiming GitHub build provenance.

After successful verification, extract the bundle and import the image:

~~~bash
tar -xzf syn-verifier-export.tar.gz
docker load --input syn-verifier-export/verifier-image.tar
~~~

The exact Dockerfile is included as
syn-verifier-export/Dockerfile.rustc-dev-verifier. To rebuild the image, use
its SHA-256 and source commit from provenance.json, pull the recorded base
image digest, and pass both build arguments:

~~~bash
cd syn-verifier-export
sha256sum Dockerfile.rustc-dev-verifier
docker pull --platform=linux/amd64 docker.io/rustlang/rust@sha256:eb59a92b7f3abf22b62141998ad2f2b477425ccd2f796a1dd87e79bc78beccab
docker build --pull=false --platform=linux/amd64 \
  --build-arg COMPOSER_SOURCE_COMMIT=<attested-source-commit> \
  --build-arg COMPOSER_DOCKERFILE_SHA256=<recorded-dockerfile-sha256> \
  --tag composer-verifier-rustc-dev:nightly-2026-11-25 \
  --file Dockerfile.rustc-dev-verifier .
~~~

The build inputs and compiler/source pins are reproducible and attested; a
rebuild is not assumed to produce a byte-for-byte identical image config.

The dependency archive expands to syn-dependencies/, including:

- Cargo.lock and the disposable prefetch manifest; the committed seed is
  tests/fixtures/syn-verifier.Cargo.lock and is bound by SHA-256
- exact target-checkout/ and upstream-checkout/ Git checkouts
- cargo/registry/cache and cargo/registry/index
- cargo/git/db and cargo/git/checkouts
- manifest.json with per-file SHA-256 values and dependency provenance

For the Composer verifier, pass the extracted paths as --registry-cache
syn-dependencies/cargo/registry and --git-cache syn-dependencies/cargo/git.
Use syn-dependencies/upstream-checkout as the pinned upstream checkout.

## Security boundaries and limits

- The base image is selected by digest, not by a floating tag. The Rust
  compiler source is fetched by full Git commit, checked with git rev-parse,
  and recorded with its Git tree OID and independent file/symlink digests.
- The workflow has read-only repository contents permission; it creates only a
  workflow artifact and GitHub attestation.
- Source clones and Cargo fetch are the only dependency-preparation network
  operations. Runtime verification remains --network=none and uses
  --pull=never.
- The existing Composer provider-access guard and Docker sandbox are unchanged.
- Archive extraction rejects path traversal, duplicate paths, unsafe symlinks,
  unsupported member types, and excessive expanded size.
- Registry archives are checked against the exact Cargo lockfile checksums;
  the Git source is pinned by both URL and full commit. Cargo and rustc used
  for dependency resolution are pinned to 1.100.1.
- The exported image is bound to its Docker config digest and every uncompressed
  layer diff ID, not merely to its local tag.
- GitHub attestation proves which workflow and source revision produced the
  exported bundle. It does not prove that Syn's functional tests passed.
- A successful export is not a successful live Syn verification. The existing
  held-out functional test must still run separately with the exported inputs.

## Local verification status

The export helper's unit tests run on Windows without Docker. The actual
container image rebuild and docker save export require a running Linux Docker
engine; CI provides that engine. No production verifier result should be
claimed until the manual workflow has completed and the bundle has been
independently verified.
