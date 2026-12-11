# Typed additive schema migration compiler

The existing Composer integration crate exports compile_schema_migration.
The composer-schema binary consumes a JSON request with dialect, current and desired schema objects.
Each schema contains a tables map; tables contain a columns map and a primary_key list.
Column kinds are integer, text, boolean and bytes. nullable defaults to false.

The compiler generates deterministic transactional SQL only. It never runs
model-generated SQL or connects to an external database. Existing tables may
only gain nullable columns; removal, rename, key/type/nullability changes
and required columns without a separately reviewed backfill are rejected.
SQLite creates STRICT tables (SQLite 3.37+). PostgreSQL targets public.
The current schema is a caller assertion, not live catalog evidence.

Run:
    cargo test -p composer-integration schema_migration --lib --locked
    cargo build -p composer-cli --bin composer-schema --locked
    python tests/test_live_schema_migration.py target/debug/composer-schema.exe

Pass --postgres-image sha256:<reviewed local image ID> for optional isolated
PostgreSQL acceptance. No production database or external network is used.

This is a bounded building block for Composer's application construction
engine, not automatic requirement-to-schema inference, a migration ledger,
live drift introspection, foreign keys, index generation, reviewed backfill,
or production deployment. Integration into atomic application publication
and independent schema catalog verification remain required.
