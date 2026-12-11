# Cross-language identifier pipeline — acceptance preflight (2026-12-09)

Inspected the clean Windows checkout at 231a9c19aa4ae18717d1a5c94a93889c021eaba0. Reused the retained request from docs/validation/live-unary-query-recovery-20261209.json; no candidate execution was authorized or performed.

## Actual checks

- `python -B -m unittest -v test_cross_registry_edge_contracts test_cross_registry_bundle_retention` from tests/: 4 passed, exit 0 (0.097 s). These are first-party runner tests, not upstream application acceptance.
- Parsed the retained UTF-8 request with Python's JSON decoder. Compared each of four JavaScript oracle values with independently computed UTF-8 byte lengths (0, 3, 5, 4); compared each of three graph values with the byte length of the corresponding declared Python output (10, 13, 6). All seven checks passed, exit 0. This establishes consistency of expected values only, not the Python conversion implementation or candidate runtime behavior.
- Confirmed non-ASCII cases are U+00E9 and U+1F600; apparent mojibake in PowerShell display was not file corruption.

## Exact candidate inspection (advisory, not approval)

- Python: [dmlls/python-casefy](https://github.com/dmlls/python-casefy/blob/7498ff5c98c0eaa68fbd5b0c7796c84fc2071b30/casefy/casefy.py) at 7498ff5c98c0eaa68fbd5b0c7796c84fc2071b30. The snakecase callable accepts a string and an optional keep_together list. The inspected module imports only Python standard-library modules. The manifest declares hatchling as build backend, so packaging dependency closure remains unqualified. [MIT license text](https://github.com/dmlls/python-casefy/blob/7498ff5c98c0eaa68fbd5b0c7796c84fc2071b30/LICENSE) inspected. Optional parameter binding must be verified without supplying an invented argument.
- JavaScript: [miktam/sizeof](https://github.com/miktam/sizeof/blob/eea97ce853db3820e55eb219d41510698b72fca3/index.js) at eea97ce853db3820e55eb219d41510698b72fca3. The CommonJS export sizeof dispatches primitive strings to utf8ByteLength; the manifest declares no runtime dependencies, but does list development dependencies. [MIT license text](https://github.com/miktam/sizeof/blob/eea97ce853db3820e55eb219d41510698b72fca3/LICENSE.md) inspected. A text-only contract is essential because the export also accepts non-string inputs. Full source tree/security review, runtime identity and reviewed cache closure remain outstanding for both candidates.

## Next acceptance gate

Preserve the original request and independent oracle. Establish exact reviewed source trees, archive/dependency hashes, runtime IDs and required owner authorization before a single isolated construction attempt. Validate both component contracts, expanded independently defined graph cases, failure handling and atomic retained publication. Do not count the discovery replay or these tests as a constructed application. Both prior discovery slot budgets expired; completeness and repeatability are unqualified.

No production code or dependency pins changed; no third-party execution, new application publication or deployment. CI skipped for evidence-only commit.
