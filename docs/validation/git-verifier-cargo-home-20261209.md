# Non-root Git verifier Cargo-home mount regression

Remote CI 48343758168 passed on ba38e07. On that revision, nine failed
external workflow groups (representative failed job from each) reported
mkdir: cannot create directory '/tmp/cargo/registry': Permission denied.
The nested read-only bind at /tmp/cargo/git creates a root-owned 0755
parent on the /tmp tmpfs. This blocks the non-root registry staging step.

Reproduced with an empty first-party Git-cache fixture, cached
rust:1.99-slim (local image f6c4a35d21db), UID/GID 65534:65534,
no network, read-only root, dropped capabilities, no-new-privileges,
512 MiB memory, one CPU and 32 PID limit. Original layout returned 1;
adding --tmpfs=/tmp/cargo:rw,nosuid,nodev,mode=1777,size=256m returned 0.
The probe created and read a private registry file and verified that
the Git mount was not writable. No third-party source executed.

The correction adds that dedicated bounded tmpfs only for Git-cache
verifiers. Existing read-only cache mounts, provenance checks, worker
user and sandbox controls remain unchanged. The extra tmpfs is bounded
to 256 MiB within the existing container memory limit; physical usage
and large-cache capacity remain unqualified.

On base 1315357, strict workspace Clippy passed; integration verified
filter: 18 passed, zero failed, one ignored. Local probe is not gVisor
qualification or proof of complete external builds. Remote acceptance
must be checked on the corrected revision.