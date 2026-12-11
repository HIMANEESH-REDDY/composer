# Repair-desk compiler control

Compiler commit: 15b9b5235fcf5826d64471d3e8d6acf8c6aff3a4.
Compiler executable SHA-256: c05759ebe20f5397d87e0fa0086e6fd7077728c0809da5d344ff7ab58456513b.
Frozen oracle: ../fresh-repair-desk-162146a/oracle.json (SHA-256 f24786df9d9e6ef948e4d27ffae4f4328c1280e76c5f068a80e578a05b6905d9).

This is a manually authored typed model, not a natural-language inference result. The existing first-party relational compiler and fixed runtime template were executed locally; no discovered upstream source was executed. Build exited 0. The positive publication verifier exited 0 with all 22 HTTP cases, all CRUD routes, and independent final SQLite rows verified. A separate negative test replaced only the first expected response, exited 1 at independent HTTP case 1, and did not publish a bundle. The positive bundle excluded the runtime database.

Reproduce by building composer-relational with cargo build -p composer-cli --bin composer-relational --locked --offline, then invoking scripts/publish_relational.py with the compiler, this model.json, the frozen oracle, and a new absolute destination.

Scope: bounded local compiler and publication acceptance; not autonomous application construction, an independent human audit or production deployment. Earlier natural-language inference failures remain unresolved.
