//! The HTTP routes, one module per area. Each module owns its route list and the
//! handlers behind it; this one merges them and applies the credential, activity and
//! origin layers.

#[path = "account/account.rs"]
pub mod account;
#[path = "engines/acp_registry/mod.rs"]
mod acp_registry;
#[path = "devices/agent_device.rs"]
mod agent_device;
#[path = "engines/agent_mcp.rs"]
mod agent_mcp;
#[path = "engines/antigravity/mod.rs"]
mod antigravity;
#[path = "devices/assets.rs"]
mod assets;
#[path = "account/auth.rs"]
mod auth;
#[path = "engines/automations.rs"]
mod automations;
#[path = "threads/blocks.rs"]
mod blocks;
#[path = "scm/checkout.rs"]
mod checkout;
#[path = "threads/checkpoints.rs"]
mod checkpoints;
mod classes;
#[path = "engines/claude_auth.rs"]
mod claude_auth;
#[path = "threads/code_mode.rs"]
mod code_mode;
#[path = "engines/codex/auth.rs"]
mod codex_auth;
#[path = "threads/composer.rs"]
mod composer;
mod crew;
mod crew_always_on;
#[path = "crew_intel/crew_areas.rs"]
mod crew_areas;
#[path = "crew_intel/crew_backtest.rs"]
mod crew_backtest;
#[path = "crew_tasks/crew_board.rs"]
mod crew_board;
mod crew_briefing;
#[path = "crew_intel/crew_capacity.rs"]
mod crew_capacity;
#[path = "crew_ops/crew_channel.rs"]
mod crew_channel;
#[path = "crew_ops/context_restore/mod.rs"]
mod crew_context_restore;
mod crew_continuity;
#[path = "crew_ops/crew_counterexamples.rs"]
mod crew_counterexamples;
#[path = "crew_ops/crew_decisions.rs"]
mod crew_decisions;
#[cfg(debug_assertions)]
#[path = "crew/crew_dev.rs"]
mod crew_dev;
#[path = "crew_ops/direct_attachments/mod.rs"]
mod crew_direct_attachments;
#[path = "crew_ops/crew_escapes.rs"]
mod crew_escapes;
#[path = "crew_ops/crew_futures.rs"]
mod crew_futures;
#[path = "crew_intel/crew_lessons.rs"]
mod crew_lessons;
mod crew_maintenance;
#[path = "crew_intel/crew_map.rs"]
mod crew_map;
#[path = "crew_intel/crew_oracle.rs"]
mod crew_oracle;
mod crew_reality;
#[path = "crew_intel/crew_rule_proposals.rs"]
mod crew_rule_proposals;
#[path = "crew_ops/selection/mod.rs"]
mod crew_selection;
#[path = "crew_ops/crew_skill_proposals.rs"]
mod crew_skill_proposals;
#[path = "crew_tasks/crew_tasks.rs"]
mod crew_tasks;
#[path = "crew_ops/crew_time_machine/mod.rs"]
mod crew_time_machine;
#[path = "crew_ops/tool_groups/mod.rs"]
mod crew_tool_groups;
#[path = "crew_ops/workflows/mod.rs"]
mod crew_workflows;
mod crew_workspaces;
#[path = "engines/cursor_auth.rs"]
mod cursor_auth;
#[path = "devices/devices.rs"]
mod devices;
#[path = "engines/engine_credentials.rs"]
mod engine_credentials;
#[path = "engines/engines.rs"]
mod engines;
#[path = "scm/explorer.rs"]
mod explorer;
#[path = "scm/files.rs"]
mod files;
#[path = "scm/forge_identities.rs"]
mod forge_identities;
#[path = "account/gate.rs"]
mod gate;
#[path = "account/governance.rs"]
mod governance;
mod harness;
mod ide;
#[path = "engines/instance_secrets.rs"]
mod instance_secrets;
#[path = "engines/interactions.rs"]
mod interactions;
#[path = "scm/issues.rs"]
mod issues;
#[path = "threads/library.rs"]
mod library;
#[path = "engines/mcp_apps.rs"]
mod mcp_apps;
#[path = "devices/media.rs"]
mod media;
#[path = "threads/memory.rs"]
mod memory;
#[path = "account/planner.rs"]
pub(crate) mod planner;
mod plugins;
#[path = "system/precompressed.rs"]
pub(crate) mod precompressed;
#[path = "devices/preview.rs"]
mod preview;
#[path = "account/profiles.rs"]
mod profiles;
#[path = "scm/projects.rs"]
mod projects;
#[path = "engines/providers/provider_behavior.rs"]
mod provider_behavior;
#[path = "engines/providers/provider_config.rs"]
mod provider_config;
#[path = "engines/providers/provider_connections.rs"]
mod provider_connections;
#[path = "engines/providers/provider_executable.rs"]
mod provider_executable;
#[path = "scm/pulls.rs"]
mod pulls;
#[path = "scm/raw_files.rs"]
mod raw_files;
#[path = "devices/renders.rs"]
mod renders;
#[path = "scm/repos.rs"]
mod repos;
#[path = "engines/runs.rs"]
mod runs;
#[path = "account/secrets.rs"]
mod secrets;
#[path = "scm/sem.rs"]
mod sem;
#[path = "system/settings.rs"]
mod settings;
#[path = "system/shell.rs"]
mod shell;
#[path = "engines/skills.rs"]
mod skills;
#[path = "scm/source_control.rs"]
mod source_control;
#[path = "threads/stream.rs"]
mod stream;
#[path = "threads/stream_mux.rs"]
pub mod stream_mux;
#[path = "system/terminal.rs"]
mod terminal;
#[path = "threads/text_generators.rs"]
mod text_generators;
#[path = "threads/threads.rs"]
mod threads;
mod tools;
#[path = "system/ui.rs"]
pub(crate) mod ui;
#[path = "system/updates.rs"]
mod updates;
#[path = "engines/usage.rs"]
pub mod usage;
mod vault;
#[path = "scm/workspace.rs"]
mod workspace;

#[cfg(test)]
#[path = "account/account_approval_tests.rs"]
mod account_approval_tests;
#[cfg(test)]
#[path = "account/account_canary_tests.rs"]
mod account_canary_tests;
#[cfg(test)]
#[path = "account/account_logging_tests.rs"]
mod account_logging_tests;
#[cfg(test)]
#[path = "account/account_tests.rs"]
mod account_tests;
#[cfg(test)]
#[path = "engines/codex/auth_tests.rs"]
mod codex_auth_tests;
#[cfg(test)]
#[path = "crew_ops/crew_add_check_tests.rs"]
mod crew_add_check_tests;
#[cfg(test)]
#[path = "crew_intel/crew_areas_tests.rs"]
mod crew_areas_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_background_tests.rs"]
mod crew_background_tests;
#[cfg(test)]
#[path = "crew_intel/crew_backtest_tests.rs"]
mod crew_backtest_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_board_tests.rs"]
mod crew_board_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_cancel_tests.rs"]
mod crew_cancel_tests;
#[cfg(test)]
#[path = "crew_intel/crew_capacity_tests.rs"]
mod crew_capacity_tests;
#[cfg(test)]
#[path = "crew_ops/crew_channel_tests.rs"]
mod crew_channel_tests;
#[cfg(test)]
#[path = "crew_tasks/fixture.rs"]
mod crew_check_fixture;
#[cfg(test)]
#[path = "crew_ops/chief_comms/tests.rs"]
mod crew_chief_comms_tests;
#[cfg(test)]
#[path = "crew/crew_classes_tests.rs"]
mod crew_classes_tests;
#[cfg(test)]
#[path = "crew/crew_dashboard_tests.rs"]
mod crew_dashboard_tests;
#[cfg(test)]
#[path = "crew_ops/crew_decisions_tests.rs"]
mod crew_decisions_tests;
#[cfg(test)]
#[path = "crew_ops/crew_deliverables_tests.rs"]
mod crew_deliverables_tests;
#[cfg(test)]
#[path = "crew_ops/direct_attachments/tests.rs"]
mod crew_direct_attachments_tests;
#[cfg(test)]
#[path = "crew_ops/crew_direct_messages_tests.rs"]
mod crew_direct_messages_tests;
#[cfg(test)]
#[path = "crew_ops/crew_escapes_tests.rs"]
mod crew_escapes_tests;
#[cfg(test)]
#[path = "crew_ops/crew_forge_resolve_tests.rs"]
mod crew_forge_resolve_tests;
#[cfg(test)]
#[path = "crew/crew_guard_tests.rs"]
mod crew_guard_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_held_tests.rs"]
mod crew_held_tests;
#[cfg(test)]
#[path = "crew_ops/immunity/tests.rs"]
mod crew_immunity_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_job_log_tests.rs"]
mod crew_job_log_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_lead_tests.rs"]
mod crew_lead_tests;
#[cfg(test)]
#[path = "crew_intel/crew_lessons_tests.rs"]
mod crew_lessons_tests;
#[cfg(test)]
#[path = "crew/crew_manual_tests.rs"]
mod crew_manual_tests;
#[cfg(test)]
#[path = "crew_intel/crew_map_tests.rs"]
mod crew_map_tests;
#[cfg(test)]
#[path = "crew/crew_needs_you_tests.rs"]
mod crew_needs_you_tests;
#[cfg(test)]
#[path = "crew/crew_notify_tests.rs"]
mod crew_notify_tests;
#[cfg(test)]
#[path = "crew_intel/crew_oracle_tests.rs"]
mod crew_oracle_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_prove_head_tests.rs"]
mod crew_prove_head_tests;
#[cfg(all(test, unix))]
#[path = "crew_tasks/crew_rerun_tests.rs"]
mod crew_rerun_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_retry_tests.rs"]
mod crew_retry_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_review_add_lane_tests.rs"]
mod crew_review_add_lane_tests;
#[cfg(test)]
#[path = "crew_intel/crew_rule_proposals_tests.rs"]
mod crew_rule_proposals_tests;
#[cfg(test)]
#[path = "crew_ops/selection/global_tests.rs"]
mod crew_selection_global_tests;
#[cfg(test)]
#[path = "crew_ops/selection/tests.rs"]
mod crew_selection_tests;
#[cfg(test)]
#[path = "crew/crew_self_stop_tests.rs"]
mod crew_self_stop_tests;
#[cfg(test)]
#[path = "crew_ops/crew_skill_proposals_tests.rs"]
mod crew_skill_proposals_tests;
#[cfg(test)]
#[path = "crew/crew_start_from_brief_tests.rs"]
mod crew_start_from_brief_tests;
#[cfg(test)]
#[path = "crew_tasks/crew_tasks_tests.rs"]
mod crew_tasks_tests;
#[cfg(test)]
#[path = "crew/crew_tests.rs"]
mod crew_tests;
#[cfg(test)]
#[path = "crew_ops/crew_time_machine/crew_time_machine_tests.rs"]
mod crew_time_machine_tests;
#[cfg(test)]
#[path = "crew_ops/tool_groups/tests.rs"]
mod crew_tool_groups_tests;
#[cfg(test)]
#[path = "crew/crew_worker_provider_tests.rs"]
mod crew_worker_provider_tests;
#[cfg(test)]
#[path = "crew_ops/workflows/changes_tests.rs"]
mod crew_workflow_changes_tests;
#[cfg(test)]
#[path = "crew_ops/workflows/tests.rs"]
mod crew_workflows_tests;
#[cfg(test)]
#[path = "engines/engine_credentials_tests.rs"]
mod engine_credentials_tests;
#[cfg(test)]
#[path = "engines/engine_host_tests.rs"]
mod engine_host_tests;
#[cfg(test)]
mod fixture;
#[cfg(test)]
#[path = "scm/forge_identities_tests.rs"]
mod forge_identities_tests;
#[cfg(test)]
#[path = "account/gate_tests.rs"]
mod gate_tests;
#[cfg(test)]
#[path = "account/governance_tests.rs"]
mod governance_tests;
#[cfg(test)]
mod json_refusal_tests;
#[cfg(test)]
#[path = "threads/library_tests.rs"]
mod library_tests;
#[cfg(test)]
#[path = "system/never_asks_tests.rs"]
mod never_asks_tests;
#[cfg(test)]
#[path = "devices/photo_conversion_tests.rs"]
mod photo_conversion_tests;
#[cfg(test)]
#[path = "account/profiles_tests.rs"]
mod profiles_tests;
#[cfg(test)]
#[path = "scm/projects_tests.rs"]
mod projects_tests;
#[cfg(test)]
#[path = "account/secrets_tests.rs"]
mod secrets_tests;
#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
#[path = "system/storage_hygiene_tests.rs"]
mod storage_hygiene_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "threads/transcripts_tests.rs"]
mod transcripts_tests;
#[cfg(test)]
#[path = "engines/usage_cursor_tests.rs"]
mod usage_cursor_tests;
#[cfg(test)]
#[path = "vault/tests.rs"]
mod vault_tests;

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
        .merge(planner::routes())
        .merge(crew::routes(state.clone()))
        .merge(devices::routes())
        .merge(agent_device::person_routes())
        .merge(media::routes())
        .merge(settings::routes(state.clone()))
        .merge(secrets::routes(state.clone()))
        .merge(vault::routes(state.clone()))
        .merge(engine_credentials::routes(state.clone()))
        .merge(instance_secrets::routes(state.clone()))
        .merge(provider_config::routes(state.clone()))
        .merge(provider_behavior::routes(state.clone()))
        .merge(provider_connections::routes(state.clone()))
        .merge(provider_executable::routes(state.clone()))
        .merge(harness::routes(state.clone()))
        .merge(cursor_auth::routes(state.clone()))
        .merge(projects::routes())
        .merge(threads::routes())
        .merge(workspace::routes())
        .merge(shell::routes())
        .merge(ide::routes())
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
        .merge(checkout::routes())
        .merge(explorer::routes())
        .merge(files::routes())
        .merge(raw_files::routes())
        .merge(mcp_apps::routes())
        .merge(renders::routes())
        .merge(source_control::routes())
        .merge(sem::routes())
        .merge(pulls::routes())
        .merge(forge_identities::routes())
        .merge(usage::routes(state.clone()))
        .merge(claude_auth::routes(state.clone()))
        .merge(acp_registry::routes(state.clone()))
        .merge(engines::routes(state.clone()))
        .merge(antigravity::routes(state.clone()))
        .merge(codex_auth::routes(state.clone()))
        .merge(automations::routes())
        .merge(blocks::routes())
        .merge(preview::routes())
        .merge(runs::routes(state.clone()))
        .merge(interactions::routes())
        .merge(skills::routes())
        .merge(tools::routes())
        .merge(gate::routes())
        .merge(governance::routes())
        .merge(plugins::routes())
        .merge(stream::routes())
        .merge(stream_mux::routes())
        .merge(terminal::routes())
        .merge(text_generators::routes())
        .route_layer(from_fn_with_state(state.clone(), note_activity))
        .route_layer(from_fn_with_state(access.clone(), classes::require_person))
        .route_layer(from_fn_with_state(access.clone(), access::require_auth));
    Router::new()
        .merge(protected)
        .merge(planner::progress_route(state.clone()))
        .merge(auth::routes())
        .merge(automations::public_routes())
        .merge(agent_mcp::routes())
        .merge(agent_device::agent_routes())
        .fallback(ui::serve)
        .layer(axum::middleware::from_fn(
            crate::http::compression::compress_json,
        ))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(from_fn_with_state(access, access::guard_origin))
        .with_state(state)
}
