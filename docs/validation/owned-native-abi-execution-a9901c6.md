# Owned native ABI execution and CI inspection

Source revision: 5dc9588b8e230afd9ac60e263c0b7885aacbb6ff.
Concurrent main a9901c6ddb639b51e25723192dfdeae3b9fee218 adds evidence only;
the generator sources and workspace manifests are unchanged.

## Fresh execution

The Windows Docker Linux daemon was unavailable (named pipe missing).
No Docker Desktop configuration or runtime was changed. Instead, the exact
native_abi.rs and owned_native_abi.rs files from the source revision were
copied into a disposable Rust crate, built offline with serde 1.0.229 and
serde_json 1.0.157, and used to generate two owned ABI drafts. Exit zero.
The emitted six source texts were transferred to a separate Linux test
environment. SHA256 comparison of all six texts matched the Windows Rust
generator's output exactly. GCC/G++ 14.2.0 compiled both shared libraries.

| Draft | Artifact | SHA256 |
|---|---|---|
| scalar | C++ | f1608638bb517abaf7861368f780935c34109eed4ab28b126a690f0296ed9bd4 |
| scalar | header | 31ab029f9c1241bdc49d1f3bcd343974fa0c4339000b7aef8a5aa150d0e3719d |
| scalar | Python | cc769116c757c8c54e3f77611e89a0d479fc249d55a738d9069c154d8ea2224e |
| vector | C++ | 8bd252c67c36a03c6501975c7445c16382731fb619cd636681b7aeacdeaf83fc |
| vector | header | 1ddc39303c1d971df45cb69459d03ac67d6edf9d8a17d59f5e4af4956fc6234d |
| vector | Python | 17876bde94826928cc40b9b4bf55f362613621f377042917eae422ca14d82709 |

Locally authored fixtures:
- math.hpp: int64_t combine(int64_t,int64_t); implementation returns
  a*2+b, throws for a==99.
- vector.hpp: std::vector<double> scale(const std::vector<double>&,double);
  implementation returns a copied vector scaled by the second argument,
  throws for factor 99.
- Scalar generator signature: i64,i64 -> i64. Vector: f64_vector,f64 ->
  f64_vector. Native adapter is compiled using g++ -std=c++17 -shared -fPIC
  composer_abi.cpp fixture.cpp -o libcomposer.so.
- Python imports generated client.py and invokes ctypes.CDLL against each
  library. Independent C consumer is compiled with gcc -std=c17 and links
  libcomposer.so. Signature negative controls replace the expected return
  type in the header and require compiler failure with ABI signature mismatch.

Observed checks: 18 passed, zero failed.
1. Scalar positive (4,5 -> 13)
2. Scalar negative (-4,5 -> -3)
3. Boolean rejected
4. Out-of-range integer rejected
5. Wrong arity rejected
6. Native exception returned as Python RuntimeError
7. Independent C client: valid result, exception status, null output rejection
8. Scalar wrong return signature rejected by compiler
9. Vector [1.5,-2.0] scaled by 2.0 -> [3.0,-4.0]
10. Empty vector
11. 4096 element vector
12. 4097 element vector rejected
13. Integer vector element rejected
14. NaN element rejected
15. Infinite scalar rejected
16. Native vector exception
17. Nonfinite native result rejected
18. Vector wrong return signature rejected by compiler

This qualifies actual generated ABI compilation and invocation on local
fixtures. It does not qualify Composer's complete Docker-confined FFI
orchestration, upstream reuse, hostile-code isolation, or Windows-native
ABI execution. No third-party source trial was executed. No production
deployment or new execution authorization was performed.

## CI observations

5dc9588 push: 30 successful, two failed, all 32 observed completed.
Main CI run 48217892906 and gVisor run 48217893053 succeeded.
External capability selection run 48217892960 failed on the pinned
serde_core =1.0.229 resolution in a batch step. Registry polyglot bridge
run 48217892949 failed with incomplete model proposal after three attempts
and crate identity/release mismatch in separate live tests.
a9901c6: 25 successful, one failed among the 26 returned push runs.
Main CI run 48218081059 succeeded; external selection run 48218081250
failed. This is an observed workflow set, not proof every expected
workflow was triggered. Concurrent dependency remediation work is preserved.
