//! The one door out of a script: a tool call goes back through the core, as an engine's own call would.

use super::runs::{Pending, PendingList};
use crate::app::Core;
use crate::error::CoreError;
use crate::store::code_runs::StoredCodeCall;
use crate::tools::mcp::McpBinding;
use async_trait::async_trait;
use orbyn_code_sandbox::{ToolFailure, ToolHost};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Instant;

/// Set once a replay cannot go on; the run then ends as `lost` with this text.
pub(super) type ReplayFailure = Arc<Mutex<Option<String>>>;

pub(super) const NOT_REPEATABLE: &str =
    "The script changed or is not repeatable, so the recorded calls can't be replayed.";
pub(super) const IN_FLIGHT: &str = "A call that may have changed something was running when Orbyn restarted, so the run can't continue.";

pub(super) struct RunHost {
    pub(super) core: Weak<Core>,
    pub(super) binding: McpBinding,
    pub(super) pending: PendingList,
    next: AtomicUsize,
    run_id: String,
    script_sha256: String,
    /// The calls a lost run recorded, by index, when this run is its replay.
    replay: HashMap<u32, StoredCodeCall>,
    failure: ReplayFailure,
    /// Set by a cancel before its task is stopped. A call checks it before it records itself.
    cancelled: Arc<AtomicBool>,
    /// Calls with an effect run one at a time, in the order the script made them, so a script
    /// cannot ask for many approvals at once.
    effects: tokio::sync::Mutex<()>,
}

impl RunHost {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        core: &Arc<Core>,
        binding: &McpBinding,
        pending: PendingList,
        run_id: &str,
        script_sha256: &str,
        replay: HashMap<u32, StoredCodeCall>,
        failure: ReplayFailure,
        cancelled: Arc<AtomicBool>,
    ) -> Self {
        Self {
            core: Arc::downgrade(core),
            binding: binding.clone(),
            pending,
            next: AtomicUsize::new(1),
            run_id: run_id.to_owned(),
            script_sha256: script_sha256.to_owned(),
            replay,
            failure,
            cancelled,
            effects: tokio::sync::Mutex::new(()),
        }
    }
}

/// A tool a script may name: an Orbyn tool, never Code Mode itself.
/// The worker restore tools a Crew worker may call from a script: F5 `crew_restore_plan` and the
/// K9 recorded-context pair. Exact names only: they are never prefix-matched, and a non-worker
/// script is refused before dispatch.
pub(crate) fn is_restore_tool(name: &str) -> bool {
    matches!(
        name,
        crate::crew::RESTORE_PLAN_TOOL
            | crate::crew::CONTEXT_CANDIDATES_TOOL
            | crate::crew::RESTORE_CONTEXT_TOOL
    )
}

pub(crate) fn is_tell_user_tool(name: &str) -> bool {
    name == crate::crew::TELL_USER_TOOL
}

pub(crate) fn is_inner_tool(name: &str) -> bool {
    !name.starts_with("orbyn_code_")
        && (crate::tools::mcp_tools::is_tool(name)
            || is_restore_tool(name)
            || is_tell_user_tool(name))
}

fn call_tell_user_tool(
    core: &Arc<Core>,
    binding: &McpBinding,
    args: &Value,
) -> Result<Value, CoreError> {
    core.crew_tell_user_tool(binding, args).map_err(|error| {
        if matches!(
            error.code,
            orbyn_contracts::ErrorCode::NotAuthorized | orbyn_contracts::ErrorCode::InvalidToken
        ) {
            CoreError::PolicyDenied(error.message)
        } else {
            CoreError::Invalid(error.message)
        }
    })
}

/// A worker restore tool returns Crew JSON text (`CrewError` on refusal); an ordinary inner tool returns
/// a value. Keep the script's `ToolFailure` contract while preserving the tool's own refusal text.
async fn call_restore_tool(
    core: &Arc<Core>,
    binding: &McpBinding,
    name: &str,
    args: &Value,
) -> Result<Value, CoreError> {
    let (text, failed) = core.crew_tool_text(binding, name, args).await;
    let value: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    if !failed {
        return Ok(value);
    }
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("The recorded-context tool refused the call.")
        .to_owned();
    let denied = matches!(
        value.get("code").and_then(Value::as_str),
        Some("not_authorized" | "invalid_token")
    );
    Err(if denied {
        CoreError::PolicyDenied(message)
    } else {
        CoreError::Invalid(message)
    })
}

fn failure(code: &str, message: impl Into<String>) -> ToolFailure {
    ToolFailure {
        code: code.into(),
        message: message.into(),
    }
}

fn code_of(error: &CoreError) -> &'static str {
    match error {
        CoreError::PolicyDenied(_) => "denied",
        CoreError::NotFound(_) => "not_found",
        CoreError::Invalid(_) => "invalid",
        _ => "failed",
    }
}

/// A call's answer as the record keeps it: a value, or `{code, message}` for a failure.
fn failure_text(failure: &ToolFailure) -> String {
    json!({ "code": failure.code, "message": failure.message }).to_string()
}

enum Replayed {
    Answer(Result<Value, ToolFailure>),
    RunAgain,
}

impl RunHost {
    fn give_up(&self, message: &str) -> Replayed {
        *self.failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(message.to_owned());
        Replayed::Answer(Err(failure("lost", message)))
    }

    /// What a recorded call answers again, without running anything. A call that does not match, or has
    /// no stored answer, ends the replay.
    fn replayed(&self, recorded: &StoredCodeCall, name: &str, digest: &str) -> Replayed {
        if recorded.tool != name || recorded.args_digest != digest {
            return self.give_up(NOT_REPEATABLE);
        }
        match (recorded.status.as_str(), recorded.result.as_deref()) {
            ("ok", Some(text)) => match serde_json::from_str(text) {
                Ok(value) => Replayed::Answer(Ok(value)),
                Err(_) => self.give_up(NOT_REPEATABLE),
            },
            ("failed" | "denied", Some(text)) => match serde_json::from_str::<Value>(text) {
                Ok(value) => Replayed::Answer(Err(failure(
                    value["code"].as_str().unwrap_or("failed"),
                    value["message"].as_str().unwrap_or("This tool failed."),
                ))),
                Err(_) => self.give_up(NOT_REPEATABLE),
            },
            ("running", _) if recorded.effect => self.give_up(IN_FLIGHT),
            ("running", _) => Replayed::RunAgain,
            _ => self.give_up(NOT_REPEATABLE),
        }
    }
}

struct InFlight<'a>(&'a PendingList, usize);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|p| p.call != self.1);
    }
}

#[async_trait]
impl ToolHost for RunHost {
    async fn call(&self, name: &str, args: Value) -> Result<Value, ToolFailure> {
        if !is_inner_tool(name) {
            return Err(failure(
                "invalid",
                format!("{name} is not available to scripts."),
            ));
        }
        let Some(core) = self.core.upgrade() else {
            return Err(failure("failed", "Orbyn is shutting down."));
        };
        // These restore tools are Crew worker tools only. A non-worker script cannot reach them
        // even by naming them; a worker still passes the allow-list check below and each tool's
        // own caller, trusted-project, own-plan/episode and caps checks.
        let restore_caller = core.is_crew_worker(&self.binding).unwrap_or(false)
            || core.is_channel_bot_thread(&self.binding.scope.thread_id);
        if is_restore_tool(name) && !restore_caller {
            return Err(failure(
                "denied",
                format!("Only a Crew worker can use {name} from Code Mode."),
            ));
        }
        if is_tell_user_tool(name) {
            if let Err(error) = core.refuse_for_crew_worker(&self.binding, name, &args) {
                return Err(failure(code_of(&error), error.public_message()));
            }
            if core.is_channel_bot_thread(&self.binding.scope.thread_id) {
                return Err(failure(
                    "denied",
                    format!("Only the Chief of Staff can use {name} from Code Mode."),
                ));
            }
        }
        let call = self.next.fetch_add(1, Ordering::SeqCst);
        let index = u32::try_from(call).unwrap_or(u32::MAX);
        if let Some(message) = self
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return Err(failure("lost", message));
        }
        if self.cancelled.load(Ordering::SeqCst) {
            return Err(failure("failed", super::CANCELLED));
        }
        let digest = crate::util::sha256_hex(args.to_string().as_bytes());
        if let Some(recorded) = self.replay.get(&index) {
            // A replay answers from the record, but a tightened allow list still wins: the recorded
            // answer is never returned for a tool the caller may no longer use.
            if let Err(error) = core.refuse_for_crew_worker(&self.binding, name, &args) {
                return Err(failure(code_of(&error), error.public_message()));
            }
            if let Replayed::Answer(answer) = self.replayed(recorded, name, &digest) {
                return answer;
            }
        }
        let effect = crate::tools::mcp_tools::has_effect(name) || is_tell_user_tool(name);
        // The token is checked again here, and the store only begins a call of a run that is still
        // running or paused: after a cancel answers, no new call can record itself.
        if self.cancelled.load(Ordering::SeqCst) {
            return Err(failure("failed", super::CANCELLED));
        }
        match core
            .store
            .code_call_begin(&self.run_id, index, name, &digest, effect)
        {
            Ok(true) => {}
            Ok(false) => return Err(failure("failed", super::CANCELLED)),
            Err(error) => tracing::warn!(%error, "could not record a script call"),
        }
        let began = Instant::now();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Pending {
                tool: name.to_owned(),
                call,
            });
        let _in_flight = InFlight(&self.pending, call);
        let _one_effect = if effect {
            Some(self.effects.lock().await)
        } else {
            None
        };
        if let Err(error) = core.note_tool(&self.binding, name) {
            tracing::warn!(%error, "could not record a tool call");
        }
        let budget = super::super::budget_for(name).unwrap_or(super::super::TOOL_BUDGET);
        let via = orbyn_contracts::ApprovalVia {
            code_run: self.run_id.clone(),
            call: index,
            script_sha256: self.script_sha256.clone(),
        };
        let live = async {
            if is_restore_tool(name) {
                call_restore_tool(&core, &self.binding, name, &args).await
            } else if is_tell_user_tool(name) {
                call_tell_user_tool(&core, &self.binding, &args)
            } else {
                core.call_orbyn_tool(&self.binding, name, &args).await
            }
        };
        let outcome =
            match tokio::time::timeout(budget, crate::governance::approvals::with_via(via, live))
                .await
            {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(error)) => Err(failure(code_of(&error), error.public_message())),
                Err(_) => Err(failure("failed", "This tool did not finish in time.")),
            };
        let (status, text) = match &outcome {
            Ok(value) => ("ok", value.to_string()),
            Err(error) if error.code == "denied" => ("denied", failure_text(error)),
            Err(error) => ("failed", failure_text(error)),
        };
        let took = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
        if let Err(error) = core
            .store
            .code_call_end(&self.run_id, index, status, &text, took)
        {
            tracing::warn!(%error, "could not record a script call");
        }
        outcome
    }
}
