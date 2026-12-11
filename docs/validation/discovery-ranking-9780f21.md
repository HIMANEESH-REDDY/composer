# Advisory unary candidate ranking correction

Base 9780f21ee8b93f354168b78009f2bb075aa03817.

The retained two-slot partial discovery report (12-second metadata
budget per slot) put a stream-oriented BOM removal module above a
string-oriented BOM removal module. Both static unary declarations
had unknown scalar types. The old sorting key prioritized callable-name
overlap even when repository metadata had much stronger requirement
coverage. Observed metadata/name scores were 62/60 for remove-bom-stream
and 177/0 for strip-bom. This identifies a review-order problem, not a
behavioral defect in either public module.

Candidate review now preserves the existing type tiers, and for unknown
types compares the stronger of name and metadata scores first; the
weaker score breaks ties. Known compatible types still outrank unknown
types, and contradictory/no callable evidence cannot outrank unknown
types through metadata alone. No candidate is discarded or approved.
No changes to candidate retrieval, source admission, execution, or
contract verification. Reports describe the revised ranking method.

Windows locked offline Cargo qualification:
- discovery_relevance:: : 8 passed, 0 failed.
- discovered_polyglot_graph::tests : 19 passed, 0 failed, 13 ignored.
- Combined exit code 0, 78.84 seconds.
- Separate direct rustc test of the same relevance module: 8 passed
  (duplicate coverage, not counted again). First invocation outside
  the repository could not select a toolchain; rerunning inside the
  repository used its existing configuration and succeeded.

New regressions replay the retained candidate metadata/name evidence
and reproduce the old misordering before checking the corrected
priority. Synthetic controls ensure type tiers and stronger callable
evidence remain meaningful. The retained partial report was read-only;
its candidate identities and raw scores were checked. No fresh live
discovery or standalone executable build was performed. A general
ranking-accuracy benchmark across independent unfamiliar capabilities
remains necessary; this specific replay does not establish it.

Retained report SHA256: 362edda073574b67173402e9ec6ce129026a61bef84212f76fd26cc62fe5a167
No upstream execution, dependency changes or deployment. Skip CI to
avoid launching additional upstream acceptance trials.
