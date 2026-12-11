# Verified cross-language composition

Composer's polyglot path is a deliberately narrow execution boundary for composing reviewed Feature Capsules written in different languages without pretending that arbitrary FFI/ABI conversion is safe.

## Supported runtime boundary

The current verified runtime accepts ordered components whose entrypoints are:

- Rust: `Cargo.toml`
- Python: `.py`
- JavaScript: `.js`, `.mjs`, `.cjs`
- TypeScript: `.ts`, `.mts`, `.cts`
- Go: `.go`

JSX, TSX, Python stubs, and arbitrary native FFI remain outside this verified path.

Each component receives one JSON value on stdin and must emit one JSON value on stdout. Composer verifies declared component contracts first, then verifies at least one end-to-end ordered pipeline where each component's output becomes the next component's input.

## Trust and execution rules

- Feature Capsules are hash-verified before staging and reverified after copying.
- Runtime trees are reconstructed only from hash-verified `source` and `dependency_manifest` capsule entries.
- Capsule capability IDs must be bounded lowercase kebab-case before they are used as directory names.
- Runtime images must already exist locally and are accepted only by immutable `sha256:<digest>` ID; mutable tags are rejected.
- Contract containers run with network disabled, a read-only root, all Linux capabilities dropped, `no-new-privileges`, PID/CPU/memory limits, and an unprivileged user.
- Runtime source and request JSON are mounted read-only. Only a per-case results directory is writable.
- Composer publishes the output directory only after every component contract and every pipeline contract passes. A failure deletes the temporary staged tree.
- Target application regression tests are not currently executed by this path. Evidence records that fact explicitly.

## CLI

The separate binary avoids changing the existing main CLI while that surface is under active work:

```powershell
cargo run -p composer-cli --bin composer-polyglot -- --spec .\polyglot-spec.json
```

Example spec:

```json
{
  "components": [
    {
      "capsule_root": "C:\\capsules\\python-double",
      "language": "Python",
      "entrypoint": "main.py",
      "runtime_image_id": "sha256:<exact-local-python-image-id>",
      "contract_cases": [
        {
          "input": {"value": 4},
          "expected_output": {"value": 8}
        }
      ]
    },
    {
      "capsule_root": "C:\\capsules\\node-increment",
      "language": "JavaScript",
      "entrypoint": "main.js",
      "runtime_image_id": "sha256:<exact-local-node-image-id>",
      "contract_cases": [
        {
          "input": {"value": 8},
          "expected_output": {"value": 9}
        }
      ]
    }
  ],
  "pipeline_cases": [
    {
      "input": {"value": 4},
      "expected_output": {"value": 9}
    }
  ],
  "target_root": "C:\\work\\target-app",
  "output_root": "C:\\work\\target-app-polyglot",
  "license_reviewed": true
}
```

A successful result reports `verified_cross_language_pipeline_contracts`. That status means the isolated component contracts and ordered cross-language pipeline passed; it does **not** mean the target application's own regression suite was executed.
