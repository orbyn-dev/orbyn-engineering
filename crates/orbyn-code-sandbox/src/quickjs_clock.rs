//! CPU clock accounting for [`super::QuickJsExecutor`].
//!
//! Tracks active JavaScript execution separately from host tool calls using RAII guards so
//! concurrent `Promise.all` calls, early returns, and panics cannot corrupt or leak pause state.

use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

/// Script CPU time: the time JavaScript has been running, not the time spent waiting on a tool.
pub(super) struct Clock {
    used: Duration,
    since: Option<Instant>,
    script_active: bool,
    polling: bool,
    in_flight_host_calls: usize,
}

impl Clock {
    pub(super) fn new() -> Self {
        Self {
            used: Duration::ZERO,
            since: None,
            script_active: false,
            polling: false,
            in_flight_host_calls: 0,
        }
    }

    pub(super) fn elapsed_total(&self) -> Duration {
        let running = self.since.map_or(Duration::ZERO, |since| since.elapsed());
        self.used + running
    }

    fn should_run(&self) -> bool {
        self.script_active && self.polling && self.in_flight_host_calls == 0
    }

    fn sync(&mut self) {
        if self.should_run() {
            if self.since.is_none() {
                self.since = Some(Instant::now());
            }
        } else if let Some(since) = self.since.take() {
            self.used += since.elapsed();
        }
    }
}

pub(super) struct PollClockGuard<'a>(&'a Mutex<Clock>);

impl Drop for PollClockGuard<'_> {
    fn drop(&mut self) {
        let mut clock = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clock.polling = false;
        clock.sync();
    }
}

pub(super) struct ScriptClockGuard<'a>(&'a Mutex<Clock>);

impl Drop for ScriptClockGuard<'_> {
    fn drop(&mut self) {
        let mut clock = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clock.script_active = false;
        clock.sync();
    }
}

pub(super) struct HostCallClockGuard<'a>(&'a Mutex<Clock>);

impl Drop for HostCallClockGuard<'_> {
    fn drop(&mut self) {
        let mut clock = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clock.in_flight_host_calls = clock.in_flight_host_calls.saturating_sub(1);
        clock.sync();
    }
}

pub(super) fn begin_poll(clock: &Mutex<Clock>) -> PollClockGuard<'_> {
    let mut guard = clock.lock().expect("clock");
    guard.polling = true;
    guard.sync();
    PollClockGuard(clock)
}

pub(super) fn resume_script(clock: &Mutex<Clock>) -> ScriptClockGuard<'_> {
    let mut guard = clock.lock().expect("clock");
    guard.script_active = true;
    guard.sync();
    ScriptClockGuard(clock)
}

pub(super) fn pause_for_host_call(clock: &Mutex<Clock>) -> HostCallClockGuard<'_> {
    let mut guard = clock.lock().expect("clock");
    guard.in_flight_host_calls += 1;
    guard.sync();
    HostCallClockGuard(clock)
}

/// Wraps a host-side future so its poll time pauses the script CPU clock using an RAII
/// `in_flight_host_calls` guard (`0 -> 1` pauses, `1 -> 0` resumes).
pub(super) struct PausedFuture<'a, 'f, F> {
    pub(super) clock: &'a Mutex<Clock>,
    pub(super) inner: Pin<&'f mut F>,
}

impl<F: Future> Future for PausedFuture<'_, '_, F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let _pause = pause_for_host_call(self.clock);
        self.inner.as_mut().poll(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_call_clock_guard_refcounts_nested_pauses_and_recovers_from_panic() {
        let clock = Mutex::new(Clock::new());
        let _poll = begin_poll(&clock);
        let _script = resume_script(&clock);
        assert!(clock.lock().expect("clock").since.is_some());

        // 0 -> 1 pauses the clock.
        let g1 = pause_for_host_call(&clock);
        {
            let state = clock.lock().expect("clock");
            assert_eq!(state.in_flight_host_calls, 1);
            assert!(state.since.is_none());
        }

        // 1 -> 2 keeps the clock paused.
        let g2 = pause_for_host_call(&clock);
        {
            let state = clock.lock().expect("clock");
            assert_eq!(state.in_flight_host_calls, 2);
            assert!(state.since.is_none());
        }

        // 2 -> 1 keeps the clock paused while another host call is still in flight.
        drop(g1);
        {
            let state = clock.lock().expect("clock");
            assert_eq!(state.in_flight_host_calls, 1);
            assert!(state.since.is_none());
        }

        // 1 -> 0 resumes the clock.
        drop(g2);
        {
            let state = clock.lock().expect("clock");
            assert_eq!(state.in_flight_host_calls, 0);
            assert!(state.since.is_some());
        }

        // Unwinding through a panic releases the guard and never leaks pause state.
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = pause_for_host_call(&clock);
            assert_eq!(clock.lock().expect("clock").in_flight_host_calls, 1);
            panic!("simulated host call panic");
        }));
        assert!(panicked.is_err());
        {
            let state = clock.lock().expect("clock");
            assert_eq!(state.in_flight_host_calls, 0);
            assert!(state.since.is_some());
        }
    }
}
