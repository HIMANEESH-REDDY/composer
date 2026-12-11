# Combined inferred interfaces and generated transport — 2026-11-30

Live archive-audit application, local qwen2.5:3b-instruct for interface/discovery and logic/adapter. Corrective regression: 2/2 passed. Interface batch CLI build completed; the full process exited 0 after 288.88 seconds including compilation and lock waiting. Two reviewed upstream contracts, three Rust records, three adapted records, eight HTTP checks, SQLite row and restart persistence, original source preservation, and atomic source publication all passed. Both inferred_interfaces and generated_transport were true.

The source changed concurrently during the build: the compiler warned that discovery_queries was unused; a newer reviewed-hint discovery implementation is present. Do not attribute the live success to query-prefix simplification or claim it exercised a specific recovery branch. One fully inferred combined domain verified. Trusted caller-owned contracts, output field declarations, reviewed inventories, and initial state remain required. Test output is disposable, not production deployment.

A distinct language-tooling acceptance fixture has been added, using edit distance and Unicode identifier validation; unlike the archive workflow it exercises boolean storage and operations. Its result is separate and not established by the archive benchmark.
