# Application construction contracts

ApplicationPipelineContract optionally accepts postgres_schema with image_id,
current and desired typed DatabaseSchema values. It uses the existing
DisposablePostgres and isolated internal bridge infrastructure, compares
public table/column/type/nullability/ordered primary-key catalogs before
and after applying compiler-produced SQL, then cleans up the database.
An error prevents atomic publication. Successful publication includes
composer-schema-initial.sql, composer-schema-migration.sql and
composer-schema-evidence.json, with the same proof in the architecture ledger.

This is an independently checked schema-only fixture: application code does
not use that database. It is not proof of runtime data access, production
migration safety, arbitrary constraints, views, indexes or live schema
inference. The supplied schema contract must be reviewed independently.

The composer-api-bindings binary accepts a JSON array of endpoint definitions
and emits matching OpenAPI 3.1 and TypeScript client source. The bounded
interface supports fixed same-origin /api/ routes, GET and POST, required
scalar object fields (text, integer in JS safe range, boolean), exact response
shape checks and HTTP 200 JSON. It rejects duplicate routes and invalid
identifiers. It does not generate a server, auth or production routing.

Run the focused tests with:
    cargo test -p composer-integration api_bindings --lib --locked
    cargo test -p composer-integration schema_catalog_tests --lib --locked
The ignored catalog test needs COMPOSER_POSTGRES_IMAGE_ID set to an exact
reviewed local PostgreSQL image ID. The existing cross-group publication
fixture can exercise the schema gate when this environment variable is set.