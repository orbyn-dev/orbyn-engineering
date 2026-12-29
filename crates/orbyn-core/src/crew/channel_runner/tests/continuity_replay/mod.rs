//! Replay tests for Crew continuity behavior across long runs, stalled workers, and dependent
//! delegation batches.
//!
//! Trace (a): a productive channel bot crosses the 20-step window continuously, finishes with
//! `Done`, and wakes the Chief automatically. Trace (b): a running goal
//! worker that goes quiet/stalled gets monitoring notices and at most one checkpoint ask per
//! episode, with no cancellation. Trace (c): two workers with a dependency; the Chief delegates two
//! bots in one batch (backend `api`, frontend `docs`), the dependent `ui` step is released early when
//! `api` succeeds while `docs` still runs, and the wake counts/duplicates/proof are recorded.

mod dependency;
mod long_task;
mod regressions;
mod stalled;
mod support;
