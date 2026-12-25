//! Crew on fake engines. `routing::filters`, `routing::scoring` and `routing::overrides` run the pure router
//! and `routing::stamp` checks drafts and the guards: no process starts. `lifecycle::lifecycle` and
//! `checks::verify` test the task rules and the verifier. `lifecycle::core`, `lifecycle::starts` and
//! `lifecycle::runs` use a real `Core` with a scripted engine: `starts` for what a start refuses, `runs`
//! for a task from its first turn to its end.

mod areas;
mod autopilot;
mod background;
mod bus;
mod capacity;
mod checkpoint;
mod checks;
mod chief_selection;
mod classes;
mod code_mode;
mod context_restore;
mod deliverables;
mod direct;
mod direct_attachments;
mod direct_failure_code;
mod direct_failure_legacy;
mod direct_parking;
mod direct_queue;
mod direct_race;
mod direct_settlement;
mod escapes;
mod flow;
mod forge;
mod held_read_model;
mod issues;
mod lessons;
mod lifecycle;
mod monitoring_route;
mod needs_you;
mod replay;
mod restore;
mod restore_bounds;
mod review;
mod routing;
mod scope_hints;
mod selection_wiring;
mod session_view;
pub(in crate::crew) mod support;
mod update_compaction_handoff;
mod worker;

pub(in crate::crew::tests) use support::fake;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(in crate::crew::tests) use support::harness;
