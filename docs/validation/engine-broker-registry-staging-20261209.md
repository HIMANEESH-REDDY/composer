# Restricted engine broker registry staging alignment

Remote acceptance on 559cd91: 28 passed, 5 failed. The standalone engine
workflow (48345095626) rejected the new read-only registry-input mount
because its exact command policy still expected /tmp/cargo/registry.
Align the fixed mount target with verified.rs, require the exact
cache/index-only staging prefix, and include the fixed strict lock
preflight cargo tree command. Preserve source path checks, read-only
mounts, fixed resource flags, image identity and worker ownership.

Local Python broker tests: five passed; rejects legacy mount/command,
writable mount, alternate registry directory, copying extracted sources,
and arbitrary suffix. No Docker daemon or third-party execution used in
this test suite. Complete standalone engine behavior requires remote
acceptance; no claim of runtime qualification.