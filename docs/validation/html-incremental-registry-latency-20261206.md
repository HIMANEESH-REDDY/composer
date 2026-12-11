# HTML construction latency: early reviewed-release recovery

## Baseline (actual published applications)
Fresh verification read H10/H11/H12 retained reports and publication evidence, checked six recorded SHA-256 values, and compared all 30 actual intermediate/final node outputs with the unchanged five independent graph cases per trial. All matched. Each trial has two independently verified runtime families and a retained publication. Owner-authorized development only; no independent production certification.

| Trial | Wall seconds | Discovery seconds | JavaScript broad queries | Registry recovery probes |
| --- | ---: | ---: | ---: | ---: |
| H10 | 390.750 | 238.292 | 8 | 2 |
| H11 | 386.125 | 229.621 | 8 | 2 |
| H12 | 389.360 | 232.418 | 8 | 2 |

Mean wall 388.745 seconds; mean discovery 233.444 seconds. Nested timing spans are inclusive, not additive. The H12 report shows an already-discovered wrapper at a nonapproved revision and subsequent exact reviewed release recovery after exhausting all eight broad queries.

## Scoped optimization
Try same-repository registry recovery during discovery when a relevant repository already observed has a distinct explicitly approved revision and no exact approved candidate has yet appeared. Unapproved-only repositories cannot consume early probes. Incremental and final recovery share the original two-repository probe bound; no repeated probes. Keep repository/entrypoint matching, exact pin, protocol eligibility, original independent component/graph cases, provisioning and publication gates. Discovery-only mode retains its existing behavior. No source injection or new authorization.

RED regression exit 101 (per-slot probe budget not retained); GREEN discovery suite 24 passed, 0 failed, 8 ignored. Full workspace 461 passed, 0 failed, 84 ignored, 46 summaries, exit 0. Formatting and diff checks passed. CLI rebuilt exit 0, SHA256 A5F9962CF9D037FACE388A56A7162CAC9A7E8F8C271B42AB99C5023EDD20F0D4. Fresh live registry regression against retained discovery metadata passed, 24.75s, exact jstransformer-escape-html@1.1.0 commit 0f03a5e07c889b5543442b22e214e0fb50174ae6; two probes; pinned-manifest mismatch and unreviewed release-tag refusals preserved. This read-only test exercises the shared recovery implementation, not the full incremental construction path.

Reverified owner authorization, packet, unchanged fixtures, both dependency cache digests and pinned Docker images. Optimized H13 launch refused by 3 GiB prelaunch guard (2636660 KiB free); no H13 report or new publication. No unrelated workloads terminated. No measured post-change end-to-end improvement, no additional unfamiliar application acceptance. A fresh successful construction with identical contracts, actual outputs and dependency identities, then repeated measurements, is required before claiming a latency improvement.
