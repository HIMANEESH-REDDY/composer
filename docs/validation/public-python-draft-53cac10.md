# Public Python callable draft and post-LICENCE regression

Source revision 53cac1076355bf0bbd5af400a6ac1f6cb7d8a0fe.
Production source unchanged. Expanded tests/check_public_callable_drafts.py
and reran the first-party Docker regression against the committed source.

Previously built Windows CLI SHA256:
5cc05877052e70df714f3227b9aabba99d6101c06ee70fa2667affedbab4e8ce
    python tests/check_public_callable_drafts.py --exe <exe> --sha256 <hash>
First extension attempt: strip-bom and humanize preparation passed;
humanize apnumber draft rejected because the NumberOrString alias is not
resolved by the narrow scalar inspector. Preserved this as a negative
control; did not broaden the type rules or grant review. Added a positive
Python control using the previously identified CodeCrafter source.
Final run exit zero, 10.79 s, three static preparations and two drafts.

- strip-bom c691ec5724be8bb61e9df269a2577fcba41353f7:
  3 parent files, 4 derived files, default callable.
  Parent 82cd6b2f2e5e2137242d52bd0f8c0b1bad4462ddf5522ad2d554835fefcefd7f
  Derived c43debf02714c5c2df95e79007d380bf0ac9d0edd8ea1d9ddfab37141faf40f8
  Bridge 901aab2af42a23b1a32f88e90bc2590304d3dbc84d25d333393d66b443ad7dc1
- humanize 8faaddc54607624e0acf3bce59f85b400969db24:
  8 parent files, parent manifest
  0f0da51986fa2b5291315ca19122c360c6bd3e52b819ed5c57a8feb0fc50d520.
  Unresolved alias rejected; no draft directory created.
- PtechAmanja/codecrafter 57b1c094aa77749e8daeaad918c88b6335e96dde:
  tree beb014446bd60bc133a8d47272459d62cc32ec3f
  codecrafter/modules/html_module.py
  independent Git blob c38130e27d10440df376f5c93fb80c25654c38fd
  13 parent files, 14 derived files, explicitly selected decode.
  Parent 79d7b0efcd4c8ae85e9b7d231a3b5616fd96a54f2571362375b9509e5798f713
  Derived fac4d991ce9ba004d92279d6871b088e31cffcc055c031d3c25d56f1bf343a23
  Bridge 964368c9310d0694455528ffaf91760ff28d4dabfb75d197cfc380cfba6b7c2e
  Invalid callable rejected without output.

All prepared entrypoint Git blob hashes and all manifest-listed prepared
and derived artifact hashes checked. Parent capsules unchanged. No public
source imported or executed; all execution/review flags false. Operator
selected source metadata and Python callable; not autonomous discovery.
Temporary bundles removed by harness.

Post-fix same-revision first-party Docker regression:
    cargo test --offline --locked -j 1 -p composer-orchestration --lib library_process::tests::live_prepared_callable_drafts -- --ignored --exact --nocapture
Python image sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
Node image sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694
One passed, zero failed; four behavioral contracts (two per language);
invalid callable and parent digest rejected per language; test elapsed
4.62 s, build 88 s, total command runtime 98.64 s, exit zero.
This closes the post-LICENCE local fixture regression gap only.

CI snapshot for 53cac10: main CI 48243486822 passed, 11 success,
20 in progress, one queued (32 returned). Full matrix incomplete.
Generated bridge discovery-bound dispatch is still not implemented:
the current handoff requires a discovered source entrypoint to equal
the executable entrypoint. A separate parent-to-derived binding is
required before reviewed public adapter dispatch. No new approval,
upstream execution, dependency pin change, release or deployment.
