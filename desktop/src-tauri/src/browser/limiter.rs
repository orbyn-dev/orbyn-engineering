//! Bounded concurrency gate for desktop browser page checks.
//!
//! Caps simultaneous WebView page-check workers and bounds the waiting queue so a burst
//! of requests cannot spawn unbounded threads or WebViews, and allows application exit
//! to unblock queued waiters immediately.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

/// Maximum simultaneous page-check executions (and hidden WebView windows).
pub const MAX_CONCURRENT_PAGE_CHECKS: usize = 3;

/// Maximum page-check requests allowed to wait for an execution slot before
/// shedding load with an explicit busy error.
pub const MAX_QUEUED_PAGE_CHECKS: usize = 16;

const BUSY_ERROR: &str = "Too many page checks are already running. Try again shortly.";
const SHUTDOWN_ERROR: &str = "The desktop app is shutting down.";
const TIMEOUT_ERROR: &str = "The page ran out of time and was stopped.";

static GLOBAL_LIMITER: OnceLock<Arc<PageCheckLimiter>> = OnceLock::new();

/// Shared process-wide limiter used by `browser::on_request` and `browser::shutdown`.
pub(super) fn global() -> &'static Arc<PageCheckLimiter> {
    GLOBAL_LIMITER
        .get_or_init(|| PageCheckLimiter::new(MAX_CONCURRENT_PAGE_CHECKS, MAX_QUEUED_PAGE_CHECKS))
}

/// Signals shutdown on the process-wide page-check limiter, waking all queued waiters
/// immediately and rejecting subsequent requests.
pub fn shutdown() {
    if let Some(limiter) = GLOBAL_LIMITER.get() {
        limiter.shutdown();
    } else {
        // Ensure a late request arriving during exit also sees shutdown immediately.
        global().shutdown();
    }
}

/// Admits `request` through the global bounded limiter and executes `job` on a worker thread.
/// Rejects immediately on the caller's thread (spawning no thread) if the wait queue is full
/// or the application is shutting down.
pub(super) fn dispatch(
    app: &tauri::AppHandle,
    request: super::Request,
    deadline: Instant,
    job: fn(&tauri::AppHandle, &super::Request, Instant) -> super::Answer,
) {
    let reservation = match global().reserve() {
        Ok(reservation) => reservation,
        Err(err) => {
            let line = super::Answer::Failed(err.message().to_owned()).line(&request.request_id);
            crate::tell_core(app, line);
            return;
        }
    };
    let app_worker = app.clone();
    let request_id = request.request_id.clone();
    let spawned = std::thread::Builder::new()
        .name("page-check".to_owned())
        .spawn(move || {
            let answer = match reservation.wait_until(deadline) {
                Ok(_permit) => job(&app_worker, &request, deadline),
                Err(err) => super::Answer::Failed(err.message().to_owned()),
            };
            crate::tell_core(&app_worker, answer.line(&request.request_id));
        });
    if spawned.is_err() {
        let line = super::Answer::Failed("Could not start the page check worker.".to_owned())
            .line(&request_id);
        crate::tell_core(app, line);
    }
}

/// Why a page-check execution slot could not be acquired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcquireError {
    /// Active slots and the wait queue are both full.
    Busy,
    /// The application is shutting down.
    Shutdown,
    /// The request's deadline expired while waiting in the queue.
    TimedOut,
}

impl AcquireError {
    /// Plain-sentence failure reason sent back to the service.
    pub fn message(self) -> &'static str {
        match self {
            Self::Busy => BUSY_ERROR,
            Self::Shutdown => SHUTDOWN_ERROR,
            Self::TimedOut => TIMEOUT_ERROR,
        }
    }
}

struct LimiterState {
    active: usize,
    queued: usize,
    shutdown: bool,
}

/// Bounded semaphore with a capped wait queue and cooperative shutdown.
pub struct PageCheckLimiter {
    max_concurrent: usize,
    max_queued: usize,
    shutdown: AtomicBool,
    state: Mutex<LimiterState>,
    cvar: Condvar,
}

impl PageCheckLimiter {
    /// Creates a new limiter allowing at most `max_concurrent` active permits (clamped to
    /// at least 1) and at most `max_queued` waiting requests.
    pub fn new(max_concurrent: usize, max_queued: usize) -> Arc<Self> {
        Arc::new(Self {
            max_concurrent: max_concurrent.max(1),
            max_queued,
            shutdown: AtomicBool::new(false),
            state: Mutex::new(LimiterState {
                active: 0,
                queued: 0,
                shutdown: false,
            }),
            cvar: Condvar::new(),
        })
    }

    fn lock_state(&self) -> MutexGuard<'_, LimiterState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Returns true once `shutdown()` has been called.
    pub fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    /// Marks the limiter as shutting down, waking every queued waiter immediately.
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let mut state = self.lock_state();
        state.shutdown = true;
        drop(state);
        self.cvar.notify_all();
    }

    /// Non-blocking admission check used on the caller's thread before spawning work.
    ///
    /// Returns an immediate permit if a slot is free, a bounded queue ticket if the wait
    /// queue has room, or `AcquireError::Busy` / `AcquireError::Shutdown` without blocking.
    pub fn reserve(self: &Arc<Self>) -> Result<Reservation, AcquireError> {
        if self.is_shutdown() {
            return Err(AcquireError::Shutdown);
        }
        let mut state = self.lock_state();
        if state.shutdown {
            return Err(AcquireError::Shutdown);
        }
        if state.active < self.max_concurrent {
            state.active += 1;
            return Ok(Reservation::Permit(PageCheckPermit {
                limiter: Arc::clone(self),
            }));
        }
        if state.queued < self.max_queued {
            state.queued += 1;
            return Ok(Reservation::Queued(QueuedTicket {
                limiter: Arc::clone(self),
                armed: true,
            }));
        }
        Err(AcquireError::Busy)
    }

    /// Acquires an execution permit, waiting if all active slots are busy and the wait
    /// queue has capacity.
    #[allow(dead_code)] // Used by tests and direct blocking callers.
    pub fn acquire(self: &Arc<Self>) -> Result<PageCheckPermit, AcquireError> {
        self.reserve()?.wait()
    }
}

/// Result of a non-blocking admission check.
pub enum Reservation {
    /// An active execution slot was granted immediately.
    Permit(PageCheckPermit),
    /// A spot in the bounded wait queue was reserved; wait on it to obtain a permit.
    Queued(QueuedTicket),
}

impl Reservation {
    /// Waits without a deadline until a permit is available or shutdown occurs.
    #[allow(dead_code)]
    pub fn wait(self) -> Result<PageCheckPermit, AcquireError> {
        match self {
            Self::Permit(permit) => Ok(permit),
            Self::Queued(ticket) => ticket.wait_inner(None),
        }
    }

    /// Waits until a permit is available, shutdown occurs, or `deadline` passes.
    pub fn wait_until(self, deadline: Instant) -> Result<PageCheckPermit, AcquireError> {
        match self {
            Self::Permit(permit) => Ok(permit),
            Self::Queued(ticket) => ticket.wait_inner(Some(deadline)),
        }
    }
}

/// RAII queue ticket. Dropping it before `wait_inner` releases the reserved queue slot.
pub struct QueuedTicket {
    limiter: Arc<PageCheckLimiter>,
    armed: bool,
}

impl QueuedTicket {
    fn wait_inner(mut self, deadline: Option<Instant>) -> Result<PageCheckPermit, AcquireError> {
        let mut state = self.limiter.lock_state();
        // Ownership of decrementing `state.queued` moves into this loop.
        self.armed = false;
        loop {
            if state.shutdown {
                state.queued = state.queued.saturating_sub(1);
                return Err(AcquireError::Shutdown);
            }
            if state.active < self.limiter.max_concurrent {
                state.queued = state.queued.saturating_sub(1);
                state.active += 1;
                return Ok(PageCheckPermit {
                    limiter: Arc::clone(&self.limiter),
                });
            }
            match deadline {
                Some(limit) => {
                    let left = limit.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        state.queued = state.queued.saturating_sub(1);
                        return Err(AcquireError::TimedOut);
                    }
                    let (guard, _) = self
                        .limiter
                        .cvar
                        .wait_timeout(state, left)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state = guard;
                }
                None => {
                    state = self
                        .limiter
                        .cvar
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            }
        }
    }
}

impl Drop for QueuedTicket {
    fn drop(&mut self) {
        if self.armed {
            let mut state = self.limiter.lock_state();
            state.queued = state.queued.saturating_sub(1);
        }
    }
}

/// RAII execution permit. Dropping it always releases the active slot and wakes a waiter.
pub struct PageCheckPermit {
    limiter: Arc<PageCheckLimiter>,
}

impl Drop for PageCheckPermit {
    fn drop(&mut self) {
        let mut state = self.limiter.lock_state();
        state.active = state.active.saturating_sub(1);
        drop(state);
        self.limiter.cvar.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    #[test]
    fn active_executions_never_exceed_max_concurrent_under_burst() {
        let max_concurrent = 3;
        let limiter = PageCheckLimiter::new(max_concurrent, 32);
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let completed = Arc::new(AtomicUsize::new(0));
        let start = Arc::new(Barrier::new(18));

        let mut handles = Vec::new();
        for _ in 0..18 {
            let limiter = Arc::clone(&limiter);
            let active = Arc::clone(&active);
            let peak = Arc::clone(&peak);
            let completed = Arc::clone(&completed);
            let start = Arc::clone(&start);
            handles.push(std::thread::spawn(move || {
                start.wait();
                let _permit = limiter.acquire().expect("within queue bound");
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(15));
                active.fetch_sub(1, Ordering::SeqCst);
                completed.fetch_add(1, Ordering::SeqCst);
            }));
        }

        for handle in handles {
            handle.join().expect("worker joined");
        }
        assert_eq!(completed.load(Ordering::SeqCst), 18);
        assert!(
            peak.load(Ordering::SeqCst) <= max_concurrent,
            "peak concurrency {} exceeded {max_concurrent}",
            peak.load(Ordering::SeqCst)
        );
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn requests_exceeding_max_queued_are_rejected_immediately_as_busy() {
        let limiter = PageCheckLimiter::new(2, 2);
        let p1 = limiter.reserve().expect("slot 1");
        let p2 = limiter.reserve().expect("slot 2");
        let q1 = limiter.reserve().expect("queue 1");
        let q2 = limiter.reserve().expect("queue 2");

        let started = Instant::now();
        let overflow = limiter.reserve();
        assert!(matches!(overflow, Err(AcquireError::Busy)));
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "busy rejection must be immediate"
        );

        // Dropping a queued ticket frees its queue slot cleanly.
        drop(q1);
        let q3 = limiter.reserve().expect("freed queue slot");
        drop(q3);
        drop(q2);
        drop(p1);
        drop(p2);
    }

    #[test]
    fn shutdown_unblocks_queued_waiters_and_rejects_new_acquires() {
        let limiter = PageCheckLimiter::new(1, 4);
        let held = limiter.acquire().expect("initial permit");

        let mut waiters = Vec::new();
        for _ in 0..3 {
            let reservation = limiter.reserve().expect("queued");
            waiters.push(std::thread::spawn(move || reservation.wait()));
        }

        let started = Instant::now();
        limiter.shutdown();

        for waiter in waiters {
            let outcome = waiter.join().expect("waiter joined");
            assert!(matches!(outcome, Err(AcquireError::Shutdown)));
        }
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "shutdown must wake queued waiters promptly"
        );
        assert!(matches!(limiter.acquire(), Err(AcquireError::Shutdown)));
        drop(held);
    }

    #[test]
    fn panic_while_holding_permit_releases_slot_cleanly() {
        let limiter = PageCheckLimiter::new(1, 2);
        let worker_limiter = Arc::clone(&limiter);
        let handle = std::thread::spawn(move || {
            let _permit = worker_limiter.acquire().expect("permit");
            panic!("simulated page check panic");
        });
        assert!(handle.join().is_err());

        // The single slot must be available immediately after the panic unwound `_permit`.
        let next = limiter.reserve().expect("slot released after panic");
        assert!(matches!(next, Reservation::Permit(_)));
    }

    #[test]
    fn queued_waiter_respects_deadline_and_frees_queue_slot() {
        let limiter = PageCheckLimiter::new(1, 1);
        let _held = limiter.acquire().expect("held slot");

        let reservation = limiter.reserve().expect("queued");
        let outcome = reservation.wait_until(Instant::now() + Duration::from_millis(25));
        assert!(matches!(outcome, Err(AcquireError::TimedOut)));

        // The queue slot must have been released on timeout.
        let next = limiter.reserve().expect("queue slot freed after timeout");
        assert!(matches!(next, Reservation::Queued(_)));
    }
}
