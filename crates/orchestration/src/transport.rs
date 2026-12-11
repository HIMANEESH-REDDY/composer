//! Bounded recovery for read-only public metadata and local model inference.
use std::process::{Command, Output};

pub(crate) fn transient_curl_exit(code: Option<i32>) -> bool {
    // DNS/connect/partial transfer/timeout/empty reply/send/receive failures.
    // Certificate failures, malformed URLs, HTTP authentication errors and
    // size-limit violations are deliberately excluded.
    matches!(code, Some(5 | 6 | 7 | 18 | 28 | 52 | 55 | 56))
}

fn transient_http(code: &[u8]) -> bool {
    matches!(code, b"408" | b"429" | b"500" | b"502" | b"503" | b"504")
}

fn bounded_retry<T>(
    mut attempt: impl FnMut() -> T,
    retryable: impl Fn(&T) -> bool,
    mut delay: impl FnMut(),
) -> T {
    let first = attempt();
    if retryable(&first) {
        delay();
        attempt()
    } else {
        first
    }
}

pub(crate) fn public_metadata_output(
    command: &mut Command,
    max_bytes: usize,
) -> std::io::Result<Output> {
    bounded_retry(
        || command.output(),
        |result| {
            result.as_ref().is_ok_and(|output| {
                output.stdout.len() <= max_bytes
                    && (transient_curl_exit(output.status.code())
                        || (output.status.success()
                            && output
                                .stdout
                                .rsplit(|b| *b == b'\n')
                                .next()
                                .is_some_and(transient_http)))
            })
        },
        || std::thread::sleep(std::time::Duration::from_secs(1)),
    )
}

pub(crate) const LOCAL_TRANSIENT: &str = "local provider transient transport failure";

pub(crate) fn local_inference(
    attempt: impl FnMut() -> Result<String, String>,
) -> Result<String, String> {
    bounded_retry(
        attempt,
        |result| result.as_ref().is_err_and(|error| error == LOCAL_TRANSIENT),
        || std::thread::sleep(std::time::Duration::from_secs(1)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retries_once_and_only_for_transient_failures() {
        let mut attempts = 0;
        let result = bounded_retry(
            || {
                attempts += 1;
                28
            },
            |code| transient_curl_exit(Some(*code)),
            || {},
        );
        assert_eq!((result, attempts), (28, 2));
        for permanent in [3, 22, 23, 60, 63] {
            let mut calls = 0;
            bounded_retry(
                || {
                    calls += 1;
                    permanent
                },
                |code| transient_curl_exit(Some(*code)),
                || {},
            );
            assert_eq!(calls, 1);
        }
        assert!(transient_http(b"503"));
        assert!(transient_http(b"429"));
        assert!(!transient_http(b"404"));
        assert!(!transient_http(b"401"));
    }

    #[test]
    fn recovery_returns_fresh_result_not_failed_attempt() {
        let mut replies = [Err("temporary"), Ok("valid")].into_iter();
        assert_eq!(
            bounded_retry(|| replies.next().unwrap(), Result::is_err, || {}),
            Ok("valid")
        );
    }
}
