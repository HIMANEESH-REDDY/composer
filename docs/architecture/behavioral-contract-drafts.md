# Behavioral contract drafts and deterministic reference evaluation

Composer separates candidate selection, contract generation, and execution
authority. Passing a finite set of examples does not prove universal
equivalence.

- draft-behavioral-contract uses the existing explicit model provider to
  propose typed examples. Its report is advisory; malformed proposals are
  rejected after at most three attempts. Reported uncertainties are retained,
  and no Rust draft is emitted for unresolved requirements.
- derive-reference-contract consumes a separate caller-supplied JSON reference
  and, optionally, a prior model draft. The reference is data, not executable
  code. Expected values are recomputed deterministically. Model disagreements
  are recorded and corrected; the prior draft is never modified. Any approval
  or verification claims in the prior draft are ignored.
- compose-discovered-rust --behavioral-only uses already reviewed independent
  tests, exact signatures, pinned source archives, and the existing offline
  Docker verifier. Neither draft command directly dispatches this engine.

Example reference JSON:

{
  "requirement": "Return whether the input is divisible by three.",
  "signature": "ported(i32)->bool",
  "target_crate": "target",
  "expression": {
    "kind": "binary", "op": "eq",
    "left": {
      "kind": "binary", "op": "rem",
      "left": {"kind": "input", "index": 0},
      "right": {"kind": "integer", "value": 3}
    },
    "right": {"kind": "integer", "value": 0}
  }
}

Run composer derive-reference-contract --reference reference.json --output checked.json.
Add --draft draft.json to check a prior model report with the same requirement
and signature. Existing output files are refused. The report includes the
reference SHA-256, recomputed cases, corrections and original uncertainties.

The reference language supports 1-4 integer, Boolean, string (&str or String), or Vec<i64> inputs, typed input
indices, signed i64 constants, booleans, unary neg/not, binary arithmetic
(add/sub/mul/div/rem), comparisons (eq/ne/lt/le/gt/ge), boolean and/or, and
conditional expressions (if with condition, then_value, else_value).
Arithmetic uses checked i128 mathematical intermediates; division truncates
toward zero, remainder follows signed integer semantics. Declared input and
output widths are checked, with usize/isize restricted to portable 32-bit
ranges. Arithmetic overflow or division by zero refuses the report; wrapping
and saturating arithmetic are not implemented.

Expressions are limited to 32 nodes and depth 8. Automatic probes include
type endpoints, zero, small positive/negative values and neighborhoods of
literal constants. This is bounded sampling, not exhaustive coverage.
Optionally provide a probes array of up to 52 explicit string-valued argument
tuples. Up to 12 model examples may be added, with at most 64 distinct
evaluated cases in the report. Excessive or undefined probes fail closed.

The caller must independently establish that the reference matches the
requirement. A model-derived reference is not independently trustworthy
simply because its interpreter is deterministic. All output remains a draft:
execution_authorized, independently_verified and
specification_independently_verified are false. No candidate code executes,
no test file is installed, and no existing acceptance test is changed.
Unrestricted natural-language specification correctness, floating-point,
general collection types, arbitrary stateful applications, and cross-language
behavioral synthesis remain outside this evaluator's scope.

## Model-extracted specifications with withheld evidence

Use composer extract-reference-spec --evidence evidence.json --provider ollama
--model lfm3:1.7b --output report.json. The evidence file is supplied by the
caller, never sent to the model. Its requirement and exact signature are the
only behavioral description sent, together with the pure/state_transition mode.
The model proposes a restricted expression, not Rust code. A mismatched
observation fails without publishing a report or feeding the expected answer
back to the model. Unresolved ambiguity produces an advisory report and nonzero
exit status. Evidence bytes are hashed. Passing observations is not a proof
that the expression completely captures the requirement.

For pure functions, evidence contains requirement, signature, and cases
(an array of objects with inputs and expected, all string-valued literals).
For a state transition, the signature's first input and return type must be
identical, and traces contain initial state and steps (inputs for the remaining
parameters, plus expected_state). Each evaluated next state becomes the
next step's actual input. At least two distinct traces of two or more steps
are required, with at most eight traces and 64 total steps. No persistent
application state is modified or application code executed.

Additional expression nodes text (value) and list (values of signed i64) are
supported. Unary operations include length (Unicode scalar values, not UTF-8
bytes or grapheme clusters, or element count), ascii_lower, reverse, sum
and sort. Binary operations include contains (substring or integer membership),
concat, and push (append integer to list). Lists have at most 32 elements;
text is bounded at 256 UTF-8 bytes. List-valued argument and result literals
are JSON arrays encoded as strings, with the existing 256-byte literal
bound. Type checking also checks branches that are not evaluated. All
operations remain bounded and side-effect-free. This is a finite transition
interpreter, not a general application simulator.

The live harness tests/test_live_spec_extract.py supplies three fixed
independent evidence sets: Unicode scalar counting, sorted integer lists
with duplicates, and queue append across evolving state. It reports actual
provider success and never replaces a failed output with a scripted model.

The optional --typed-catalog flag enumerates type-compatible primitive input,
unary and binary expressions (1-64 candidates) and asks the model to choose
an exact ID. Candidate construction uses signature types, not evidence or
requirement keywords. Only descriptions and IDs are sent. Nested expressions
and expressions requiring constants use the expression-tree mode instead.
Set COMPOSER_SPEC_CATALOG=1 to run the same live harness in catalog mode.

## Composed expression selection

Use --composed-catalog to enumerate bounded two-operation compositions over
the exact signature, including nested unary/binary expressions and Boolean-
guarded primitive state updates. The catalog is generated from types and the
existing operation table, not requirement keywords. More than 96 candidates
or 16 KiB of catalog description data fails closed. This is not exhaustive
expression synthesis; arbitrary deeper trees, persistent state, concurrency,
and application side effects are not supported by this catalog.

Optionally supply --selection-evidence selection.json with --composed-catalog.
It must have the same requirement, signature and pure/transition mode as the
acceptance evidence. The deterministic interpreter filters candidates on the
separate selection observations, then the model chooses one surviving ID.
Canonical argument tuples, including state/event inputs from traces, must be
disjoint between selection and acceptance. Neither set of raw observations
is sent to the model, although the surviving candidate set depends on the
selection evidence. No final acceptance result is used to select or retry.
Reports include both evidence hashes, counts before and after filtering,
and the extraction mode. All outputs remain advisory finite-evidence matches,
not independent proofs of semantic completeness or execution authorization.

Live harnesses: tests/test_live_spec_composed.py (direct selection) and
tests/test_live_spec_calibrated.py (separate calibration and acceptance).
The first direct LFM3 1.7B run passed 2/4. The calibrated run passed all four
replayed requirements plus two new requirements, with 32 acceptance checks.
The earlier four requirements were known during development of calibration;
only the final two were fresh for that run.

## Application trace reference compiler

Use derive-application-contract --reference model.json --output draft.json.
The caller supplies group_sizes, ordered state_fields (name and ty), rules,
and traces. Each rule identifies group_index/component_index and an optional
concurrent boolean, ordered operation_fields, updates (state field to typed
expression), result_type, result expression, and optional database_additions
(database row key to signed integer delta expression). Expression input slots
are the declared state fields followed by operation fields. State updates,
result and database deltas all read the pre-transition snapshot. Unchanged
state fields retain their values. JSON values must match declared types.

Each trace has initial_state, sequential transitions (group_index,
component_index, operation), and optional database containing a pinned
python_image_id and zero or two concurrent_calls (route, state, operation).
Database rows begin empty; expected final rows are checked sums of explicit
additive effects. Concurrent request outputs use explicit independent
snapshots, not inferred shared-state merges. This does not prove arbitrary
transaction isolation, scheduling, or non-additive database semantics.
The compiler validates the resulting traces with the existing integration
engine and returns an advisory wrapper; no runtime is launched and no
publication is authorized. Independent contract review is still required.
Alternatively database.persistent_sessions contains two distinct routes,
each with 2-4 requests (state, operation, optional concurrent rule selector).
Every request has a caller-owned explicit snapshot. Derived responses include
one-based session_count, matching the existing session protocol fixture.
Database additions must stay within i64 for all possible interleavings;
no database reads or inferred cross-worker dependencies are modeled.
The live concurrent SQLite fixture compares the derived contract with its
unchanged independently authored oracle, then tests corruption rejection
and successful publication using the original oracle.

## Deeper expression catalog

Add --deep-catalog to --composed-catalog with mandatory --selection-evidence.
This opt-in mode extends existing two-operation expressions by a unary or
binary operation or Boolean guard, using the same typed operation vocabulary.
It supports bounded three-operation chains, not arbitrary expression trees.
The enumeration budget is 4096 candidates and the final selection budget is
96 candidates/16 KiB of descriptions. Oversized pools fail closed. Disjoint
calibration and acceptance observations remain mandatory. The live acceptance
harness is tests/test_live_spec_deep.py.

## Model-selected application effects

Use extract-application-model --evidence input.json --provider ollama
--model lfm3:1.7b --output report.json. The input supplies requirement,
group_sizes, state_fields, rules, traces, and independently authored
acceptance (native ApplicationStateTrace objects). Rules have the same
route/schema as the formal application compiler, but updates, result and
database_additions contain natural-language descriptions rather than ASTs.
The existing typed primitive catalog supplies candidates for each effect;
the model chooses an exact candidate ID. It receives only the requirement,
route and field descriptions, declared input names/types and candidates.
Neither the operation samples nor the acceptance observations enter prompts.
Up to 24 effect selections, four typed arguments, and 16 route rules are
supported. Unknown IDs and unresolved uncertainties fail closed. The full
compiled state traces must match the independently supplied acceptance
before a report is written; there is no test-guided retry. The report hashes
the canonical serialized acceptance and includes the synthesized formal model.
Caller-supplied layout and effect descriptions remain necessary. This is not
unrestricted architecture inference or proof of universal behavior, and
neither execution nor publication is authorized. The live model extraction
fixture is tests/test_live_application_model.py; it does not deploy an app.

Optional application calibration supplies a separate calibration array, with
one entry per route (group_index, component_index, concurrent) and 3-12
samples per route. Each sample supplies state, operation, expected_state,
expected_result, and expected_database_additions (signed per-row deltas).
All observations must have the declared types. Duplicate route/state/operation
observations and overlap with final acceptance inputs are refused. The
interpreter filters each effect's candidate pool locally using calibration;
the model sees surviving descriptions and IDs, not raw observations. The
original full acceptance trace is checked only after selections are complete.
No acceptance-guided retries occur. Reports record the calibration hash and
observation count. The calibrated warehouse replay is
tests/test_live_application_model_calibrated.py. It uses separate calibration
and the original failed direct-selection warehouse acceptance fixture.

Calibrated application extraction requires exactly one surviving primitive
expression per effect after canonicalizing commutative operations over raw
input slots. If distinct expressions agree on the samples, extraction fails
closed and requires more independently supplied calibration. This is a
bounded ambiguity check, not semantic equivalence for arbitrary programs.
The disambiguated warehouse harness preserves the earlier acceptance trace
and adds a boundary trace plus a separate discriminating calibration sample.
See tests/test_live_application_model_disambiguated.py. The earlier direct
and insufficient-calibration benchmarks remain for failure reproduction;
they are not acceptance gates for the stricter calibrated mode.

## Logical application layout inference

Use infer-application-layout REQUIREMENT --provider ollama --model lfm3:1.7b
--output report.json. The provider receives only the requirement for layout
inference. It proposes ordered state fields, named components, operation
fields, update and result descriptions, and additive database effects.
Names and types, route uniqueness, effect bounds and uncertainties are
validated before mapping to the existing application reference extractor.
The layout is advisory; no upstream source, deployment dependency, credential,
runtime image, or execution binding is inferred or authorized.

Optional --evidence accepts named traces and separate named calibration
observations. The evidence includes the exact requirement and independently
authored expected states/results and optional additive SQLite row outcomes.
Names are matched to inferred routes without passing raw evidence to the
model. Each inferred component must be covered by acceptance and calibration.
The existing calibrated extraction gate remains responsible for effect
selection and exact finite acceptance. The named adapter supports sequential
traces with optional additive database effects, not persistent sessions,
arbitrary database schemas, or unrestricted application architecture.
Current limits: 2-8 named components, one component per group, 1-4 state
fields, at most four input fields per component and 24 effect selections.
Supported types: i64, bool, String, Vec<i64>. Explicit names in requirements
are important for matching external named observations. No evidence means
only a structural draft, never verified semantics. See the frozen live
layout and fresh text application harnesses in tests/.

For a staged proposal, pass --staged to infer-application-layout. The first
model call identifies the shared state and named components; a subsequent
call describes each component against that immutable state schema. State
updates are indexed by position, with null representing an unchanged field.
Structural failures may be retried up to three times per stage. Neither
calibration nor acceptance observations or failures enter these retries.
Named database evidence can also specify persistent_sessions: each entry
has a component name and ordered requests (state, operation, expected_state,
expected_result). These are explicit caller-owned snapshots; the adapter
does not infer inter-worker dependencies. Session counters are derived
from request order. This uses the existing two-session compiler boundary.
Set COMPOSER_LAYOUT_STAGED=1 to replay both fixed live layout benchmarks.

The explicit --calibrated-schema mode requires --evidence. It derives the
logical field names, supported types and component identities from separate
calibration observations, not from acceptance and not from the model.
Every sample must have consistent state/operation/result types and database
effect keys. The original calibrated effect selector determines expressions,
and only then is the full disjoint acceptance trace compared. The report
identifies this path as calibration_grounded; it is not requirement-only
architecture inference. No raw observations are sent to the model.
Set COMPOSER_LAYOUT_CALIBRATED=1 to exercise this mode in the live harnesses.
Calibrated effect selection now expands from primitive expressions to nested
two- and three-operation chains only if the smaller catalog has no matching
expression. Distinct surviving expressions remain a failure, not a guess.

## Controlled written requirement compiler (no calibration or model)

Use compile-application-requirement --requirement requirement.txt --evidence acceptance.json --output report.json.
The case-sensitive line grammar is State NAME as TYPE., Component NAME.
(or Component NAME in group GROUP.), zero or more Accept NAME as TYPE.,
Result as TYPE., Update FIELD to EXPR., Return EXPR., optional Add to row
NAME the value EXPR., and End. Declarations must be explicit and complete.
Types are integer, boolean, text and integer list. Expressions use declared
names, JSON scalar/list literals and the existing typed interpreter's
operator names in function-call notation, including if(condition,then,else).
Every expression is limited to 32 nodes and depth eight. Effects read the
pre-transition snapshot. Components are mapped to explicit named groups in
declaration order; without a group each has its own group. All clauses
must be consumed; unknown syntax or types fail closed.
Acceptance JSON contains traces with named component transitions, operation,
expected_state, expected_result, and optional database (python_image_id,
expected_rows). No calibration is supplied. The compiler does not learn
the layout or expressions from acceptance. It compares the derived contract
with the independent caller acceptance and refuses disagreement.
It does not generate source bindings or authorize execution, and it is not
free-form language inference or universal semantic verification. The report
includes named route indices. The scheduler's SQLite live fixture compares
the compiled contract with its unchanged pre-existing oracle; actual
runtime checks still use the original reviewed components and oracle.
The independent CLI quota and ranking cases are in
tests/test_controlled_application_requirement.py.

## Deterministic application source drafts

Use draft-application-sources --requirement requirement.txt --output sources.json.
The same controlled requirement parser and typed expression validator are
used, but no acceptance or calibration observations are inputs to generation.
The Python backend lowers validated ASTs into fixed source templates. It uses
standard-library JSON and SQLite; arithmetic and collection bounds, lazy
conditionals, ASCII normalization and pre-transition state snapshots are
preserved. Strings are escaped as Python literals; arbitrary executable text,
imports, paths and operators cannot be supplied by the requirement.
Each draft includes its component name, group, source and SHA-256. Generated
components accept an exact state/operation JSON envelope and return state/result.
Optional additive SQLite effects use a fixed disposable verifier storage path,
parameterized SQL and a transaction with checked i64 row values. No execution
or license review is authorized by drafting. Runtime evidence must come from
the existing independent verifier with reviewed capsules and immutable images.
The ignored live_generated_components_pass_reviewed_polyglot_pipeline test
uses a fresh capacity-reservation fixture, two generated Python components,
independently written expected outputs and an existing Node transport pattern.
It checks separate two-language pipelines and rejects corrupted expectations.
This does not yet construct a complete autonomous application or prove the
generated SQLite path in a live persistent workflow; no arbitrary upstream
source discovery or generated-code license authorization is implied.
