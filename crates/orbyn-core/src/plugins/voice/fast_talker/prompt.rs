//! Tight spoken system prompt and compact runtime context for the Fast Voice Companion.

use orbyn_contracts::{ApprovalState, ComputerMode, RunState};

use super::{VoiceTurn, VoiceTurnRole};
use crate::app::Core;
use crate::plugins::voice::live_tools::{collapse_whitespace, truncate_chars};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FastTalkerContext {
    pub project_name: Option<String>,
    pub thread_title: Option<String>,
    pub recent_thread_summary: Option<String>,
    pub active_run_state: Option<RunState>,
    pub pending_approvals: usize,
    pub computer_use_enabled: bool,
    pub locale: Option<String>,
}

/// Collects compact, bounded context from `core` for the bound thread.
pub(crate) fn build_fast_talker_context(
    core: &Core,
    thread_id: &str,
    locale: Option<&str>,
) -> FastTalkerContext {
    let thread = core.store.thread(thread_id).ok();
    let clip = |s: &str, n| {
        let c = collapse_whitespace(s);
        (!c.is_empty()).then(|| truncate_chars(&c, n))
    };
    let project_name = thread
        .as_ref()
        .and_then(|t| core.store.project(&t.project_id).ok())
        .and_then(|p| clip(&p.name, 80));
    let thread_title = thread.as_ref().and_then(|t| clip(&t.title, 120));
    let active_run_state = thread
        .as_ref()
        .and_then(|t| t.active_run.as_ref().map(|r| r.state));
    let pending_approvals = core
        .store
        .approvals_for_thread(thread_id)
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.state == ApprovalState::Pending)
        .count();
    let recent_thread_summary = core
        .store
        .threads_latest_runs(&[thread_id.to_owned()])
        .ok()
        .and_then(|m| {
            core.store
                .run_assistant_reply(thread_id, m.get(thread_id)?)
                .ok()?
        })
        .and_then(|r| clip(&r, 240));
    let computer_use_enabled = core
        .computer_use_config()
        .is_ok_and(|c| c.enabled && c.mode != ComputerMode::Off);
    let locale = locale
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        .map(str::to_owned);
    FastTalkerContext {
        project_name,
        thread_title,
        recent_thread_summary,
        active_run_state,
        pending_approvals,
        computer_use_enabled,
        locale,
    }
}

/// Builds the concise spoken system prompt for the Fast Voice Companion.
pub(crate) fn build_fast_talker_system_prompt(ctx: &FastTalkerContext) -> String {
    let mut out = String::from(
        "You are Orbyn's Chief of Staff voice companion. Speak warmly, directly, and concisely.\n\
         Spoken style: Reply in 1 to 3 short spoken sentences using plain natural speech only. \
         Never emit markdown tables, fenced code blocks, bullet lists, raw file paths, or URLs.\n\
         Routing rules:\n\
         - Answer directly for greetings, quick questions, brainstorming, clarifications, or casual chat.\n\
         - Call `delegate_task` for any repo inspection, file reading, git action, code edit, build, test run, debugging, or multi-step work. Never claim to have inspected files or run commands yourself.\n\
         - Call `steer_task` to redirect or add instructions to an active background task.\n\
         - Call `task_status` when asked what is running or awaiting approval; call `stop_task` to cancel active work.\n",
    );
    if ctx.computer_use_enabled {
        out.push_str(
            "- Computer Use is enabled: call `computer_act` or `computer_draw` only when explicitly asked to act on or annotate the screen.\n",
        );
    }
    out.push_str("- After calling a tool, speak one brief natural confirmation sentence.\n\nSession context:\n");
    let out_push = |out: &mut String, label: &str, val: Option<&String>| {
        if let Some(v) = val {
            out.push_str(&format!("- {label}: {v}\n"));
        }
    };
    out_push(&mut out, "Active project", ctx.project_name.as_ref());
    out_push(&mut out, "Active thread", ctx.thread_title.as_ref());
    out_push(
        &mut out,
        "Recent thread update",
        ctx.recent_thread_summary.as_ref(),
    );
    match ctx.active_run_state {
        Some(st) => out.push_str(&format!("- Background task status: active ({st:?}).\n")),
        None => out.push_str("- Background task status: idle.\n"),
    }
    if ctx.pending_approvals > 0 {
        out.push_str(&format!(
            "- Pending approvals: {}.\n",
            ctx.pending_approvals
        ));
    }
    out_push(&mut out, "Preferred spoken locale", ctx.locale.as_ref());
    out
}

/// Folds bounded in-session voice history into the system context sent to the model transport.
pub(crate) fn format_context_with_history(system_prompt: &str, history: &[VoiceTurn]) -> String {
    if history.is_empty() {
        return system_prompt.to_owned();
    }
    let mut out = format!(
        "{}\n\nRecent voice conversation (oldest to newest):\n",
        system_prompt.trim_end()
    );
    for t in history {
        let role = if t.role == VoiceTurnRole::User {
            "User"
        } else {
            "Assistant"
        };
        out.push_str(&format!("{role}: {}\n", t.text.trim()));
    }
    out
}
