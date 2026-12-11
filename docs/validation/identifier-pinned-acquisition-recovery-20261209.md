# Bounded pinned Git acquisition recovery

Trial 2 failed while cloning its approved Python candidate, with Git RPC curl error 28. This patch permits one fresh acquisition attempt, after a one-second delay, for an exact 40-hex pinned request with a recognized transient Git RPC/curl diagnostic. Each attempt independently reserves a unique checkout and verifies the exact commit; there is no unpinned fallback. Permanent errors, certificate and authentication failures, and cleanup failures are not retried. Failed checkout cleanup also accepts an already absent destination, because Git can remove its own failed checkout.

Windows validation: `cargo test -p composer-repository --lib --locked --offline -j 1` passed 16 tests, failed 0, ignored 3. Four new tests cover the recorded timeout, bounded fetch recovery, refusal of nonretryable failures and real partial-tree cleanup. The transport failure/recovery tests use first-party injected outcomes, not a live Git outage. Formatting and diff checks passed.

The retry count is bounded, not a hard process deadline. Verified offline archive/cache reuse is not implemented in this patch and remains a separate recovery step requiring exact provenance and packet binding. No new upstream acquisition/execution trial, dependency changes, authorization consumption or deployment. Application acceptance remains 0/15. CI skipped.
