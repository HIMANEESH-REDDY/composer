# Non-authorizing public dispatch review bundle

Base 876905afe3a18877983e92458b04acf84e05585e.
No production source changes. Added a repeatable static preparation
script tests/prepare_public_dispatch_review.py. It invokes only the
standalone prepare and draft modes, never dispatch. Public selection
was manual. This is a candidate for one isolated acceptance trial,
not an approval or acceptance result.

Actual Windows command:
    python tests/prepare_public_dispatch_review.py --exe <qualified-exe> --sha256 <recorded-digest> --output <new-directory>
Exit zero, 12.60 seconds. Retained bundle:
C:/Users/himan/composer-public-review-876905a
Executable copied and hash verified, original unchanged. All source
files matched independent GitHub blob IDs (index.js, package.json,
license); all four derived files hash-verified. Package is MIT, ESM,
declares no runtime dependencies, and contains development dependencies
which are not needed or installed. Static inspection found no unresolved
imports. Runtime reconstruction copies the dependency manifest to the
original relative path, retaining ESM package metadata. This was a
source inspection, not an ESM runtime test. One inspection initially
looked for package.json in source/ rather than context/manifests/;
the verified manifest identified the correct path.

Proposed three-component application: first-party Python input JSON
mapping -> public JavaScript strip-bom callable via generated bridge ->
first-party Python output JSON mapping. Seven independently specified
candidate cases cover leading BOM, plain and empty text, BOM-only,
embedded BOM, double leading BOM, and Unicode text. Expected outcomes
were not obtained by running upstream code. First-party capsules use
synthetic fixture metadata, not public provenance.

The packet UNAPPROVED-dispatch.json has ALL review flags false,
including top-level license_reviewed, and is intentionally rejected by
the current execution gate. No public code executed, no Docker container
started, no dependencies installed. Docker image inspection only
confirmed both immutable local images. Output application absent.
Source, parent and derived capsules, contract and report files, original
target and pinned executable remain on the Windows device.

Independent review must cover exact provenance, license, dependency
closure, interface, generated bridge, proposed contracts, runtime
images, executable and final packet. A separate reviewed final packet
with a new digest and explicit authorization is necessary before any
upstream trial. The receipt below is not an authenticated signature.
No autonomous discovery, dependency pin change, production deployment,
or installer qualification. Base main CI run 48247683220 passed;
initial snapshot 17 success and 11 in progress among 28 returned runs.
New CI not verified; previous Serde acceptance failure remains open.

## Retained review receipt
\`\`\`json
{
  "preparation_only": true,
  "execution_authorized": false,
  "behavior_verified": false,
  "review_granted": false,
  "source_selection": "manual pinned public metadata",
  "exe_sha256": "8bc767177694d35b498346d297a8bcb3b340f41ac2b0ef1116216f7291363994",
  "repository": "https://github.com/sindresorhus/strip-bom.git",
  "commit": "c691ec5724be8bb61e9df269a2577fcba41353f7",
  "tree": "8ada0b8a6269f98b82c5c584e435b956e5914ef6",
  "source_git_blobs": {
    "package.json": "4b430d7cf2c3033a2abaf9f51a322ebb2a944984",
    "license": "fa7ceba3eb4a9657a9db7f3ffca4e4e97a9019de",
    "index.js": "5ef6812a9d528c6cdb80df811761c874f8144e1c"
  },
  "parent_manifest_sha256": "f62b2995e19bdb9a94b2ab22e4636364abd6e856e8502a1742f0a5f086b4e813",
  "derived_manifest_sha256": "a61b0ddd93839104a353e293127c2285d100a8bb9394c882db8b8076eac8eb53",
  "generated_sha256": "901aab2af42a23b1a32f88e90bc2590304d3dbc84d25d333393d66b443ad7dc1",
  "contracts_sha256": "a389fc74df9b27181067c44a463229450336e61f8b3fc8121410332a5f839b96",
  "report_sha256": "f76d44ff77f1dd588ac950a5783d3b6ede0af08addade669780d6b836e6a17a0",
  "unapproved_packet_sha256": "c98494fe4c38dee0958b603467f32f00b1f690c9c31f0873de20a3f40d4e15cb",
  "base_manifest_sha256": [
    "37c478b6ac6d64bf0d6e8a210952de203a29591a75dad68ca16e8cf0fdc75812",
    "b96e33aedc07285d52bece9fccf036789ca6b6ffcf39da25f37a4fc7da62333c"
  ],
  "runtime_images": [
    "sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7",
    "sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694"
  ],
  "public_component_cases": 7,
  "pipeline_cases": 7,
  "required_review": [
    "source provenance",
    "license",
    "dependency closure",
    "interface and generated code",
    "independent contracts",
    "exact executable and runtime images",
    "final approved packet"
  ],
  "note": "All review flags false. Do not execute. A separately reviewed final packet and authorization are required."
}
\`\`\`
