# Composer Windows local acceptance — 28 November 2026

This is execution evidence for a local, **uncommitted** working tree on Windows. It is not a release certificate or a claim that the entire Composer integration pipeline passes in GitHub Actions.

## Defects and fixes

1. **Windows executable sharing violation.** Repeated `cargo run` calls kept `target/debug/composer.exe` open while another build tried to replace it. The shared Python acceptance runner now builds once with `cargo build --locked --jobs 1 -p composer-cli`, copies the result to a unique temporary executable and invokes the copy for the process lifetime.
2. **Pinned upstream checkout rejected as dirty on Windows.** The system Git setting `core.autocrlf=true` converted checkout line endings. Composer intentionally disables system/global Git configuration for source verification, detecting mismatched bytes. The disposable test clone now saves `core.autocrlf=false` before checkout. **No Git provenance, clean-worktree, signature, or raw-blob integrity check was disabled.**
3. The second target's contract was already corrected to use seven unconditional independent assertions. Its strict AST admission policy remains intact.

## Checks executed locally

| Check | Result |
| --- | --- |
| Python runner regression tests | PASS, 2/2 |
| Real copied Composer CLI `--help` | PASS, exit code 0 |
| Strict Git status of fresh pinned upstream | PASS, empty porcelain status |
| Raw `LICENSE` bytes match pinned Git blob | PASS |
| `cargo fmt --all -- --check` | PASS |
| `python -u tests/test_second_target_git_reuse.py` | **PASS, exit code 0** |
| Second-target positive integration | PASS |
| Correct/incorrect mathematical behavior discriminator | PASS, wrong algorithm rejected |
| Untrusted signing fingerprint rejection | PASS |
| No source or target mutation, licensing retained | PASS |

### Real upstream and target

- Source: https://github.com/TheAlgorithms/Rust at `976f1cdcdab3fab85301c38b28c28e6c5c503e9a`.
- Target: https://github.com/weihanglo/rust-algorithm-club at `1954301f21d44c18ea44864a776a3f6fd72eaefe`.
- The test used Composer's existing offline Docker Cargo verifier, preserved independently checked Git source evidence and legal notices, and verified the original target remained unchanged.
- Original run log on this computer: `%TEMP%\composer-second-target-final-20261128.log`, with `RUN_EXIT=0` and a structured `EVIDENCE_JSON` record.

## Limitations

- This is one additional reviewed, curated, real-repository Rust integration, **not** proof of general autonomous source discovery or arbitrary semantic compatibility.
- Host memory was under 1 GiB free during some stages; isolated container verification still completed. This does not prove the host has adequate capacity for simultaneous acceptance suites.
- The entire GitHub CI matrix, signed NSIS release, independent security review and production acceptance were not repeated here. No commits, remote pushes or PRs were made in this local run.
