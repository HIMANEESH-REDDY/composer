# Controlled full-stack construction

The existing requirement compiler now lowers a bounded scalar application into
a generated Python HTTP backend, its existing deterministic operation components,
a strict SQLite schema, an OpenAPI contract and a matching TypeScript client.
The caller supplies the controlled requirement and initial state only; expected
runtime results are kept in the independent acceptance harness.

The server listens on loopback only and checks Host and Origin, rejects duplicate
JSON fields and oversized request bodies, validates stored state, applies each
operation in a single SQLite transaction, checks safe integer ranges, and checks
the live SQLite catalog on startup. It is a local test fixture, not a production
HTTP service. No credentials, deployment or public bind are supported.

Run:
    cargo test -p composer-orchestration fullstack --lib --locked
    cargo build -p composer-cli --bin composer-fullstack --locked
    node tests/test_live_fullstack.mjs target/debug/composer-fullstack.exe

The CLI emits a draft JSON file map, not a published or independently verified
application. The acceptance harness writes it to a temporary directory and runs
the fixed generated code locally, then compares independent expectations and
database rows, restarts the backend and checks rejection of invalid operations.
Node's TypeScript stripping executes the generated client; this is not browser
UI rendering or a TypeScript type-checking build.

Limits: controlled declarations, 2-8 operations, scalar singleton state,
one local SQLite database, fixed loopback JSON POST routes, no arbitrary SQL
or external code, no separate row effects, no distributed transactions,
no authentication and no automatic natural-language architecture inference.
No multi-service deployment or Windows atomic publication integration.