# Retained public callable static review

Base d1d7c4c61f4b0704a27ab3fdf5ef8992cf1c1eb6. Added read-only audit
tests/audit_public_dispatch_review.py. Actual command:
    python tests/audit_public_dispatch_review.py C:/Users/himan/composer-public-review-876905a
Exit zero. Rechecked exact retained executable, unapproved packet, report,
contracts, parent and derived capsule manifests and files, and two
first-party capsules. Three original files matched the recorded independent
upstream Git blob identities; four derived files and four first-party
files matched their hashes. Generated bridge bytes unchanged. Static
inspection of upstream module and bridge confirmed the proposed unary
string interface; package manifest ESM, MIT, no runtime dependencies.
Two unresolved call references are built-in string methods charCodeAt
and slice. No runtime test of those statements. Docker image inspection
confirmed both pinned Linux amd64 images. Existing runtime materialization
restores package.json to its original relative path. Confinement settings
were inspected in source, not independently certified.

Independent specification: remove exactly one leading U+FEFF, preserve
all remaining characters. Python str.removeprefix used solely on the
seven proposed inputs to check expected output, never importing or
executing the acquired module. All seven component and seven pipeline
expectations matched. First-party source and contracts checked. Original
target README unchanged and output absent. All review flags false.

Unapproved packet SHA256:
c98494fe4c38dee0958b603467f32f00b1f690c9c31f0873de20a3f40d4e15cb
Hypothetical final packet SHA256 if independently approved:
e86bfa167e6e23a72ac25e2897c143737afa842d225942061c3deca58d74a629
The hypothetical digest was computed in memory from the exact original
packet with ONLY the top-level license_reviewed and the four route review
flags set true, serialized as UTF-8 compact JSON, ensure_ascii=False,
preserving key order. No modified packet saved, no approval granted.
The owner must review exact source, bridge, contracts, runtime and scope
and explicitly authorize this exact one-trial packet before execution.
The audit is not authenticated independent human approval.

Base CI run 48249265590 passed; observed 5 successful, 15 running,
6 queued among 26 returned workflows. No new CI verification.
No upstream execution, dependency pin changes, autonomous discovery,
production deployment or release installation. Serde recovery remains
a separate open issue. No production source changes.
