//! Live Talker tool catalog, Chief of Staff async delegation (`delegate_task`, `task_status`,
//! `stop_task`), and strictly opt-in Computer Use tool gating (`computer_act`, `computer_draw`).

use std::sync::Arc;

use orbyn_contracts::{
    ApprovalState, LiveTalkerProvider as ContractLiveProvider, Run, VoiceConfig,
};
use orbyn_voice::live::{LiveTalkerConfig, LiveTalkerProvider as VoiceLiveProvider, LiveToolSpec};
use orbyn_voice::{FinalTranscript, VoiceEngineKind as PipelineEngineKind};
use serde_json::{Value, json};

use crate::app::Core;
use crate::util::new_id;

use super::catalog::{normalize_language_to_locale, resolve_provider_voice};
use super::live_computer::{execute_computer_act, execute_computer_draw};
use super::types::LiveTalkerStartRequest;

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
        },
    ];

    if computer_use_enabled {
        tools.push(LiveToolSpec {
            name: "computer_act".to_owned(),
            description: "Perform a policy-gated Computer Use desktop action (opt-in only)."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Instant local command line (e.g. 'scroll down', 'click @\"Submit\"')." },
                    "commands": { "type": "array", "items": { "type": "string" } },
                    "app_id": { "type": "string" },
                    "window_id": { "type": "number" },
                    "action": { "type": "string" },
                    "target": { "type": "string" },
                    "text": { "type": "string" }
                }
            }),
        });
        tools.push(LiveToolSpec {
            name: "computer_draw".to_owned(),
            description:
                "Render a non-intrusive guidance annotation on the Computer Use overlay (opt-in only)."
                    .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "app_id": { "type": "string" },
                    "window_id": { "type": "number" },
                    "kind": { "type": "string" },
                    "label": { "type": "string" },
                    "target": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" }
                }
            }),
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
    LiveTalkerConfig {
        provider,
        locale,
        voice_name,
        tts_rate,
        turn_end_silence_ms,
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
