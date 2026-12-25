//! Live Talker tool catalog, Chief of Staff async delegation (`delegate_task`, `task_status`,
//! `stop_task`), and strictly opt-in Computer Use tool gating (`computer_act`, `computer_draw`).

use std::sync::Arc;

use orbyn_contracts::{
    ApprovalState, ComputerMode, ComputerUseConfig, LiveTalkerProvider as ContractLiveProvider,
    LiveTurnDetectionMode as ContractLiveTurnDetectionMode,
    LiveTurnEagerness as ContractLiveTurnEagerness, Run, VoiceConfig,
};
use orbyn_voice::live::{
    LiveTalkerConfig, LiveTalkerProvider as VoiceLiveProvider, LiveToolSpec,
    LiveTurnDetectionMode as VoiceLiveTurnDetectionMode,
    LiveTurnEagerness as VoiceLiveTurnEagerness,
};
use orbyn_voice::{FinalTranscript, VoiceEngineKind as PipelineEngineKind};
use serde_json::{Map, Value, json};

use crate::app::Core;
use crate::tools::mcp::computer::computer_tool_specs;
use crate::util::new_id;

use super::catalog::{normalize_language_to_locale, resolve_provider_voice};
use super::live_computer::{execute_computer_act, execute_computer_draw};
use super::types::LiveTalkerStartRequest;

/// Canonical MCP Computer Use action tools whose parameters are unified into Voice `computer_act`.
const MCP_COMPUTER_ACT_SOURCE_TOOLS: &[&str] = &[
    "computer_pointer",
    "computer_key",
    "computer_type",
    "computer_paste",
    "computer_ax_action",
    "computer_launch",
    "computer_desktop",
    "computer_browser_navigate",
    "computer_browser_click",
];

fn controlled_mcp_computer_specs() -> Vec<Value> {
    computer_tool_specs(&ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::Controlled,
        pointer_pause: true,
        double_esc_abort: true,
    })
}

fn computer_draw_parameters_from_mcp(mcp_specs: &[Value]) -> Value {
    mcp_specs
        .iter()
        .find(|s| s["name"] == "computer_draw")
        .and_then(|s| s.get("inputSchema").cloned())
        .unwrap_or_else(|| json!({ "type": "object", "properties": {}, "required": ["kind"] }))
}

fn computer_act_parameters_from_mcp(mcp_specs: &[Value]) -> Value {
    let mut properties = Map::new();
    for tool_name in MCP_COMPUTER_ACT_SOURCE_TOOLS {
        let props = mcp_specs
            .iter()
            .find(|s| s.get("name").and_then(Value::as_str) == Some(*tool_name))
            .and_then(|s| s["inputSchema"]["properties"].as_object());
        for (k, v) in props.into_iter().flatten() {
            properties.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    properties.insert("command".into(), json!({ "type": "string", "description": "Instant local command line (e.g. 'scroll down', 'click @\"Submit\"')." }));
    properties.insert("commands".into(), json!({ "type": "array", "items": { "type": "string" }, "description": "Ordered instant local command lines to execute sequentially." }));
    // Keep `action` and `kind` open to all structured verbs beyond a single sub-tool enum.
    properties.insert("action".into(), json!({ "type": "string", "description": "Structured action verb ('click', 'double_click', 'right_click', 'hover', 'drag', 'scroll', 'move', 'type_text', 'press_key', 'paste', 'launch', 'ax_action', or 'desktop.*'/'overlay.*'/'browser.*')." }));
    properties.insert("kind".into(), json!({ "type": "string", "description": "Optional action kind for pointer or keyboard sub-actions." }));
    json!({ "type": "object", "properties": Value::Object(properties) })
}

/// Builds the Talker tool catalog.
///
/// Core delegation tools (`delegate_task`, `task_status`, `stop_task`) are always registered.
/// Computer Use tools (`computer_act`, `computer_draw`) are ONLY included when Computer Use
/// is also enabled, preserving strict Voice ↔ Computer Use decoupling.
pub fn build_talker_tools(computer_use_enabled: bool) -> Vec<LiveToolSpec> {
    let mut tools = vec![
        LiveToolSpec {
            name: "delegate_task".to_owned(),
            description: "Admit a Chief of Staff turn asynchronously without blocking live speech."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "Task or instruction for Chief of Staff." },
                    "thread_id": { "type": "string", "description": "Optional target conversation thread id." }
                },
                "required": ["prompt"]
            }),
            non_blocking: true,
        },
        LiveToolSpec {
            name: "task_status".to_owned(),
            description:
                "Read live run state, pending approvals, and latest summary for a thread or active runs."
                    .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "thread_id": { "type": "string", "description": "Optional thread id to inspect." }
                }
            }),
            non_blocking: false,
        },
        LiveToolSpec {
            name: "stop_task".to_owned(),
            description: "Immediately cancel active runs for a thread or all active runs.".to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "thread_id": { "type": "string", "description": "Optional thread id to cancel." }
                }
            }),
            non_blocking: false,
        },
    ];

    if computer_use_enabled {
        let mcp_specs = controlled_mcp_computer_specs();
        tools.push(LiveToolSpec {
            name: "computer_act".to_owned(),
            description: "Perform a policy-gated Computer Use desktop action (opt-in only)."
                .to_owned(),
            parameters: computer_act_parameters_from_mcp(&mcp_specs),
            non_blocking: true,
        });
        tools.push(LiveToolSpec {
            name: "computer_draw".to_owned(),
            description:
                "Render a non-intrusive guidance annotation on the Computer Use overlay (opt-in only)."
                    .to_owned(),
            parameters: computer_draw_parameters_from_mcp(&mcp_specs),
            non_blocking: true,
        });
    }

    tools
}

/// Builds a [`LiveTalkerConfig`] enforcing strict Computer Use decoupling for tools and screen frames.
pub fn build_live_config(
    voice_cfg: &VoiceConfig,
    req: &LiveTalkerStartRequest,
    computer_use_enabled: bool,
) -> LiveTalkerConfig {
    let contract_provider = req.provider.unwrap_or(voice_cfg.live_provider);
    let provider = to_voice_provider(contract_provider);
    let locale = req
        .locale
        .as_deref()
        .or(voice_cfg.locale.as_deref())
        .map(normalize_language_to_locale)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "en-US".to_owned());
    let voice_name = req
        .voice_name
        .as_deref()
        .or(voice_cfg.voice_name.as_deref())
        .and_then(|raw| resolve_provider_voice(raw, contract_provider));
    let tts_rate = req
        .tts_rate
        .or(voice_cfg.tts_rate)
        .map(orbyn_contracts::clamp_voice_tts_rate);
    let turn_end_silence_ms = Some(voice_cfg.effective_turn_end_silence_ms());
    let model = resolve_compatible_live_model(contract_provider, voice_cfg.effective_live_model());
    let turn_detection = to_voice_turn_detection(voice_cfg.effective_live_turn_detection());
    let turn_eagerness = to_voice_turn_eagerness(voice_cfg.effective_live_turn_eagerness());
    LiveTalkerConfig {
        provider,
        locale,
        model,
        voice_name,
        tts_rate,
        turn_end_silence_ms,
        turn_detection,
        turn_eagerness,
        tools: build_talker_tools(computer_use_enabled),
        enable_screen_frames: computer_use_enabled && req.enable_screen_frames.unwrap_or(false),
        ..LiveTalkerConfig::default()
    }
}

fn resolve_scoped_thread<'a>(
    default_thread_id: Option<&'a str>,
    arguments: &'a Value,
) -> std::result::Result<Option<&'a str>, Value> {
    let requested = arguments
        .get("thread_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty());
    match (default_thread_id, requested) {
        (Some(bound), Some(req)) if req != bound => Err(json!({
            "ok": false,
            "error": "Live Talker session is scoped to its active thread and cannot target another thread."
        })),
        (Some(bound), _) => Ok(Some(bound)),
        (None, req) => Ok(req),
    }
}

pub(super) async fn execute_talker_tool(
    core: &Arc<Core>,
    default_thread_id: Option<&str>,
    name: &str,
    arguments: &Value,
) -> Value {
    let target_thread = match resolve_scoped_thread(default_thread_id, arguments) {
        Ok(thread_id) => thread_id,
        Err(err_json) => return err_json,
    };

    match name {
        "delegate_task" => {
            let prompt = arguments
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            if prompt.is_empty() {
                return json!({ "ok": false, "error": "delegate_task requires a non-empty prompt." });
            }
            let Some(thread_id) = target_thread else {
                return json!({ "ok": false, "error": "No target thread_id is active for delegation." });
            };
            let transcript = FinalTranscript {
                session_id: format!("live-{}", new_id()),
                text: prompt.to_owned(),
                duration_ms: 0,
                engine: PipelineEngineKind::OsNative,
                locale: "en-US".to_owned(),
            };
            match core
                .route_voice_transcript(thread_id, &transcript, None)
                .await
            {
                Ok(Some(run)) => json!({
                    "ok": true,
                    "admitted": true,
                    "thread_id": run.thread_id,
                    "run_id": run.id,
                    "state": run.state,
                    "spoken_summary": "Started working on that in the background.",
                }),
                Ok(None) => json!({ "ok": false, "error": "Transcript was empty after routing." }),
                Err(err) => json!({ "ok": false, "error": err.to_string() }),
            }
        }
        "task_status" => build_task_status_json(core, target_thread),
        "stop_task" => {
            let Some(thread_id) = target_thread else {
                return json!({
                    "ok": false,
                    "error": "No thread is bound to this live session; refusing to cancel unrelated runs."
                });
            };
            let cancelled = cancel_active_runs(core, thread_id);
            let spoken = if cancelled.is_empty() {
                "No active tasks were running.".to_owned()
            } else if cancelled.len() == 1 {
                "Stopped the active task.".to_owned()
            } else {
                format!("Stopped {} active tasks.", cancelled.len())
            };
            json!({
                "ok": true,
                "cancelled_run_ids": cancelled,
                "count": cancelled.len(),
                "spoken_summary": spoken,
            })
        }
        "computer_act" => execute_computer_act(core, default_thread_id, arguments).await,
        "computer_draw" => execute_computer_draw(core, default_thread_id, arguments).await,
        _ => json!({ "ok": false, "error": format!("Unknown Live Talker tool '{name}'.") }),
    }
}

pub(super) fn cancel_active_runs(core: &Core, thread_id: &str) -> Vec<String> {
    let runs = core.store.active_runs().unwrap_or_default();
    let mut cancelled = Vec::new();
    for run in runs {
        if run.thread_id != thread_id {
            continue;
        }
        if core.runs.cancel(&run.id).is_ok() {
            cancelled.push(run.id);
        }
    }
    cancelled
}

fn build_task_status_json(core: &Core, thread_id: Option<&str>) -> Value {
    let Some(tid) = thread_id else {
        return json!({
            "ok": true,
            "active_count": 0,
            "active_runs": [],
            "pending_approvals": 0,
            "latest_run": Value::Null,
            "spoken_summary": "No thread is bound to this live session.",
        });
    };
    let active_runs: Vec<Run> = core
        .store
        .active_runs()
        .unwrap_or_default()
        .into_iter()
        .filter(|run| run.thread_id == tid)
        .collect();
    let pending_approvals = core
        .store
        .approvals_for_thread(tid)
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.state == ApprovalState::Pending)
        .count();
    let latest_run = (|| {
        let map = core.store.threads_latest_runs(&[tid.to_owned()]).ok()?;
        let run_id = map.get(tid)?;
        let run = core.store.run(run_id).ok()?;
        let reply = core
            .store
            .run_assistant_reply(tid, &run.id)
            .ok()
            .flatten()
            .map(|text| truncate_chars(&collapse_whitespace(&text), 120));
        Some(json!({
            "run_id": run.id,
            "thread_id": run.thread_id,
            "state": run.state,
            "latest_summary": reply,
        }))
    })();

    let spoken_summary = if !active_runs.is_empty() {
        if pending_approvals > 0 {
            format!(
                "{} task active, with {} pending approval.",
                active_runs.len(),
                pending_approvals
            )
        } else {
            format!("{} task currently running.", active_runs.len())
        }
    } else if pending_approvals > 0 {
        format!("{pending_approvals} approval waiting for your decision.")
    } else if let Some(ref latest) = latest_run {
        format!(
            "Latest task is {}.",
            latest["state"].as_str().unwrap_or("idle")
        )
    } else {
        "No active tasks right now.".to_owned()
    };

    let active_json: Vec<Value> = active_runs
        .iter()
        .map(|run| json!({ "run_id": run.id, "thread_id": run.thread_id, "state": run.state }))
        .collect();

    json!({
        "ok": true,
        "active_count": active_json.len(),
        "active_runs": active_json,
        "pending_approvals": pending_approvals,
        "latest_run": latest_run,
        "spoken_summary": spoken_summary,
    })
}

pub(super) fn to_voice_provider(provider: ContractLiveProvider) -> VoiceLiveProvider {
    match provider {
        ContractLiveProvider::LocalHybrid => VoiceLiveProvider::LocalHybrid,
        ContractLiveProvider::GeminiLive => VoiceLiveProvider::GeminiLive,
        ContractLiveProvider::OpenAiRealtime => VoiceLiveProvider::OpenAiRealtime,
    }
}

pub(super) fn from_voice_provider(provider: VoiceLiveProvider) -> ContractLiveProvider {
    match provider {
        VoiceLiveProvider::LocalHybrid => ContractLiveProvider::LocalHybrid,
        VoiceLiveProvider::GeminiLive => ContractLiveProvider::GeminiLive,
        VoiceLiveProvider::OpenAiRealtime => ContractLiveProvider::OpenAiRealtime,
    }
}

pub(super) fn to_voice_turn_detection(
    mode: ContractLiveTurnDetectionMode,
) -> VoiceLiveTurnDetectionMode {
    match mode {
        ContractLiveTurnDetectionMode::SemanticVad => VoiceLiveTurnDetectionMode::SemanticVad,
        ContractLiveTurnDetectionMode::ServerVad => VoiceLiveTurnDetectionMode::ServerVad,
    }
}

fn resolve_compatible_live_model(
    provider: ContractLiveProvider,
    raw: Option<&str>,
) -> Option<String> {
    let trimmed = raw.map(str::trim).filter(|v| !v.is_empty())?;
    let lower = trimmed.to_ascii_lowercase();
    match provider {
        ContractLiveProvider::GeminiLive => {
            if lower.starts_with("gpt-")
                || lower.starts_with("o1-")
                || lower.starts_with("o3-")
                || lower.starts_with("o4-")
            {
                return None;
            }
            orbyn_voice::live::validate_live_model_id(trimmed, true).ok()
        }
        ContractLiveProvider::OpenAiRealtime => {
            if lower.starts_with("gemini-") || lower.starts_with("models/gemini-") {
                return None;
            }
            orbyn_voice::live::validate_live_model_id(trimmed, false).ok()
        }
        ContractLiveProvider::LocalHybrid => {
            orbyn_voice::live::validate_live_model_id(trimmed, true).ok()
        }
    }
}

pub(super) fn to_voice_turn_eagerness(
    eagerness: ContractLiveTurnEagerness,
) -> VoiceLiveTurnEagerness {
    match eagerness {
        ContractLiveTurnEagerness::Low => VoiceLiveTurnEagerness::Low,
        ContractLiveTurnEagerness::Auto => VoiceLiveTurnEagerness::Auto,
        ContractLiveTurnEagerness::Medium => VoiceLiveTurnEagerness::Medium,
        ContractLiveTurnEagerness::High => VoiceLiveTurnEagerness::High,
    }
}

pub(super) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_computer_tools_sync_with_canonical_mcp_schemas_and_stay_omitted_when_off() {
        assert!(
            build_talker_tools(false)
                .iter()
                .all(|t| t.name != "computer_act" && t.name != "computer_draw")
        );

        let on_tools = build_talker_tools(true);
        let mcp_specs = controlled_mcp_computer_specs();
        let find_voice = |name: &str| on_tools.iter().find(|t| t.name == name).unwrap();
        let find_mcp = |name: &str| mcp_specs.iter().find(|s| s["name"] == name).unwrap();

        assert_eq!(
            find_voice("computer_draw").parameters,
            find_mcp("computer_draw")["inputSchema"]
        );

        let voice_props = find_voice("computer_act").parameters["properties"]
            .as_object()
            .unwrap();
        for key in ["command", "commands", "action"] {
            assert!(voice_props.contains_key(key), "missing `{key}`");
        }
        assert_eq!(voice_props["window_id"]["type"], "integer");
        assert!(voice_props["action"].get("enum").is_none());

        for tool_name in MCP_COMPUTER_ACT_SOURCE_TOOLS {
            let mcp_props = find_mcp(tool_name)["inputSchema"]["properties"]
                .as_object()
                .unwrap();
            for (field, mcp_schema) in mcp_props {
                let voice_schema = voice_props
                    .get(field)
                    .unwrap_or_else(|| panic!("missing `{field}` from `{tool_name}`"));
                assert_eq!(
                    voice_schema["type"], mcp_schema["type"],
                    "type mismatch for `{field}`"
                );
                if let Some(items) = mcp_schema.get("items") {
                    assert_eq!(
                        voice_schema.get("items"),
                        Some(items),
                        "items mismatch for `{field}`"
                    );
                }
            }
        }
    }

    #[test]
    fn talker_tools_mark_async_actions_non_blocking_and_controls_blocking() {
        let off_tools = build_talker_tools(false);
        let is_non_blocking = |tools: &[LiveToolSpec], name: &str| {
            tools
                .iter()
                .find(|t| t.name == name)
                .unwrap_or_else(|| panic!("missing tool `{name}`"))
                .non_blocking
        };
        assert!(is_non_blocking(&off_tools, "delegate_task"));
        assert!(!is_non_blocking(&off_tools, "task_status"));
        assert!(!is_non_blocking(&off_tools, "stop_task"));

        let on_tools = build_talker_tools(true);
        assert!(is_non_blocking(&on_tools, "delegate_task"));
        assert!(!is_non_blocking(&on_tools, "task_status"));
        assert!(!is_non_blocking(&on_tools, "stop_task"));
        assert!(is_non_blocking(&on_tools, "computer_act"));
        assert!(is_non_blocking(&on_tools, "computer_draw"));
    }

    #[test]
    fn build_live_config_maps_turn_detection_eagerness_and_model_from_voice_config() {
        let req = LiveTalkerStartRequest::default();

        let defaults = build_live_config(&VoiceConfig::default(), &req, false);
        assert_eq!(
            defaults.turn_detection,
            VoiceLiveTurnDetectionMode::SemanticVad
        );
        assert_eq!(defaults.turn_eagerness, VoiceLiveTurnEagerness::Auto);
        assert_eq!(defaults.model, None);

        let custom_cfg = VoiceConfig {
            live_provider: ContractLiveProvider::OpenAiRealtime,
            live_turn_detection: Some(ContractLiveTurnDetectionMode::ServerVad),
            live_turn_eagerness: Some(ContractLiveTurnEagerness::High),
            live_model: Some("  gpt-realtime-mini  ".into()),
            ..VoiceConfig::default()
        };
        let mapped = build_live_config(&custom_cfg, &req, false);
        assert_eq!(mapped.provider, VoiceLiveProvider::OpenAiRealtime);
        assert_eq!(mapped.turn_detection, VoiceLiveTurnDetectionMode::ServerVad);
        assert_eq!(mapped.turn_eagerness, VoiceLiveTurnEagerness::High);
        assert_eq!(mapped.model.as_deref(), Some("gpt-realtime-mini"));

        let blank_model_cfg = VoiceConfig {
            live_model: Some("   ".into()),
            ..VoiceConfig::default()
        };
        assert_eq!(build_live_config(&blank_model_cfg, &req, false).model, None);

        // Cross-provider mismatch guard: OpenAI models are ignored on GeminiLive and vice versa.
        for openai_model in [
            "gpt-realtime",
            "GPT-4o-realtime",
            "o1-mini",
            "o3-pro",
            "o4-mini",
        ] {
            let cfg = VoiceConfig {
                live_provider: ContractLiveProvider::GeminiLive,
                live_model: Some(openai_model.into()),
                ..VoiceConfig::default()
            };
            assert_eq!(build_live_config(&cfg, &req, false).model, None);
        }
        for gemini_model in [
            "gemini-2.5-flash-native-audio-preview-12-2025",
            "models/gemini-2.5-flash-native-audio-preview-12-2025",
            "models/custom-voice",
        ] {
            let cfg = VoiceConfig {
                live_provider: ContractLiveProvider::OpenAiRealtime,
                live_model: Some(gemini_model.into()),
                ..VoiceConfig::default()
            };
            assert_eq!(build_live_config(&cfg, &req, false).model, None);
        }
        let gemini_ok = VoiceConfig {
            live_provider: ContractLiveProvider::GeminiLive,
            live_model: Some("models/gemini-2.5-flash-native-audio-preview-12-2025".into()),
            ..VoiceConfig::default()
        };
        assert_eq!(
            build_live_config(&gemini_ok, &req, false).model.as_deref(),
            Some("models/gemini-2.5-flash-native-audio-preview-12-2025")
        );
    }
}
