# Same-version Docker scalar FFI repeatability

Source revision 30bb30dbe8cffda33de592445ea45cdd0989db08.
No source changes were required. Three sequential fresh temporary fixture
workspaces on Windows with Docker Desktop Linux runc were used. Existing
runtime images were checked; no pulls or Docker configuration changes.

- Python: sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
- Node: sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694
- Native: sha256:437a49ce4beb5d6dcffe6a1da25b087d1ef6168cef75feeccdc262f82a1e8762

Set COMPOSER_PYTHON_IMAGE_ID, COMPOSER_NODE_IMAGE_ID and COMPOSER_GCC_IMAGE_ID
to the above IDs. Read-only, network-disabled capability probe confirmed
GCC/G++ and Python 3.13.5; G++ version 14.2.0.

Each execution ran:
    cargo test --offline --locked -j 1 -p composer-orchestration --lib native_abi_polyglot::tests::live_owned_native_abi_orchestrated_pipeline -- --ignored --exact --nocapture

| Trial | Test elapsed | Component contracts | Pipeline contracts | Wrong ABI rejected | Failed publication prevented |
|---|---:|---:|---:|---|---|
| 1 | 16.02 s | 6/6 | 2/2 | yes | yes |
| 2 | 15.32 s | 6/6 | 2/2 | yes | yes |
| 3 | 15.24 s | 6/6 | 2/2 | yes | yes |

All three test processes returned success. Mean test elapsed 15.53 s,
excluding compilation. Initial compile took 65 s; overall remote command
runtime 120.36 s. The fixture constructs three components: Python argument
preparation, compiled C++ invoked through the generated ctypes wrapper,
and JavaScript result processing. The positive application was published,
with expected totals 14 and -2. The original target README was unchanged
in each run. Negative control in each run specifically produced compiler
static assertion "ABI signature mismatch" and no rejected output directory.

Observed push workflow snapshot for 30bb30d: 25 successful, two failed,
one in progress (28 returned). Main CI run 48230399174 passed. External
capability selection run 48230399055 and registry discovery/polyglot bridge
run 48230399054 failed. This is not a complete green matrix.

Limits: repeated locally authored scalar fixture, not three distinct
applications or independently discovered upstream implementations. Vector
and structured ABI orchestration and automatic discovery dispatch still
require separate qualification. Docker runc is not independent hostile-code
isolation certification. No additional upstream execution, new authorization
or production deployment. Previous concurrent commits preserved.
