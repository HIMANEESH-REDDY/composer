#!/usr/bin/env bash
set -euo pipefail

# Extended images are built only during explicit CI prefetch. Runtime
# verification continues to use --pull=never and --network=none.
case "${1:-}" in
  nightly-gungraun-0.20.1)
    dockerfile=scripts/Dockerfile.gungraun-verifier
    tag=composer-verifier-gungraun:0.20.1
    base_image=docker.io/rustlang/rust@sha256:eb59a92b7f3abf22b62141998ad2f2b477425ccd2f796a1dd87e79bc78beccab
    profile=gungraun
    ;;
  nightly-rustc-dev-2026-11-25)
    dockerfile=scripts/Dockerfile.rustc-dev-verifier
    tag=composer-verifier-rustc-dev:nightly-2026-11-25
    base_image=docker.io/rustlang/rust@sha256:eb59a92b7f3abf22b62141998ad2f2b477425ccd2f796a1dd87e79bc78beccab
    profile=rustc-dev
    ;;
  *)
    echo "ERROR unsupported extended verifier profile" >&2
    exit 2
    ;;
esac

docker pull --platform=linux/amd64 "$base_image"
dockerfile_sha256="$(sha256sum "$dockerfile" | awk '{print $1}')"
if [[ ! "$dockerfile_sha256" =~ ^[0-9a-f]{64}$ ]]; then
    echo "ERROR invalid Dockerfile SHA-256" >&2
    exit 1
fi

if [[ "$profile" == "rustc-dev" ]]; then
    source_repository="${GITHUB_REPOSITORY:-HIMANEESH-REDDY/composer}"
    source_commit="${GITHUB_SHA:-$(git rev-parse HEAD)}"
    if [[ "$source_repository" != "HIMANEESH-REDDY/composer" || ! "$source_commit" =~ ^[0-9a-f]{40}$ ]]; then
        echo "ERROR unexpected source repository or commit identity" >&2
        exit 1
    fi
    # The final bundle is a Docker archive whose config digest is checked
    # directly. Disable BuildKit's extra OCI-index attestation manifest here;
    # the enclosing GitHub workflow separately attests the completed bundle.
    docker build --provenance=false --pull=false --platform=linux/amd64 \
      --build-arg "COMPOSER_SOURCE_COMMIT=$source_commit" \
      --build-arg "COMPOSER_DOCKERFILE_SHA256=$dockerfile_sha256" \
      --file "$dockerfile" --tag "$tag" scripts

    label_commit="$(docker image inspect --format '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$tag")"
    label_dockerfile="$(docker image inspect --format '{{index .Config.Labels "org.composer.verifier.dockerfile.sha256"}}' "$tag")"
    label_profile="$(docker image inspect --format '{{index .Config.Labels "org.composer.verifier.profile"}}' "$tag")"
    if [[ "$label_commit" != "$source_commit" || "$label_dockerfile" != "$dockerfile_sha256" || "$label_profile" != "nightly-rustc-dev-2026-11-25" ]]; then
        echo "ERROR extended verifier image provenance labels mismatch" >&2
        exit 1
    fi
else
    # Preserve the existing Gungraun build contract; its Dockerfile does not
    # declare Composer provenance labels or consume build arguments.
    docker build --pull=false --platform=linux/amd64 --file "$dockerfile" --tag "$tag" scripts
fi

image_id="$(docker image inspect --format '{{.Id}}' "$tag")"
if [[ ! "$image_id" =~ ^sha256:[0-9a-f]{64}$ ]]; then
    echo "ERROR extended verifier did not produce a Docker content ID" >&2
    exit 1
fi
echo "PASS built extended verifier profile=$profile tag=$tag image_id=$image_id dockerfile_sha256=$dockerfile_sha256"
