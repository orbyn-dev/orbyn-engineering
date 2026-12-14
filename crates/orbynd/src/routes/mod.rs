//! The HTTP routes, one module per area. Each module owns its route list and the
//! handlers behind it; this one merges them and applies the credential, activity and
//! origin layers.

pub mod account;
mod agent_device;
mod agent_mcp;
mod assets;
mod auth;
mod automations;
mod blocks;
mod checkpoints;
mod classes;
mod code_mode;
mod composer;
mod crew;
mod crew_always_on;
mod crew_areas;
mod crew_backtest;
mod crew_board;
mod crew_briefing;
mod crew_capacity;
mod crew_channel;
mod crew_continuity;
mod crew_decisions;
#[cfg(debug_assertions)]
mod crew_dev;
mod crew_escapes;
mod crew_futures;
#[cfg(test)]
mod crew_guards;
mod crew_lessons;
mod crew_maintenance;
mod crew_map;
mod crew_oracle;
mod crew_skill_proposals;
mod crew_tasks;
mod crew_workspaces;
mod devices;
mod engine_credentials;
mod engines;
mod explorer;
mod files;
mod gate;
mod governance;
mod interactions;
mod issues;
mod library;
mod mcp_apps;
mod media;
mod memory;
mod precompressed;
mod preview;
mod profiles;
mod projects;
mod pulls;
mod raw_files;
mod renders;
mod repos;
mod runs;
mod secrets;
mod sem;
mod settings;
mod shell;
mod skills;
mod source_control;
mod stream;
pub mod stream_mux;
mod terminal;
mod text_generators;
mod threads;
mod tools;
mod ui;
mod updates;
pub mod usage;
mod workspace;

#[cfg(test)]
mod account_approval_tests;
#[cfg(test)]
mod account_canary_tests;
#[cfg(test)]
mod account_logging_tests;
#[cfg(test)]
mod account_tests;
#[cfg(test)]
mod crew_add_check_tests;
#[cfg(test)]
mod crew_areas_tests;
#[cfg(test)]
mod crew_background_tests;
#[cfg(test)]
mod crew_backtest_tests;
#[cfg(test)]
mod crew_board_tests;
#[cfg(test)]
mod crew_cancel_tests;
#[cfg(test)]
mod crew_capacity_tests;
#[cfg(test)]
mod crew_channel_tests;
#[cfg(test)]
mod crew_classes_tests;
#[cfg(test)]
mod crew_continuity_tests;
#[cfg(test)]
mod crew_dashboard_tests;
#[cfg(test)]
mod crew_decisions_tests;
#[cfg(test)]
mod crew_escapes_tests;
#[cfg(test)]
mod crew_forge_resolve_tests;
#[cfg(test)]
mod crew_guard_tests;
#[cfg(test)]
mod crew_held_tests;
#[cfg(test)]
mod crew_lead_tests;
#[cfg(test)]
mod crew_lessons_tests;
#[cfg(test)]
mod crew_manual_tests;
#[cfg(test)]
mod crew_map_tests;
#[cfg(test)]
mod crew_needs_you_tests;
#[cfg(test)]
mod crew_notify_tests;
#[cfg(test)]
mod crew_oracle_tests;
#[cfg(test)]
mod crew_prove_head_tests;
#[cfg(all(test, unix))]
mod crew_rerun_tests;
#[cfg(test)]
mod crew_retry_tests;
#[cfg(test)]
mod crew_review_add_lane_tests;
#[cfg(test)]
mod crew_self_stop_tests;
#[cfg(test)]
mod crew_skill_proposals_tests;
#[cfg(test)]
mod crew_start_from_brief_tests;
#[cfg(test)]
mod crew_tasks_tests;
#[cfg(test)]
mod crew_tests;
#[cfg(test)]
mod crew_worker_provider_tests;
#[cfg(test)]
mod engine_credentials_tests;
#[cfg(test)]
mod engine_host_tests;
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod gate_tests;
#[cfg(test)]
mod governance_tests;
#[cfg(test)]
mod json_refusal_tests;
#[cfg(test)]
mod library_tests;
#[cfg(test)]
mod never_asks_tests;
#[cfg(test)]
mod photo_conversion_tests;
#[cfg(test)]
mod profiles_tests;
#[cfg(test)]
mod projects_tests;
#[cfg(test)]
mod secrets_tests;
#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod transcripts_tests;
#[cfg(test)]
mod usage_cursor_tests;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::from_fn_with_state;

use crate::http::access;
use crate::http::{AppState, note_activity};

const BODY_LIMIT: usize = 4 * 1024 * 1024;

pub fn router(state: AppState) -> Router {
    let access = state.access.clone();
    let protected = Router::new()
        .merge(account::routes(state.clone()))
        .merge(crew::routes(state.clone()))
        .merge(devices::routes())
        .merge(agent_device::person_routes())
        .merge(media::routes())
        .merge(settings::routes())
        .merge(secrets::routes(state.clone()))
        .merge(engine_credentials::routes(state.clone()))
        .merge(projects::routes())
        .merge(threads::routes())
        .merge(workspace::routes())
        .merge(shell::routes())
        .merge(updates::routes())
        .merge(composer::routes())
        .merge(assets::routes())
        .merge(checkpoints::routes())
        .merge(code_mode::routes())
        .merge(issues::routes())
        .merge(profiles::routes())
        .merge(repos::routes())
        .merge(library::routes())
        .merge(memory::routes())
        .merge(explorer::routes())
        .merge(files::routes())
        .merge(raw_files::routes())
        .merge(mcp_apps::routes())
        .merge(renders::routes())
        .merge(source_control::routes())
        .merge(sem::routes())
        .merge(pulls::routes())
        .merge(usage::routes())
        .merge(engines::routes(state.clone()))
        .merge(automations::routes())
        .merge(blocks::routes())
        .merge(preview::routes())
        .merge(runs::routes(state.clone()))
        .merge(interactions::routes())
        .merge(skills::routes())
        .merge(tools::routes())
        .merge(gate::routes())
        .merge(governance::routes())
        .merge(stream::routes())
        .merge(stream_mux::routes())
        .merge(terminal::routes())
        .merge(text_generators::routes())
        .route_layer(from_fn_with_state(state.clone(), note_activity))
        .route_layer(from_fn_with_state(access.clone(), classes::require_person))
        .route_layer(from_fn_with_state(access.clone(), access::require_auth));
    Router::new()
        .merge(protected)
        .merge(auth::routes())
        .merge(automations::public_routes())
        .merge(agent_mcp::routes())
        .merge(agent_device::agent_routes())
        .fallback(ui::serve)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(from_fn_with_state(access, access::guard_origin))
        .with_state(state)
}
