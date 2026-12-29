use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    ContextHandoff, ForkThread, ModelSelection, RewindMode, RewindResult, RewindThread,
    SwitchEngine, Thread,
};
use serde_json::json;

use super::refused;
use crate::agents::context_recovery::{self, CompactionRoute};
use crate::agents::driver::EngineDriver;
use crate::app::Core;
use crate::conversation::is_side_chat;
use crate::error::{CoreError, Result};
use crate::store::NativeSessionMove;

/// The native rollback a rewind applied, and what it needs to drop the point again if a
/// later step fails before the rewrite is committed.
struct NativeRevert {
    driver: Arc<dyn EngineDriver>,
    session: String,
    new_session: Option<String>,
}

fn rewind_busy() -> CoreError {
    refused(
        409,
        "thread_busy",
        "This thread has an active run. Rewind it once the run finishes.",
    )
}

impl Core {
    /// The thread a rewind may move, with the words the rewind route shows a person.
    fn rewind_idle_thread(&self, id: &str) -> Result<Thread> {
        let thread = self.store.thread(id).map_err(|error| match error {
            CoreError::NotFound(_) => refused(404, "not_found", "This thread was not found."),
            other => other,
        })?;
        let project = self
            .store
            .project(&thread.project_id)
            .map_err(|error| match error {
                CoreError::NotFound(_) => refused(
                    404,
                    "not_found",
                    "The project for this thread was not found.",
                ),
                other => other,
            })?;
        if !project.trusted {
            return Err(refused(
                403,
                "folder_untrusted",
                "Trust this folder before rewinding its thread.",
            ));
        }
        if thread.active_run.is_some() {
            return Err(rewind_busy());
        }
        Ok(thread)
    }

    /// Continues the conversation from before a run. The log stays whole, since
    /// it is append-only; clients hide what follows the logged rewind. The engine step
    /// and the files are worked out before the store is touched, and the store rewrite
    /// is one transaction, so a failure leaves the thread where it was.
    pub async fn rewind_thread(
        &self,
        thread_id: &str,
        request: &RewindThread,
        actor: &str,
    ) -> Result<RewindResult> {
        let thread = self.rewind_idle_thread(thread_id)?;
        let _hold = self
            .runs
            .hold_for_rewind(thread_id)
            .map_err(|error| match error {
                CoreError::ThreadBusy => rewind_busy(),
                other => other,
            })?;
        let through = self
            .store
            .seq_before_run(thread_id, &request.run_id)
            .map_err(|error| match error {
                CoreError::NotFound(_) => {
                    refused(404, "not_found", "This run was not found in this thread.")
                }
                other => other,
            })?;
        // The engine step first: a native rollback notes its point (or rolls the session
        // back), and the handoff text is read; neither writes to the store.
        let native = self.revert_natively(thread_id, &request.run_id).await;
        let handoff = if native.is_none() {
            Some(self.store.handoff_text(thread_id, through)?)
        } else {
            None
        };
        if request.restore_files
            && let Err(error) = self
                .restore_for_rewind(&thread, &request.run_id, actor)
                .await
        {
            if let Some(native) = &native {
                native
                    .driver
                    .forget_revert(Path::new(&thread.cwd), &native.session)
                    .await;
            }
            return Err(error);
        }
        let session_move = native.as_ref().and_then(|revert| {
            revert
                .new_session
                .as_deref()
                .map(|new_session| NativeSessionMove {
                    before_run_id: &request.run_id,
                    old_session: &revert.session,
                    new_session,
                })
        });
        let native = native.is_some();
        let audit = self.audit_record(
            actor,
            "thread.rewind",
            thread_id,
            if native {
                json!({ "through": through, "native": true })
            } else {
                json!({ "through": through })
            },
        );
        self.store.record_rewind(
            thread_id,
            through,
            handoff.as_deref(),
            session_move,
            &audit,
            native,
        )?;
        // A handoff rewind carries the conversation across a fresh session; record it.
        if let Some(handoff_text) = &handoff
            && let Ok(updated) = self.store.thread(thread_id)
        {
            if let Ok(structured) = self.store.build_fork_handoff(thread_id, Some(through))
                && let Err(error) = self.store.create_context_handoff(&structured)
            {
                tracing::warn!(%error, thread = %thread_id, "could not record structured rewind handoff");
            }
            self.note_handoff_recovery(&updated, handoff_text, None, None);
        }
        Ok(RewindResult {
            native,
            mode: if native {
                RewindMode::Native
            } else {
                RewindMode::Handoff
            },
        })
    }

    /// Asks the engine to drop `run_id`'s turn and every later one from the session
    /// the thread still speaks in, which then carries on. None when the engine has
    /// no native rollback, the run's turn or session is not the thread's, or the
    /// engine refused; the rewind then leaves a handoff as before.
    async fn revert_natively(&self, thread_id: &str, run_id: &str) -> Option<NativeRevert> {
        let Ok(Some((session, turn))) = self.store.native_revert_point(thread_id, run_id) else {
            return None;
        };
        let Ok(thread) = self.store.thread(thread_id) else {
            return None;
        };
        let Ok(driver) = self.engines.driver(&thread.engine) else {
            return None;
        };
        match driver
            .revert_session(Path::new(&thread.cwd), &session, &turn)
            .await
        {
            Ok(new_session) => Some(NativeRevert {
                driver,
                session,
                new_session,
            }),
            Err(error) => {
                tracing::info!(%error, "native rollback refused; the rewind leaves a handoff");
                None
            }
        }
    }

    async fn fork_natively(
        &self,
        parent: &Thread,
        run_id: Option<&str>,
        before: bool,
    ) -> Option<String> {
        if parent.active_run.is_some() {
            return None;
        }
        let Ok(Some((session, at_turn))) = self.store.native_fork_point(&parent.id, run_id, before)
        else {
            return None;
        };
        let Ok(driver) = self.engines.driver(&parent.engine) else {
            return None;
        };
        match driver
            .fork_session(Path::new(&parent.cwd), &session, at_turn.as_deref())
            .await
        {
            Ok(session) => session,
            Err(error) => {
                tracing::info!(%error, "native fork refused; the fork leaves a handoff");
                None
            }
        }
    }

    pub async fn fork_thread(&self, id: &str, request: &ForkThread, actor: &str) -> Result<Thread> {
        let parent = self.store.thread(id)?;
        if request.side {
            crate::conversation::runs::check_person_thread(&parent)?;
            if is_side_chat(&parent) || self.store.background_run(id)?.is_some() {
                return Err(CoreError::Invalid(
                    "Open a side chat from the main conversation.".into(),
                ));
            }
            if request.run_id.is_some() || request.before {
                return Err(CoreError::Invalid(
                    "A side chat starts from the current conversation.".into(),
                ));
            }
            if !self.store.project(&parent.project_id)?.trusted {
                return Err(CoreError::FolderUntrusted);
            }
            self.audit_thread(actor, "thread.fork", id, json!({ "relation": "side_chat" }))?;
            return self
                .store
                .create_side_chat(&parent, request.title.as_deref().unwrap_or("Side chat"));
        }
        if parent.active_run.is_some() && request.run_id.is_none() {
            return Err(CoreError::ThreadBusy);
        }
        let through = match &request.run_id {
            Some(run) if request.before => self.store.seq_before_run(id, run)?,
            Some(run) => self.store.last_seq_of_run(id, run)?,
            None => self.store.latest_seq(id)?,
        };
        let title = request
            .title
            .clone()
            .unwrap_or_else(|| format!("Fork of {}", parent.title));
        let relation = "fork";
        let forked_session = self
            .fork_natively(&parent, request.run_id.as_deref(), request.before)
            .await;
        self.audit_thread(
            actor,
            "thread.fork",
            id,
            json!({ "through": through, "relation": relation }),
        )?;
        let forked = self.store.fork_thread(
            &parent,
            through,
            &title,
            relation,
            forked_session.as_deref(),
        )?;
        // A fork that leaves a handoff (no native forked session) records a structured handoff
        // from its ancestor-chain history and carries recovery facts too.
        if forked_session.is_none() {
            let structured = self.store.build_fork_handoff(&forked.id, Some(through))?;
            self.store.create_context_handoff(&structured)?;
            let recovery = if !structured.summary_text.is_empty() {
                structured.summary_text
            } else {
                self.store.recovery_handoff(&forked.id).unwrap_or_default()
            };
            self.note_handoff_recovery(&forked, &recovery, None, None);
        }
        Ok(forked)
    }

    /// The next run starts a fresh engine process and session, so it reads skills,
    /// plugins and MCP config again, and carries the conversation as a handoff.
    pub fn restart_session(&self, id: &str, actor: &str) -> Result<()> {
        let thread = self.store.thread(id)?;
        if thread.active_run.is_some() {
            return Err(CoreError::ThreadBusy);
        }
        self.audit_thread(actor, "thread.restart_session", id, json!({}))?;
        let handoff = self.store.recovery_handoff(id)?;
        self.store.set_handoff(id, &handoff)?;
        self.store
            .note_thread_event(id, "engine.session_restarted", json!({}))?;
        self.note_handoff_recovery(&thread, &handoff, None, None);
        Ok(())
    }

    /// Gives a side chat's or forked thread's own delta work to its parent's next run.
    /// It joins whatever the next run already carries, and the parent keeps its engine session.
    pub fn bring_back(&self, side_id: &str, actor: &str) -> Result<()> {
        let side = self.store.thread(side_id)?;
        let lifecycle = side.lifecycle.as_ref();
        let relation = lifecycle.and_then(|l| l.relation.as_deref());
        let parent = lifecycle
            .filter(|_| matches!(relation, Some("side" | "fork")))
            .and_then(|lifecycle| lifecycle.parent_thread_id.clone())
            .ok_or_else(|| {
                CoreError::Invalid("Only a side chat or forked thread can be brought back.".into())
            })?;
        let parent_thread = self.store.thread(&parent)?;
        if parent_thread.active_run.is_some() {
            return Err(CoreError::ThreadBusy);
        }
        let mut delta = self.store.build_fork_delta_summary(side_id)?;
        let side_text = if relation == Some("side") {
            self.store.side_transcript(side_id)?
        } else {
            String::new()
        };
        let handoff_body = if !side_text.trim().is_empty() {
            side_text
        } else {
            delta.summary_text.clone()
        };
        if handoff_body.trim().is_empty() {
            let kind = if relation == Some("fork") {
                "forked thread"
            } else {
                "side chat"
            };
            return Err(CoreError::Invalid(format!(
                "This {kind} has no messages yet."
            )));
        }
        self.audit_thread(
            actor,
            "thread.bring_back",
            &parent,
            json!({ "side": side_id, "relation": relation }),
        )?;
        delta.thread_id = parent.clone();
        delta.target_engine = Some(parent_thread.engine);
        if delta.summary_text.trim().is_empty() {
            delta.summary_text = handoff_body.clone();
            delta.estimated_tokens = (delta.summary_text.chars().count() as u64).div_ceil(4);
        }
        self.store.create_context_handoff(&delta)?;
        let prefix = if relation == Some("side") {
            "From a side chat:\n"
        } else {
            "From a forked thread:\n"
        };
        self.store
            .add_to_handoff(&parent, &format!("{prefix}{handoff_body}"))
    }

    /// Initializes a live-aware `SideChatContext` handoff on `side_thread_id` observing
    /// `parent_thread_id` (capped at 8,000 chars with a live `orbyn_thread_read` pointer).
    pub fn initialize_side_chat_context(
        &self,
        parent_thread_id: &str,
        side_thread_id: &str,
    ) -> Result<ContextHandoff> {
        let handoff = self
            .store
            .build_side_chat_context(parent_thread_id, side_thread_id)?;
        self.store.create_context_handoff(&handoff)?;
        self.store
            .set_handoff(side_thread_id, &handoff.summary_text)?;
        Ok(handoff)
    }

    /// Moves a thread to another engine with a budgeted summary of the conversation.
    pub fn switch_engine(&self, id: &str, request: &SwitchEngine, actor: &str) -> Result<Thread> {
        let thread = self.store.thread(id)?;
        if thread.active_run.is_some() {
            return Err(CoreError::ThreadBusy);
        }
        self.engines.driver(&request.engine)?;
        let through = self.store.latest_seq(id)?;
        // A failed or cancelled turn leaves the side chat's snapshot pending.
        // Only a completed turn consumes it, even across provider changes.
        let handoff = if is_side_chat(&thread)
            && let Some(snapshot) = self.store.pending_handoff(id)?
        {
            snapshot
        } else {
            self.store.handoff_text(id, through)?
        };
        self.audit_thread(
            actor,
            "thread.switch_engine",
            id,
            json!({
                "from": thread.engine,
                "to": request.engine,
            }),
        )?;
        // What was asked for, then what was last chosen on that engine, then its
        // defaults. Admission checks the result, as it does any selection.
        let last = if request.engine == thread.engine {
            crate::agents::selection::of_thread(&thread)
        } else {
            self.store.remembered_selection(&request.engine)?
        };
        let chosen = crate::agents::selection::merged_for(
            &request.engine,
            &last,
            &ModelSelection {
                model: request.model.clone(),
                effort: request.effort.clone(),
                options: request.options.clone(),
            },
        );
        self.store
            .switch_thread_engine(id, &request.engine, &chosen, &handoff)?;
        if request.engine != thread.engine {
            self.store
                .note_thread_event(id, "engine.switched", json!({ "to": request.engine }))?;
        }
        let updated = self.store.thread(id)?;
        let to_route = self.thread_recovery_route(&updated);
        let from_route = self.thread_recovery_route(&thread);
        self.note_handoff_recovery(&updated, &handoff, Some(&from_route), Some(&to_route));
        Ok(updated)
    }

    fn thread_recovery_route(&self, thread: &Thread) -> CompactionRoute {
        match self.engines.driver(&thread.engine) {
            Ok(driver) => context_recovery::route_for(&self.store, &thread.engine, driver.as_ref()),
            Err(_) => CompactionRoute::unsupported(),
        }
    }

    /// Record the existing handoff/route change as a closed recovery checkpoint (solo/lead path).
    fn note_handoff_recovery(
        &self,
        thread: &Thread,
        handoff: &str,
        from: Option<&CompactionRoute>,
        to: Option<&CompactionRoute>,
    ) {
        let route = to
            .cloned()
            .unwrap_or_else(|| self.thread_recovery_route(thread));
        let route_change = from.map(|from| (from, &route));
        if let Err(error) = context_recovery::record_handoff_saved(
            &self.store,
            thread,
            None,
            &route,
            handoff,
            route_change,
        ) {
            tracing::warn!(%error, thread = %thread.id, "could not record the handoff recovery");
        }
    }
}
