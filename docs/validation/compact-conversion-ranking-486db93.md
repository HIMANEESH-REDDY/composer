# Compact conversion destination ranking

Base 486db93eacdba475329588c1a630411112a5a42e.
The retained fresh discovery report from 07e4ddd showed that snakecase,
camelcase and other compact identifiers received zero name overlap for
the requested camelCase-to-snake_case operation. Narrow advisory
ranking now recognizes a whole compact callable identifier matching
the compound destination of an explicit convert/transform/change
phrase. The ordinary metadata score is unchanged; the new hint stays
within the existing callable score range. Whole identifier comparison
avoids arbitrary substring matching. Source spelling does not receive
the destination bonus. Declared type tiers remain unchanged. This is
not a semantic equivalence proof, approval, or executable binding.

Actual Windows locked offline Cargo qualification:
- discovery_relevance:: : 10 passed, 0 failed.
- discovered_polyglot_graph::tests : 20 passed, 0 failed, 13 ignored.
- Combined command exit zero, 86.27 seconds.
New regressions cover snakecase/snake_case/snakeCase, source and
unrelated controls, kebab-case and upperCamelCase destinations,
unchanged ordinary operations, and AST-derived callable review order
using locally authored inert function fixtures. No third-party code
executed. The hint is intentionally limited to literal lowercase
to/into relations and compound destination names.

Completed retained five-candidate static review (not behavior tests):
- python-casefy, casefy/casefy.py, plausible snakecase callable.
- Cphayim/camel-and-snake, camel_and_snake/converter.py,
  d688bf280f9c4b206d6036ba9b1174462167fba8, blob
  c477f3bfd1e92d19e0ba326cf2adabb46f83e450: changes dictionary keys,
  not scalar strings (scalar input returned unchanged).
- makukha/caseutil, docsubfile.py,
  79b91361862dc1af6a9bb6643dcb4b07fce9684f, blob
  72eec4c31f6ea99de36ca636a003e29ed10d3db0: documentation command,
  not the requested case-conversion callable. Repository itself may
  contain the desired capability; the retrieved entrypoint is wrong.
- bytes.js parses human-readable quantities, not UTF-8 byte length.
- strip-bom removes a leading BOM, not UTF-8 byte length.
Original static candidate precision 1/5, slot relevance coverage 1/2;
neither metric measures behavioral correctness.

The separate query-language and technical-term recovery edit was
blocked previously and was not attempted again in this iteration.
Those retrieval defects and full discovery completeness remain open.
No fresh discovery run or standalone CLI rebuild for this patch.
Remote CI skipped to avoid unapproved upstream trials. No dependency
pin changes, upstream execution or deployment.
