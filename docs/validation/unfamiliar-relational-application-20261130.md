# Requirement-only workshop application acceptance — 2026-11-30

Model: local Ollama qwen2.5:3b-instruct. The natural-language requirement specified three entities, field types, relationships, CRUD, filtering and joins. No hand-authored component bindings or upstream library choices were passed to the model. Independent acceptance data was withheld. The compiler generated fixed relational backend, SQLite schema, API and client/UI artifacts.

- First two live attempts failed on an echoed scope exclusion (no authentication or other features). Exact standalone negative-scope matching added; positive and partial matches still rejected. Regression excludes_only_exact_negative_scope_clauses passed.
- Inference and relational compiler binaries built successfully. Live acceptance exit 0; 72.90s including build. All 21 HTTP cases, three tables, two relationships, final independent SQLite rows and atomic publication passed.
- Fresh repeat using isolated copies of the compiled binaries passed all 21 cases again. A deliberately incorrect expected first response failed specifically at independent HTTP case 1 and no destination was published. Exit 0 for the combined positive/negative harness, runtime 18.53s.
- Reproduce: python tests/test_live_unfamiliar_relational_application.py target/debug/composer-infer-relational.exe target/debug/composer-relational.exe qwen2.5:3b-instruct

Scope: bounded loopback relational CRUD application, explicit entity and field descriptions, shared SQLite database and fixed templates, caller-authored acceptance contract. Generated UI is present but browser UI was not tested in this benchmark. Not independent service deployment, unrestricted upstream discovery or arbitrary application construction. Test publication occurred in disposable directories. Changes local, concurrent work preserved.
