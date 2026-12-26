pub(crate) mod attachments;
mod queue;
mod reconcile;

pub(crate) use reconcile::settle_after_restart;

use std::sync::{Arc, Mutex, MutexGuard};

use orbyn_contracts::{
    BotSessionState, CrewBotConfig, DelegationOrigin, DirectBotAction, DirectBotMessage,
    DirectBotMessageRequest, DirectBotMessageResponse, DirectBotMessageStatus,
    DirectBotMessagesResponse, ProjectCrewProfile, ProjectCrewProfileState, RunState,
};

use super::require_non_empty_id;
use crate::app::Core;
use crate::conversation::composer::check_prompt;
use crate::crew::channel_router::bot_matches_identifier;
use crate::error::{CoreError, Result};
use crate::store::{DIRECT_MESSAGES_LIMIT, NewDirectBotMessage};
use attachments::validate_direct_attachments;

const MAX_CLIENT_MESSAGE_ID_CHARS: usize = 200;

/// Serialises direct-message row transitions in this process: a send/retry's begin, dispatch and
/// task write, a queued edit, a DELETE and orphan reconciliation never interleave. Without it a
/// DELETE that read the old queued row could settle it after a same-id retry reset and re-dispatched
/// it, leaving the recreated queue item orphaned; or a retry could recreate a row while a stale
/// DELETE overwrote it. Durable state stays in the rows and queue; a restart has no in-flight transition.
static DIRECT_SETTLE_LOCK: Mutex<()> = Mutex::new(());

pub(super) fn settle_guard() -> MutexGuard<'static, ()> {
    DIRECT_SETTLE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
const MAX_REASON_CHARS: usize = 300;

fn clipped(reason: &str) -> String {
    reason.chars().take(MAX_REASON_CHARS).collect()
}

// A display name in either roster can coincide with another bot's stable ID.
fn direct_target(
    project: &[CrewBotConfig],
    defaults: &[CrewBotConfig],
    target: &str,
) -> Option<CrewBotConfig> {
    let roster = || project.iter().chain(defaults);
    roster()
        .find(|bot| bot.id == target)
        .or_else(|| roster().find(|bot| bot.id.eq_ignore_ascii_case(target.trim())))
        .or_else(|| roster().find(|bot| bot_matches_identifier(bot, target)))
        .cloned()
}

impl Core {
    /// Sends one human message to a bot's own conversation without a Chief inference turn.
    ///
    /// Fresh authority reads happen here and again before dispatch: the parent thread, its project,
    /// the bot's enabled roster entry and the project's Ready profile. A message that cannot be
    /// delivered is recorded `declined` with a reason; it is never rerouted to the Chief or another bot.
    /// The text is not stored in the message record; retries with one `client_message_id` share one
    /// durable id, and only a `declined` record may be retried.
    pub async fn crew_send_direct_bot_message(
        self: &Arc<Self>,
        thread_id: &str,
        bot_id: &str,
        request: &DirectBotMessageRequest,
    ) -> Result<DirectBotMessageResponse> {
        let mut response = self
            .send_direct_bot_message_inner(thread_id, bot_id, request)
            .await?;
        response.message = self.decorate_direct_message(response.message);
        Ok(response)
    }

    async fn send_direct_bot_message_inner(
        self: &Arc<Self>,
        thread_id: &str,
        bot_id: &str,
        request: &DirectBotMessageRequest,
    ) -> Result<DirectBotMessageResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("bot_id", bot_id)?;
        require_non_empty_id("project_id", &request.project_id)?;
        check_prompt(&request.text)?;
        let client_id = request.client_message_id.trim();
        if client_id.is_empty()
            || client_id.chars().count() > MAX_CLIENT_MESSAGE_ID_CHARS
            || client_id.chars().any(char::is_control)
        {
            return Err(CoreError::Invalid(
                "A client message id must be 1 to 200 printable characters.".into(),
            ));
        }
        if request.reply_to_task_id.is_some() {
            return Err(CoreError::Invalid(
                "Replying to a specific task is not available for direct bot messages yet.".into(),
            ));
        }

        // 1. Fresh authority reads: parent thread, its project and the bot's roster entry.
        let thread = self.store.thread(thread_id)?;
        if thread.project_id != request.project_id {
            return Err(CoreError::Invalid(
                "Choose the thread's own project.".into(),
            ));
        }
        if thread.scratch
            || thread
                .lifecycle
                .as_ref()
                .is_some_and(|l| l.relation.is_some() || l.archived_at.is_some())
        {
            return Err(CoreError::Invalid(
                "Open the parent conversation to message a Crew bot.".into(),
            ));
        }
        let statuses = self.engines.statuses(false).await?;
        let global = self.project_crew_store().global_settings()?;
        let stored = self.project_crew_store().profile(&request.project_id)?;
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let profile = self
            .project_crew_store()
            .profile_with_staleness_and_models(&request.project_id, &statuses, &models, &custom)?;
        let Some(bot) = direct_target(&profile.roster, &global.default_roster, bot_id) else {
            return Err(CoreError::Invalid(format!(
                "bot '{bot_id}' is not enabled or not found in project crew profile"
            )));
        };
        if bot.id.eq_ignore_ascii_case("chief") {
            return Err(CoreError::Invalid(
                "Message the Chief in the parent composer.".into(),
            ));
        }

        // 2. Attachments: only this parent thread's ready attachments, within the real target
        //    capabilities and per-message bounds. A steer is text-only, so attachments never ride it.
        let attachment_snapshot = if request.attachment_ids.is_empty() {
            Vec::new()
        } else {
            if request.action == DirectBotAction::Steer {
                return Err(CoreError::Refused {
                    status: 422,
                    code: "attachments_unsupported",
                    message: "Attachments can't ride a steer. Send or queue the message instead."
                        .into(),
                    detail: serde_json::json!({ "action": "steer" }),
                });
            }
            let stored = self.store.list_attachments(thread_id)?;
            let capabilities = self
                .direct_attachment_capabilities_for(&bot.provider, &bot.model)
                .await;
            validate_direct_attachments(&stored, &request.attachment_ids, &capabilities)?
        };

        // One direct settle at a time: from begin through dispatch and the task write, a DELETE or a
        // same-id retry cannot observe a half-created row, and this send cannot recreate one that a
        // concurrent DELETE already settled.
        let _settle = settle_guard();
        // 3. One durable message id per client id and target. An already queued/later record replays.
        let (message, replayed) = self.store.begin_direct_bot_message_at_target(
            NewDirectBotMessage {
                thread_id,
                project_id: &request.project_id,
                bot_id: &bot.id,
                client_message_id: client_id,
                action: request.action,
            },
            &attachment_snapshot,
            bot_id,
        )?;
        if replayed {
            let bots = self.crew_thread_bots(thread_id)?.bots;
            return Ok(DirectBotMessageResponse {
                message,
                replayed: true,
                delegated_bots: bots,
            });
        }
        if !bot.enabled {
            return self.decline_direct(
                thread_id,
                message,
                "This bot is disabled in Project Crew setup.",
            );
        }
        if profile.state != ProjectCrewProfileState::Ready {
            return self.decline_direct(
                thread_id,
                message,
                "Project Crew setup is not ready. Confirm the project setup before messaging a bot.",
            );
        }
        // 4. The chosen action is honoured exactly; a different action is never substituted.
        let session = self.crew.bot_drain.snapshot(thread_id, &bot.id);
        match request.action {
            DirectBotAction::Steer => {
                let worker = self
                    .persisted_channel_bots(thread_id)?
                    .into_iter()
                    .find(|b| b.bot_id.eq_ignore_ascii_case(&bot.id))
                    .and_then(|b| b.worker_thread_id);
                let Some(worker) = worker else {
                    return self.decline_direct(
                        thread_id,
                        message,
                        "This bot has no running turn to steer. Queue the message or wait for its turn to finish.",
                    );
                };
                match self.store.thread(&worker)?.active_run {
                    Some(run) if run.state == RunState::Running => {}
                    Some(_) => {
                        return self.decline_direct(
                            thread_id,
                            message,
                            "This bot's turn is still starting. Queue the message or wait for it to finish.",
                        );
                    }
                    None => {
                        return self.decline_direct(
                            thread_id,
                            message,
                            "This bot has no running turn to steer. Queue the message or wait for its turn to finish.",
                        );
                    }
                }
                match self.runs.steer_live(&worker, &request.text, "user", |_| {}) {
                    Ok(true) => {
                        let task_id = self
                            .store
                            .crew_task_for_worker(&worker)?
                            .map(|(task, _)| task.id);
                        let message = self.store.set_direct_bot_message(
                            &message.id,
                            DirectBotMessageStatus::Delivered,
                            task_id.as_deref(),
                            Some(&worker),
                            None,
                        )?;
                        let bots = self.crew_thread_bots(thread_id)?.bots;
                        Ok(DirectBotMessageResponse {
                            message,
                            replayed: false,
                            delegated_bots: bots,
                        })
                    }
                    Ok(false) => self.decline_direct(
                        thread_id,
                        message,
                        "This bot cannot take a steer right now. Queue the message or wait for its turn to finish.",
                    ),
                    Err(err) => self.decline_direct(
                        thread_id,
                        message,
                        &format!(
                            "The steer was refused: {}",
                            clipped(&err.public_message())
                        ),
                    ),
                }
            }
            DirectBotAction::Continue => {
                if session
                    .as_ref()
                    .is_some_and(|s| s.state == BotSessionState::Retired)
                {
                    return self.decline_direct(
                        thread_id,
                        message,
                        "This bot's session is retired and cannot continue.",
                    );
                }
                let has_session = self.persisted_channel_bots(thread_id)?.iter().any(|b| {
                    b.bot_id.eq_ignore_ascii_case(&bot.id) && b.worker_thread_id.is_some()
                });
                if session
                    .as_ref()
                    .is_some_and(|s| s.state == BotSessionState::Paused)
                {
                    match self
                        .crew
                        .channels
                        .continue_paused_bot(thread_id, &profile, &bot, &request.text)
                    {
                        Ok(Some((task_id, _snap, bots))) => {
                            let worker = bots
                                .iter()
                                .find(|b| b.bot_id.eq_ignore_ascii_case(&bot.id))
                                .and_then(|b| b.worker_thread_id.clone());
                            let message = self.store.set_direct_bot_message(
                                &message.id,
                                DirectBotMessageStatus::Queued,
                                Some(&task_id),
                                worker.as_deref(),
                                None,
                            )?;
                            self.kick_channel_drain(profile.project_id.clone());
                            Ok(DirectBotMessageResponse {
                                message,
                                replayed: false,
                                delegated_bots: bots,
                            })
                        }
                        Ok(None) => self.decline_direct(
                            thread_id,
                            message,
                            "This bot's paused session was not found. Ask the Chief about its history.",
                        ),
                        Err(err) => self.decline_direct(
                            thread_id,
                            message,
                            &format!(
                                "This bot could not continue: {}",
                                clipped(&err.public_message())
                            ),
                        ),
                    }
                } else if has_session {
                    self.dispatch_direct_message(thread_id, &profile, &bot, message, &request.text)
                } else {
                    self.decline_direct(
                        thread_id,
                        message,
                        "This bot has no eligible session to continue. Send a new message instead.",
                    )
                }
            }
            DirectBotAction::Send | DirectBotAction::Queue => {
                if session
                    .as_ref()
                    .is_some_and(|s| s.state == BotSessionState::Paused)
                {
                    return self.decline_direct(
                        thread_id,
                        message,
                        "This bot is paused. Use Continue to resume its session, or ask the Chief.",
                    );
                }
                if session
                    .as_ref()
                    .is_some_and(|s| s.state == BotSessionState::Retired)
                {
                    return self.decline_direct(
                        thread_id,
                        message,
                        "This bot's session is retired and cannot accept messages.",
                    );
                }
                self.dispatch_direct_message(thread_id, &profile, &bot, message, &request.text)
            }
        }
    }

    /// The newest 100 direct messages for one bot under its parent conversation, oldest first.
    pub fn crew_direct_bot_messages(
        &self,
        thread_id: &str,
        bot_id: &str,
    ) -> Result<DirectBotMessagesResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("bot_id", bot_id)?;
        let _thread = self.store.thread(thread_id)?;
        let messages = self
            .store
            .direct_bot_messages(thread_id, bot_id, DIRECT_MESSAGES_LIMIT)?
            .into_iter()
            .map(|message| self.decorate_direct_message(message))
            .collect();
        Ok(DirectBotMessagesResponse {
            thread_id: thread_id.to_owned(),
            bot_id: bot_id.to_owned(),
            messages,
        })
    }

    /// Adds the current queued prompt for a row whose item still waits in the bot queue. Only a
    /// person's own `queued` row can carry it; once the item starts or the message settles, the
    /// prompt is no longer read here (the worker transcript owns it).
    pub(super) fn decorate_direct_message(
        &self,
        mut message: DirectBotMessage,
    ) -> DirectBotMessage {
        message.queued_text = None;
        if message.status == DirectBotMessageStatus::Queued
            && let Some(task_id) = message.task_id.as_deref()
        {
            message.queued_text = self
                .crew
                .bot_drain
                .peek_queued_item(&message.thread_id, &message.bot_id, task_id)
                .map(|item| item.prompt);
        }
        message
    }

    fn dispatch_direct_message(
        self: &Arc<Self>,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        bot: &CrewBotConfig,
        message: DirectBotMessage,
        text: &str,
    ) -> Result<DirectBotMessageResponse> {
        match self.crew.channels.dispatch_bot_delegation_with_origin(
            thread_id,
            profile,
            bot,
            text,
            Vec::new(),
            0,
            DelegationOrigin::Human,
            None,
        ) {
            Ok((task_id, _snap, bots)) => {
                let worker = bots
                    .iter()
                    .find(|b| b.bot_id.eq_ignore_ascii_case(&bot.id))
                    .and_then(|b| b.worker_thread_id.clone());
                let message = self.store.set_direct_bot_message(
                    &message.id,
                    DirectBotMessageStatus::Queued,
                    Some(&task_id),
                    worker.as_deref(),
                    None,
                )?;
                self.kick_channel_drain(profile.project_id.clone());
                Ok(DirectBotMessageResponse {
                    message,
                    replayed: false,
                    delegated_bots: bots,
                })
            }
            Err(err) => self.decline_direct(
                thread_id,
                message,
                &format!(
                    "{}{}",
                    orbyn_contracts::DIRECT_NOT_DISPATCHED_PREFIX,
                    clipped(&err.public_message())
                ),
            ),
        }
    }

    fn decline_direct(
        &self,
        thread_id: &str,
        message: DirectBotMessage,
        reason: &str,
    ) -> Result<DirectBotMessageResponse> {
        let message = self.store.set_direct_bot_message(
            &message.id,
            DirectBotMessageStatus::Declined,
            None,
            None,
            Some(&clipped(reason)),
        )?;
        let bots = self.crew_thread_bots(thread_id)?.bots;
        Ok(DirectBotMessageResponse {
            message,
            replayed: false,
            delegated_bots: bots,
        })
    }
}
