//! Engines: the providers, their models, tools, limits and updates, custom engines, the ACP registry and native sessions.

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{delete, get, post};
use orbyn_contracts::{AcpNativeSessionsQuery, DeleteAcpNativeSession, ImportAcpNativeSession};
use orbyn_contracts::{
    CustomEngine, EngineFeedbackRequest, EngineHostControl, EngineHostStatus, InstallAcpAgent,
    ModelFavoritesRequest,
};
use orbyn_core::agents::driver::host::{ControlError, Refusal};
use orbyn_core::agents::engines::host_status::HostControlFailure;
use orbyn_core::{Core, CoreError};
use serde::{Deserialize, Serialize};

use crate::http::{ApiFailure, ApiJson, ApiResult, AppState, LOCAL_USER, to_the_end};

pub fn routes(state: AppState) -> Router<AppState> {
    // An engine's one-time notice is a project's setting at this computer; its acknowledgement is the person's.
    let notice = Router::new()
        .route(
            "/api/projects/{project_id}/engines/{engine}/notice/acknowledge",
            post(acknowledge_engine_notice),
        )
        .route_layer(from_fn_with_state(
            state,
            super::engine_credentials::local_only,
        ));
    Router::new()
        .merge(notice)
        .route(
            "/api/projects/{project_id}/engines/{engine}/notice",
            get(engine_notice),
        )
        .route("/api/threads/{id}/tools", get(thread_tools))
        .route("/api/engines/{id}/tools", get(engine_tools))
        .route("/api/engines/{id}/models", get(engine_models))
        .route(
            "/api/engines/{id}/models/favorites",
            get(engine_model_favorites).put(set_engine_model_favorites),
        )
        .route("/api/engines/capabilities", get(engine_capabilities))
        .route("/api/engines/{id}/readiness", get(engine_readiness))
        .route("/api/engines/{id}/feedback", post(engine_feedback))
        .route(
            "/api/engines/{id}/native-sessions/capabilities",
            get(native_session_capabilities),
        )
        .route(
            "/api/engines/{id}/native-sessions/count",
            get(native_session_count),
        )
        .route(
            "/api/engines/{id}/native-sessions",
            get(list_native_sessions),
        )
        .route(
            "/api/engines/{id}/native-sessions/import",
            post(import_native_session),
        )
        .route(
            "/api/engines/{id}/native-sessions/delete",
            post(delete_native_session),
        )
        .route("/api/history/sessions", get(history_sessions))
        .route("/api/triage/playbook", get(triage_playbook))
        .route("/api/history/import", post(import_history_session))
        .route("/api/engines", get(list_engines))
        .route("/api/engine-host", get(engine_host))
        .route("/api/engine-host/{family}/stop", post(stop_engine_host))
        .route(
            "/api/engine-host/{family}/restart",
            post(restart_engine_host),
        )
        .route("/api/providers", get(list_providers))
        .route("/api/engines/refresh", post(refresh_engines))
        .route("/api/engines/probe-binary", post(probe_engine_binary))
        .route("/api/engines/custom", post(add_custom_engine))
        .route("/api/engines/custom/{id}", delete(delete_custom_engine))
        .route("/api/engines/update-all", post(update_all_engines))
        .route("/api/engines/{id}/update", post(update_engine))
        .route("/api/engines/{id}/install", post(install_engine))
        .route("/api/engines/{id}/installs", get(engine_installs))
        .route(
            "/api/engines/{id}/install-recommended",
            post(install_recommended_engine),
        )
        .route("/api/acp/registry", get(search_acp_registry))
        .route(
            "/api/acp/registry/{id}",
            post(install_acp_agent).delete(remove_acp_agent),
        )
}

/// Whether the project has acknowledged the engine's one-time notice. 404 for an engine that has none.
async fn engine_notice(
    State(state): State<AppState>,
    Path((project_id, engine)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.engines.notice(&project_id, &engine)?))
}

/// The person's one click. Writes one audit row the first time; acknowledging again changes nothing.
async fn acknowledge_engine_notice(
    State(state): State<AppState>,
    Path((project_id, engine)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.engines.acknowledge_notice(
        &project_id,
        &engine,
        LOCAL_USER,
    )?))
}

/// `?refresh=1` or `?refresh=true` forces a fresh probe instead of using the cached value.
fn refresh_of(query: &HashMap<String, String>) -> bool {
    matches!(query.get("refresh").map(String::as_str), Some("1" | "true"))
}

/// What the thread's engine has available: servers, connectors, plugins and tools.
async fn thread_tools(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.thread_tools(&id, refresh_of(&query)).await?,
    ))
}

/// The same for Settings: an engine, without a thread.
async fn engine_tools(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.engine_tools(&id, refresh_of(&query)).await?,
    ))
}
async fn engine_models(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let refresh = query.get("refresh").is_some_and(|value| value == "true");
    let include = query.get("include_hidden").is_some_and(|v| v == "true");
    Ok(Json(state.core.all_models(&id, refresh, include).await?))
}

/// One account's saved favourite model IDs; empty means none saved. This read does not ask the
/// provider for its model list.
async fn engine_model_favorites(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.engine_model_favorites(&id)?))
}

/// Replaces one account's ordered favourite model IDs; an empty list clears them. Favourites
/// grant nothing and change no model, default or provider file.
async fn set_engine_model_favorites(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<ModelFavoritesRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .set_engine_model_favorites(&id, &request.favorites)?,
    ))
}

/// The engine capability matrix: what each engine truthfully supports for model,
/// reasoning and billing. A read; it starts no process and sends no prompt.
async fn engine_capabilities(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.engine_capabilities().await?))
}

/// One shared readiness record for an engine, the same answer Crew setup and every picker
/// read. `refresh=true` asks for a fresh probe; one probe runs per engine.
async fn engine_readiness(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let refresh = query.get("refresh").is_some_and(|value| value == "true");
    Ok(Json(state.core.engine_readiness(&id, refresh).await?))
}

async fn engine_feedback(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<EngineFeedbackRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.engines.feedback(&id, &body).await?))
}

async fn native_session_capabilities(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.native_session_capabilities(&id).await?))
}

async fn native_session_count(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.native_session_count(&id)?))
}

async fn probe_engine_binary(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<orbyn_contracts::ProbeBinary>,
) -> ApiResult<impl IntoResponse> {
    // The check runs the program, so only the computer the app runs on may ask for it.
    if state.remote {
        return Err(
            CoreError::Invalid("Check this from the computer the app runs on.".into()).into(),
        );
    }
    Ok(Json(
        orbyn_core::agents::engines::probe::probe_binary(&body.path).await,
    ))
}

async fn list_native_sessions(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<AcpNativeSessionsQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.list_native_sessions(&id, &query).await?))
}

async fn import_native_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ImportAcpNativeSession>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.import_native_session(&id, &body).await?))
}

async fn triage_playbook() -> Json<orbyn_contracts::TriagePlaybook> {
    let channel = match orbyn_core::settings::environment::release_channel() {
        orbyn_contracts::ReleaseChannel::Stable => "stable",
        orbyn_contracts::ReleaseChannel::Nightly => "nightly",
        orbyn_contracts::ReleaseChannel::Dev => "dev",
    };
    Json(orbyn_core::agents::triage::service_playbook(
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        channel,
    ))
}

/// Reads the engines' history folders off the async runtime.
async fn history_sessions(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let scan = tokio::task::spawn_blocking(move || core.scan_history())
        .await
        .map_err(|error| CoreError::Internal(format!("The history scan stopped: {error}.")))??;
    Ok(Json(scan))
}

async fn import_history_session(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<orbyn_contracts::ImportHistorySession>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let imported = tokio::task::spawn_blocking(move || core.import_history(&body))
        .await
        .map_err(|error| CoreError::Internal(format!("The import stopped: {error}.")))??;
    Ok(Json(imported))
}

async fn delete_native_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DeleteAcpNativeSession>,
) -> ApiResult<impl IntoResponse> {
    state.core.delete_native_session(&id, &body).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct EngineStatusWire {
    #[serde(flatten)]
    status: orbyn_contracts::EngineStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    install_command: Option<String>,
}

impl From<orbyn_contracts::EngineStatus> for EngineStatusWire {
    fn from(status: orbyn_contracts::EngineStatus) -> Self {
        let install_command = (!status.installed && status.instance_of.is_none())
            .then(|| orbyn_core::agents::engines::install::install_command(&status.id))
            .flatten();
        Self {
            status,
            install_command,
        }
    }
}

#[derive(Serialize)]
struct ProviderEntryWire {
    #[serde(flatten)]
    entry: orbyn_contracts::ProviderEntry,
    #[serde(skip_serializing_if = "Option::is_none")]
    install_command: Option<String>,
}

impl From<orbyn_contracts::ProviderEntry> for ProviderEntryWire {
    fn from(entry: orbyn_contracts::ProviderEntry) -> Self {
        let install_command = (!entry.registered
            || entry
                .labels
                .contains(&orbyn_contracts::ProviderLabel::NotFound)
            || entry
                .labels
                .contains(&orbyn_contracts::ProviderLabel::CantStart))
        .then(|| orbyn_core::agents::engines::install::install_command(&entry.id))
        .flatten();
        Self {
            entry,
            install_command,
        }
    }
}

#[derive(Serialize)]
struct ProviderListWire {
    providers: Vec<ProviderEntryWire>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    install_commands: std::collections::BTreeMap<String, String>,
}

impl From<orbyn_contracts::ProviderList> for ProviderListWire {
    fn from(list: orbyn_contracts::ProviderList) -> Self {
        let mut install_commands = std::collections::BTreeMap::new();
        for &id in orbyn_core::agents::engines::install::INSTALLABLE_IDS {
            let installed = list.providers.iter().any(|entry| {
                entry.id == id
                    && entry.registered
                    && !entry
                        .labels
                        .contains(&orbyn_contracts::ProviderLabel::NotFound)
                    && !entry
                        .labels
                        .contains(&orbyn_contracts::ProviderLabel::CantStart)
            });
            if !installed
                && let Some(command) = orbyn_core::agents::engines::install::install_command(id)
            {
                install_commands.insert(id.to_owned(), command);
            }
        }
        Self {
            providers: list
                .providers
                .into_iter()
                .map(ProviderEntryWire::from)
                .collect(),
            install_commands,
        }
    }
}

#[derive(Serialize)]
struct EngineInstallsWire {
    #[serde(flatten)]
    installs: orbyn_contracts::EngineInstalls,
    #[serde(skip_serializing_if = "Option::is_none")]
    install_command: Option<String>,
}

async fn list_engines(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let statuses: Vec<EngineStatusWire> = state
        .core
        .engines
        .statuses(false)
        .await?
        .into_iter()
        .map(EngineStatusWire::from)
        .collect();
    Ok(Json(statuses))
}

/// Each family's engine host: state, version, restarts and the last crash. A plain read.
async fn engine_host(State(state): State<AppState>) -> impl IntoResponse {
    let statuses = state.core.engines.host_status().await;
    Json(
        statuses
            .into_iter()
            .map(|status| redacted(&state.core, status))
            .collect::<Vec<_>>(),
    )
}

/// Every host-derived string of a status, through the same redaction the engine key routes use, so a key
/// the host printed into its last words or a message never leaves.
pub(super) fn redacted(core: &Core, mut status: EngineHostStatus) -> EngineHostStatus {
    use super::engine_credentials::redact_message;
    status.detail = status.detail.map(|text| redact_message(core, &text));
    if let Some(crash) = status.last_crash.as_mut() {
        crash.message = redact_message(core, &crash.message);
        crash.stderr_tail = redact_message(core, &crash.stderr_tail);
    }
    if let Some(sdk) = status.sdk.as_mut() {
        sdk.name = redact_message(core, &sdk.name);
        sdk.version = redact_message(core, &sdk.version);
    }
    if let Some(capabilities) = status.capabilities.as_mut() {
        for word in capabilities {
            *word = redact_message(core, word);
        }
    }
    status
}

/// A refusal in fixed words: nothing the host said is in it.
pub(super) fn host_refusal(failure: HostControlFailure) -> ApiFailure {
    match failure {
        HostControlFailure::Control(ControlError::UnknownFamily) => ApiFailure::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "No engine host is named that.",
        ),
        HostControlFailure::Control(ControlError::Refused(Refusal::NotUsed)) => ApiFailure::new(
            StatusCode::CONFLICT,
            "not_used",
            "This engine does not use the engine host.",
        ),
        HostControlFailure::Control(ControlError::Refused(Refusal::VersionMismatch)) => {
            ApiFailure::new(
                StatusCode::CONFLICT,
                "version_mismatch",
                "The engine host does not match this app version. Update Orbyn.",
            )
        }
        HostControlFailure::Control(ControlError::Refused(Refusal::BackgroundOpen(open))) => {
            ApiFailure::new(
                StatusCode::CONFLICT,
                "background_open",
                &format!(
                    "{open} background task{} still running. Stopping the host ends {}.",
                    if open == 1 { " is" } else { "s are" },
                    if open == 1 { "it" } else { "them" },
                ),
            )
        }
        HostControlFailure::Audit(error) => error.into(),
    }
}

/// The person stops a family's engine host. Open runs on it end as cancelled. A host with a background
/// task open is left running unless the body says `stop_background`.
async fn stop_engine_host(
    State(state): State<AppState>,
    Path(family): Path<String>,
    ApiJson(control): ApiJson<EngineHostControl>,
) -> ApiResult<impl IntoResponse> {
    let status = state
        .core
        .engines
        .host_control(&family, false, control.stop_background, LOCAL_USER)
        .await
        .map_err(host_refusal)?;
    Ok(Json(redacted(&state.core, status)))
}

/// The person restarts a family's engine host: the same stop, then a fresh start, with every crash and
/// backoff forgotten (a `cant_start` family is tried again).
async fn restart_engine_host(
    State(state): State<AppState>,
    Path(family): Path<String>,
    ApiJson(control): ApiJson<EngineHostControl>,
) -> ApiResult<impl IntoResponse> {
    let status = state
        .core
        .engines
        .host_control(&family, true, control.stop_background, LOCAL_USER)
        .await
        .map_err(host_refusal)?;
    Ok(Json(redacted(&state.core, status)))
}

/// The grouped Providers list, with the labels the crew router's filters give the same engines.
async fn list_providers(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let list = state.core.engines.provider_list().await?;
    let mut install_commands = std::collections::BTreeMap::new();
    for &id in orbyn_core::agents::engines::install::INSTALLABLE_IDS {
        if let Some(command) = state.core.engines.install_command(id).await {
            install_commands.insert(id.to_owned(), command);
        }
    }
    Ok(Json(ProviderListWire {
        providers: list
            .providers
            .into_iter()
            .map(ProviderEntryWire::from)
            .collect(),
        install_commands,
    }))
}

async fn refresh_engines(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let statuses: Vec<EngineStatusWire> = state
        .core
        .engines
        .statuses(true)
        .await?
        .into_iter()
        .map(EngineStatusWire::from)
        .collect();
    Ok(Json(statuses))
}

/// Updates every engine with a newer version, through the installer that owns each.
async fn update_all_engines(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let engines = state.core.engines.clone();
    Ok(Json(
        to_the_end(async move { engines.update_all(LOCAL_USER).await }).await?,
    ))
}

async fn update_engine(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let engines = state.core.engines.clone();
    let status = to_the_end(async move { engines.update(&id, LOCAL_USER).await }).await?;
    Ok(Json(EngineStatusWire::from(status)))
}

/// Installs a missing engine using its official non-interactive installer.
async fn install_engine(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let status = to_the_end(async move { core.install_engine(&id, LOCAL_USER).await }).await?;
    Ok(Json(EngineStatusWire::from(status)))
}

/// What installs, updates and removals of one engine did, and the vendor's install page
/// while it is not installed.
async fn engine_installs(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let installs = state.core.engines.installs(&id).await?;
    let install_command = state.core.engines.install_command(&id).await;
    Ok(Json(EngineInstallsWire {
        installs,
        install_command,
    }))
}

/// Installs the version the signed manifest recommends, through the installer
/// that owns the binary.
async fn install_recommended_engine(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let engines = state.core.engines.clone();
    let status =
        to_the_end(async move { engines.install_recommended(&id, LOCAL_USER).await }).await?;
    Ok(Json(EngineStatusWire::from(status)))
}

async fn add_custom_engine(
    State(state): State<AppState>,
    ApiJson(mut engine): ApiJson<CustomEngine>,
) -> ApiResult<impl IntoResponse> {
    orbyn_core::agents::engines::known::prepare_custom_engine(&mut engine)?;
    state.core.save_custom_engine(&engine, LOCAL_USER)?;
    state.core.engines.invalidate().await;
    Ok((
        StatusCode::CREATED,
        Json(EngineStatusWire::from(
            state.core.engines.status(&engine.id).await?,
        )),
    ))
}

#[derive(Deserialize)]
struct RegistryQuery {
    #[serde(default)]
    q: String,
}

async fn search_acp_registry(
    State(state): State<AppState>,
    Query(query): Query<RegistryQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.search_acp_registry(&query.q).await?))
}

async fn install_acp_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<InstallAcpAgent>,
) -> ApiResult<impl IntoResponse> {
    let engine = state
        .core
        .install_acp_agent(&id, body.distribution.as_deref(), LOCAL_USER)
        .await?;
    Ok((StatusCode::CREATED, Json(engine)))
}

async fn remove_acp_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.core.remove_acp_agent(&id, LOCAL_USER).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_custom_engine(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.core.remove_custom_engine(&id, LOCAL_USER).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{
        EngineCapabilities, EngineInstalls, EngineStatus, EngineTier, PermissionMode,
        ProviderEntry, ProviderGroup, ProviderLabel, ProviderList,
    };

    #[test]
    fn provider_entry_wire_serializes_install_command_only_when_not_found_and_stays_compatible() {
        let list = ProviderList {
            providers: vec![
                ProviderEntry {
                    id: "claude".into(),
                    name: "Claude Code".into(),
                    group: ProviderGroup::NotFound,
                    labels: vec![ProviderLabel::NotFound],
                    note: None,
                    registered: true,
                    openable: true,
                },
                ProviderEntry {
                    id: "codex".into(),
                    name: "Codex".into(),
                    group: ProviderGroup::InUse,
                    labels: Vec::new(),
                    note: None,
                    registered: true,
                    openable: true,
                },
            ],
        };
        let wire = ProviderListWire::from(list.clone());
        let json = serde_json::to_value(&wire).unwrap();
        assert_eq!(
            json["providers"][0]["install_command"].as_str(),
            orbyn_core::agents::engines::install::install_command("claude").as_deref()
        );
        assert!(json["providers"][1].get("install_command").is_none());

        let roundtrip: ProviderList = serde_json::from_value(json).unwrap();
        assert_eq!(roundtrip, list);
    }

    #[test]
    fn provider_list_wire_populates_install_commands_for_missing_and_cant_start_entries() {
        let list = ProviderList {
            providers: vec![
                ProviderEntry {
                    id: "codex".into(),
                    name: "Codex".into(),
                    group: ProviderGroup::InUse,
                    labels: Vec::new(),
                    note: None,
                    registered: true,
                    openable: true,
                },
                ProviderEntry {
                    id: "antigravity".into(),
                    name: "Antigravity".into(),
                    group: ProviderGroup::CantStart,
                    labels: vec![ProviderLabel::CantStart],
                    note: None,
                    registered: false,
                    openable: false,
                },
                ProviderEntry {
                    id: "kiro".into(),
                    name: "Kiro".into(),
                    group: ProviderGroup::CantStart,
                    labels: vec![ProviderLabel::CantStart],
                    note: None,
                    registered: true,
                    openable: false,
                },
                ProviderEntry {
                    id: "opencode".into(),
                    name: "OpenCode".into(),
                    group: ProviderGroup::More,
                    labels: Vec::new(),
                    note: None,
                    registered: false,
                    openable: true,
                },
            ],
        };
        let wire = ProviderListWire::from(list);
        let json = serde_json::to_value(&wire).unwrap();

        assert!(json["providers"][0].get("install_command").is_none());
        assert_eq!(
            json["providers"][1]["install_command"].as_str(),
            orbyn_core::agents::engines::install::install_command("antigravity").as_deref()
        );
        assert_eq!(
            json["providers"][2]["install_command"].as_str(),
            orbyn_core::agents::engines::install::install_command("kiro").as_deref()
        );
        assert_eq!(
            json["providers"][3]["install_command"].as_str(),
            orbyn_core::agents::engines::install::install_command("opencode").as_deref()
        );

        assert!(json["install_commands"].get("codex").is_none());
        for id in ["antigravity", "kiro", "pi", "fx", "opencode"] {
            assert_eq!(
                json["install_commands"].get(id).and_then(|v| v.as_str()),
                orbyn_core::agents::engines::install::install_command(id).as_deref(),
                "{id}: {json}"
            );
        }
    }

    #[test]
    fn engine_status_and_installs_wire_stay_backward_compatible() {
        let status: EngineStatus = serde_json::from_value(serde_json::json!({
            "id": "claude",
            "name": "Claude Code",
            "tier": EngineTier::Native,
            "capabilities": EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: false,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: vec![PermissionMode::Supervised],
                ..Default::default()
            },
            "installed": false,
            "path": null,
            "version": null,
            "auth": "unknown",
            "installer": "unknown",
            "latest": null,
            "support": "unknown",
            "update_command": null,
            "manual_hint": null,
            "sign_in_command": null,
            "updating": false,
            "problem": null
        }))
        .unwrap();
        let wire = EngineStatusWire::from(status.clone());
        let status_json = serde_json::to_value(&wire).unwrap();
        assert_eq!(
            status_json["install_command"].as_str(),
            orbyn_core::agents::engines::install::install_command("claude").as_deref()
        );
        let parsed_status: EngineStatus = serde_json::from_value(status_json).unwrap();
        assert_eq!(parsed_status, status);

        let installs = EngineInstalls {
            engine: "opencode".into(),
            vendor_page: orbyn_core::agents::engines::vendor_pages::vendor_page("opencode"),
            outcomes: Vec::new(),
        };
        let installs_wire = EngineInstallsWire {
            installs: installs.clone(),
            install_command: orbyn_core::agents::engines::install::install_command("opencode"),
        };
        let installs_json = serde_json::to_value(&installs_wire).unwrap();
        assert_eq!(
            installs_json["install_command"].as_str(),
            orbyn_core::agents::engines::install::install_command("opencode").as_deref()
        );
        let parsed_installs: EngineInstalls = serde_json::from_value(installs_json).unwrap();
        assert_eq!(parsed_installs, installs);
    }
}
