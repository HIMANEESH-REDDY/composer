# Flat multi-file adapter qualification

Base f32781a; Windows, locked offline. Support up to 15 sibling files,
64 KiB each and 512 KiB total including entrypoint. Names are bounded,
case-insensitive collisions and unsafe Windows device names rejected.
Canonical dependency hashes bind reviewed filenames and bytes; each
file is mounted read-only. No dynamic dependency installation.

Strict orchestration Clippy (all targets, -D warnings) passed locally.
Fixed Linux needless_bool diagnostic reported by CI run 48332917116
without changing Windows symlink/reparse-point rejection.

Final targeted qualification: 30 passed, zero failed, two ignored
(22 portable execution, four isolated adapter unit tests, four native
receipt integration tests). Both multi-file Python and JavaScript
exact cases admitted; dependency substitution rejected before launch.
Single-file handoff, failure controls and cleanup passed.
No generic worker containers remained. First-party fixtures and
synthetic approvals only. Remote CI, runtime attestation, arbitrary
directory layouts, daemon-failure recovery and production integration
remain unqualified. No third-party execution or deployment.