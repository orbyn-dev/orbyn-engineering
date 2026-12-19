//! Baseline replay of the current Crew continuity limits. Characterization only: nothing here
//! changes production behavior; these tests record what the base revision does so Slice 1/2 can
//! prove their effect against it.
//!
//! Trace (a): a productive channel bot crosses the 20-step window, pauses with `Stopped · turn
//! budget`, produces no Chief auto-wake, and the direct Continue action resets the window. Trace (b): a running goal
//! worker that goes quiet/stalled gets monitoring notices and at most one checkpoint ask per
//! episode, with no cancellation. Trace (c): two workers with a dependency; the Chief delegates two
//! bots in one batch (backend `api`, frontend `docs`), the dependent `ui` step is released early when
//! `api` succeeds while `docs` still runs, and the wake counts/duplicates/proof are recorded.

mod dependency;
mod long_task;
mod regressions;
mod stalled;
mod support;
