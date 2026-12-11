//! Opt-in, payload-free diagnostic timings. Nested spans are inclusive.
use std::{io::Write, time::Instant};

struct TimingEvent {
    stage: &'static str,
    elapsed_ms: u128,
    ok: bool,
}
impl TimingEvent {
    fn line(&self) -> String {
        format!(
            "COMPOSER_STAGE_TIMING {{\"stage\":\"{}\",\"elapsed_ms\":{},\"ok\":{}}}",
            self.stage, self.elapsed_ms, self.ok
        )
    }
}
fn measure_with<T, E>(
    stage: &'static str,
    operation: impl FnOnce() -> Result<T, E>,
    emit: impl FnOnce(TimingEvent),
) -> Result<T, E> {
    let start = Instant::now();
    let result = operation();
    emit(TimingEvent {
        stage,
        elapsed_ms: start.elapsed().as_millis(),
        ok: result.is_ok(),
    });
    result
}

pub(crate) fn measure<T, E>(
    stage: &'static str,
    operation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    if std::env::var("COMPOSER_STAGE_TIMING").as_deref() != Ok("1") {
        return operation();
    }
    measure_with(stage, operation, |event| {
        let _ = writeln!(std::io::stderr().lock(), "{}", event.line());
    })
}

// Separate opt-in stream: existing completed-span consumers stay compatible.
// Emit before entering a blocking call and flush immediately, including errors.
fn discovery_span_with<T, E>(
    stage: &'static str,
    slot: usize,
    query_index: usize,
    operation: impl FnOnce() -> Result<T, E>,
    mut emit: impl FnMut(serde_json::Value),
) -> Result<T, E> {
    let start = Instant::now();
    emit(serde_json::json!({"phase":"start","stage":stage,"slot":slot,"query_index":query_index}));
    let result = operation();
    emit(
        serde_json::json!({"phase":"finish","stage":stage,"slot":slot,"query_index":query_index,
        "elapsed_ms":start.elapsed().as_millis(),"ok":result.is_ok()}),
    );
    result
}

pub(crate) fn discovery_trace_enabled() -> bool {
    std::env::var("COMPOSER_DISCOVERY_TRACE").as_deref() == Ok("1")
}

pub(crate) fn discovery_event(event: serde_json::Value) {
    if discovery_trace_enabled() {
        let mut err = std::io::stderr().lock();
        let _ = writeln!(err, "COMPOSER_DISCOVERY_TRACE {event}");
        let _ = err.flush();
    }
}

pub(crate) fn discovery_span<T, E>(
    stage: &'static str,
    slot: usize,
    query_index: usize,
    operation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    if !discovery_trace_enabled() {
        return operation();
    }
    discovery_span_with(stage, slot, query_index, operation, discovery_event)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_trace_emits_start_before_operation_and_redacts_failure() {
        use std::cell::RefCell;
        let events = RefCell::new(Vec::<serde_json::Value>::new());
        let result = discovery_span_with(
            "github_search",
            2,
            3,
            || {
                assert_eq!(events.borrow().len(), 1);
                assert_eq!(events.borrow()[0]["phase"], "start");
                Err::<(), _>("private response")
            },
            |event| events.borrow_mut().push(event),
        );
        assert_eq!(result, Err("private response"));
        let events = events.into_inner();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1]["phase"], "finish");
        assert_eq!(events[1]["slot"], 2);
        assert_eq!(events[1]["query_index"], 3);
        assert_eq!(events[1]["ok"], false);
        assert!(events[1]["elapsed_ms"].is_number());
        assert!(
            !serde_json::to_string(&events)
                .unwrap()
                .contains("private response")
        );
    }

    #[test]
    fn stage_timer_preserves_result_and_records_error_without_payload() {
        let mut events = Vec::new();
        let result = measure_with(
            "component_preflight",
            || Err::<(), _>("private error"),
            |event| events.push(event),
        );
        assert_eq!(result, Err("private error"));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].stage, "component_preflight");
        assert!(!events[0].ok);
        assert!(!events[0].line().contains("private error"));
        let result = measure_with(
            "source_acquisition",
            || Ok::<_, ()>(17),
            |event| events.push(event),
        );
        assert_eq!(result, Ok(17));
        assert_eq!(events.len(), 2);
        assert!(events[1].ok);
    }
}
