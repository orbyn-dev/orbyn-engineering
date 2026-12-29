use std::sync::MutexGuard;

use orbyn_contracts::{self as wire, ActionKind};
use serde_json::{Value, json};

use super::super::hard::{self, Scene};
use super::super::ledger;
use super::book::{command_named, grants_only_once, shown_flags};
use super::{
    APPROVAL_LIFETIME_SECS, Added, Decision, Failure, HELD_LIFETIME_SECS, Held, HeldBook,
    HeldWaiting, NewHold, SHOWN_MAX, Stage, Taken, bind, lock,
};
use crate::app::Core;
use crate::crew::key_needles;
use crate::crew::lifecycle::is_final;
use crate::error::{CoreError, Result};
use crate::governance::approvals::ActionAsk;
use crate::host::presence::PresenceFor;
use crate::store::{CrewRun, CrewTask};
use crate::util::unix_now;

impl Core {
    pub(in crate::crew::autopilot) fn held_book(&self) -> MutexGuard<'_, HeldBook> {
        lock(&self.crew.autopilot.held)
    }

    /// Records a presence grant for a hold the way the shell would, without the describe step that an unreadable hold refuses, so a
    /// test can reach the checks that come after the grant.
    #[cfg(test)]
    pub(crate) fn held_grant_for_test(&self, id: &str, nonce: &str, now: i64) {
        let held = self.held_book().get(id).cloned().expect("a hold");
        self.presence.put(
            PresenceFor::CrewApproveOnce {
                hold: id.to_owned(),
                thread: held.thread_id,
                task: held.task_id,
                command_sha256: held.bound,
            },
            nonce.to_owned(),
            now,
        );
    }

    pub(in crate::crew::autopilot) fn held_needles(&self, task_id: &str) -> Result<Vec<String>> {
        Ok(self
            .store
            .crew_answer_key(task_id)?
            .map(|key| key_needles(&key))
            .unwrap_or_default())
    }

    /// One ledger row for a hold. A row that cannot be written is logged: the in-memory decision stands, as the hold itself is
    /// not a record.
    fn held_row(&self, held: &Held, kind: &str, extra: &Value) -> Option<i64> {
        let needles = match self.held_needles(&held.task_id) {
            Ok(needles) => needles,
            Err(error) => {
                tracing::warn!(%error, task = %held.task_id, "autopilot could not read answer key for held ledger redaction; skipping row");
                return None;
            }
        };
        let mut body = json!({
            "hold": held.id,
            // A deny or a dismiss has no proof of who sent it, so it says only that the call came from a local caller.
            "decided_by": match kind {
                "held" | "hold_ended" | "hold_used" => "autopilot",
                "denied_by_person" | "dismissed_by_person" => "local_caller",
                _ => "person",
            },
            "bound": format!("hmac-sha256:{}", held.bound),
            "action": { "kind": held.kind, "target": held.shown, "paths": [] },
        });
        // `user` is the person, confirmed in the desktop app; `local_caller` is a local API caller of the service, with no proof of who.
        match kind {
            "approved_once" => body["actor"] = json!("user"),
            "denied_by_person" | "dismissed_by_person" => body["actor"] = json!("local_caller"),
            _ => {}
        }
        if let (Some(into), Some(from)) = (body.as_object_mut(), extra.as_object()) {
            into.extend(from.clone());
        }
        if let Some(guard) = &held.guard {
            body["guard"] = guard.clone();
        }
        match self.store.add_crew_autopilot_event(
            &held.task_id,
            &held.crew_id,
            kind,
            &ledger::safe(&body, &needles),
        ) {
            Ok(row) => Some(row),
            Err(error) => {
                tracing::warn!(%error, "autopilot could not write a ledger row for a held command");
                None
            }
        }
    }

    fn held_ended(&self, ended: Vec<Held>) {
        let changed = !ended.is_empty();
        for held in ended {
            self.held_row(&held, "hold_ended", &json!({ "why": "expired" }));
        }
        if changed {
            self.notify_needs_you_changed();
        }
    }

    /// Holds a chain-denied command for the person, unless it is not a command, was denied by the person a moment ago or this
    /// task holds too many. Returns the hold's id.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn held_make(
        &self,
        task: &CrewTask,
        thread_id: &str,
        ask: &ActionAsk,
        reason: &str,
        needles: &[String],
        now: i64,
    ) -> Option<String> {
        self.held_make_guarded(task, thread_id, ask, reason, needles, None, now)
    }

    /// As [`Self::held_make`], for a command the blast-radius guard held: `guard` is what the ledger rows of the hold say about why.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn held_make_guarded(
        &self,
        task: &CrewTask,
        thread_id: &str,
        ask: &ActionAsk,
        reason: &str,
        needles: &[String],
        guard: Option<&Value>,
        now: i64,
    ) -> Option<String> {
        if ask.kind != ActionKind::Command {
            return None;
        }
        // The row says what runs, not only how the engine named it: the redacted command, the working directory and the flags that
        // change its effect. A newline or an invisible character becomes a visible mark, so the row cannot draw a line of its own or
        // reorder what a person reads.
        let mut text = crate::crew::withhold(&crate::crew::redact(&ask.target), needles);
        text.push_str(&crate::crew::withhold(
            &crate::crew::redact(&shown_flags(&ask.detail)),
            needles,
        ));
        let text = super::super::presence::plain(&text);
        // A hold is approved once only when the person can read all of what would run and the engine's own request names it: a
        // target that fell back to a reason or a title, or one too long to show whole, is held for a deny or a dismiss and nothing
        // else.
        let readable_by_length = text.chars().count() <= SHOWN_MAX;
        let mut shown: String = text.chars().take(SHOWN_MAX).collect();
        // The same last check as a ledger row: what is shown holds no secret and no key text, or nothing is shown and nothing can
        // be approved.
        let shown_value = json!(shown);
        let readable = readable_by_length
            && command_named(&ask.detail, &ask.target)
            && grants_only_once(&ask.detail)
            && crate::crew::refuse_secret(&shown_value).is_ok()
            && crate::crew::refuse_leak(&shown_value, needles).is_ok();
        if !readable && !shown.is_empty() && crate::crew::refuse_secret(&shown_value).is_err() {
            shown = "No command can be shown.".to_owned();
        }
        let new = NewHold {
            task_id: task.id.clone(),
            crew_id: task.crew_id.clone(),
            thread_id: thread_id.to_owned(),
            ask: ask.clone(),
            shown,
            readable,
            reason: super::super::presence::plain(&ledger::shown(reason, needles)),
            guard: guard.cloned(),
        };
        let (added, ended) = {
            let mut book = self.held_book();
            let ended = book.sweep(now);
            (book.add(new, now), ended)
        };
        self.held_ended(ended);
        match added {
            Added::New(id) => {
                let held = self.held_book().get(&id).cloned()?;
                self.held_row(
                    &held,
                    "held",
                    &json!({ "reason": held.reason, "readable": held.readable, "expires_in_secs": HELD_LIFETIME_SECS }),
                );
                self.notify_needs_you_changed();
                Some(id)
            }
            Added::Existing(id) => Some(id),
            Added::Denied | Added::Full | Added::Unavailable => None,
        }
    }

    /// Uses the person's approval for this exact request, if there is a live one. The caller has already checked the
    /// always-denied list for this request.
    pub(in crate::crew::autopilot) fn held_take(
        &self,
        task: &CrewTask,
        thread_id: &str,
        ask: &ActionAsk,
        current: &[String],
        now: i64,
    ) -> Option<Taken> {
        let bound = bind(&task.id, thread_id, ask)?;
        let (taken, ended) = {
            let mut book = self.held_book();
            let ended = book.sweep(now);
            let agree = book.targets_agree(&task.id, thread_id, &bound, current, now);
            (
                agree
                    .then(|| book.take(&task.id, thread_id, &bound, now))
                    .flatten(),
                ended,
            )
        };
        self.held_ended(ended);
        let held = taken?;
        self.held_row(&held, "hold_used", &json!({ "used": true }));
        Some(Taken {
            id: held.id,
            guard: held.guard,
        })
    }

    /// Holds still open or decided lately, newest first. A hold whose task has ended is closed here.
    pub fn autopilot_held(&self) -> Result<wire::AutopilotHeldList> {
        self.autopilot_held_at(unix_now())
    }

    /// The holds still waiting for the person, for the one needs-you field. A snapshot of the in-memory book: it sweeps
    /// nothing, and a hold past its deadline is no longer a wait even before a sweep closes it. A hold whose worker's task
    /// is over is not a wait either — the task ended and the approve path would close the hold as over — even though the
    /// hold stays in the book until its deadline or the next sweep. The live-worker check reads the store, so it runs
    /// outside the book's borrow, as `held_sweep` does.
    pub(crate) fn held_waiting(&self, now: i64) -> Vec<HeldWaiting> {
        let open: Vec<(HeldWaiting, String)> = self
            .held_book()
            .items
            .iter()
            .filter(|item| item.stage == Stage::Held && item.deadline > now)
            .map(|item| {
                (
                    HeldWaiting {
                        id: item.id.clone(),
                        task_id: item.task_id.clone(),
                        crew_id: item.crew_id.clone(),
                        held_at: item.held_at,
                    },
                    item.thread_id.clone(),
                )
            })
            .collect();
        open.into_iter()
            .filter(|(waiting, thread)| match self.live_worker(thread) {
                Ok(Some((task, _))) => task.id == waiting.task_id,
                Ok(None) => false,
                Err(_) => true,
            })
            .map(|(waiting, _)| waiting)
            .collect()
    }

    pub(crate) fn autopilot_held_at(&self, now: i64) -> Result<wire::AutopilotHeldList> {
        self.crew_preview_only()?;
        self.held_sweep(now);
        let items = self
            .held_book()
            .items
            .iter()
            .rev()
            .map(|i| HeldBook::view(i, now))
            .collect();
        Ok(wire::AutopilotHeldList {
            items,
            hold_secs: u32::try_from(HELD_LIFETIME_SECS).unwrap_or(0),
            approval_secs: u32::try_from(APPROVAL_LIFETIME_SECS).unwrap_or(0),
        })
    }

    /// Ends what ran out of time, and every open hold or approval whose worker's task is over.
    pub(in crate::crew::autopilot) fn held_sweep(&self, now: i64) {
        let ended = self.held_book().sweep(now);
        self.held_ended(ended);
        let open: Vec<(String, String)> = self
            .held_book()
            .items
            .iter()
            .filter(|i| matches!(i.stage, Stage::Held | Stage::Approved))
            .map(|i| (i.id.clone(), i.thread_id.clone()))
            .collect();
        for (id, thread) in open {
            match self.live_worker(&thread) {
                Ok(None) => self.held_ended_by_task(&id),
                Ok(Some(_)) => {}
                Err(error) => tracing::warn!(
                    %error,
                    hold = %id,
                    thread = %thread,
                    "could not verify whether held worker task is still live; keeping hold open"
                ),
            }
        }
    }

    pub(in crate::crew::autopilot) fn held_ended_by_task(&self, id: &str) {
        let closed = {
            let mut book = self.held_book();
            let Some(item) = book.items.iter_mut().find(|i| i.id == id) else {
                return;
            };
            if !matches!(item.stage, Stage::Held | Stage::Approved) {
                return;
            }
            item.stage = Stage::Expired;
            item.ask = None;
            item.clone()
        };
        self.held_row(&closed, "hold_ended", &json!({ "why": "task_ended" }));
        self.notify_needs_you_changed();
    }

    /// The task and run of a worker thread that is still running a task.
    pub(in crate::crew::autopilot) fn live_worker(
        &self,
        thread_id: &str,
    ) -> Result<Option<(CrewTask, CrewRun)>> {
        Ok(self
            .store
            .crew_task_for_worker(thread_id)?
            .filter(|(task, _)| !is_final(&task.state)))
    }

    fn held_failure(failure: Failure) -> CoreError {
        match failure {
            Failure::Unknown => CoreError::NotFound("held command".into()),
            Failure::Over => CoreError::Gone(
                "This command is no longer held: its time ran out or its task ended.".into(),
            ),
            Failure::Decided(stage) => CoreError::InvalidTransition {
                from: stage.name().into(),
                to: "decided".into(),
            },
        }
    }

    /// Approves one held command, once. Only a person's action: the call needs the nonce the desktop app recorded when the
    /// person clicked Approve in its own dialog for this hold, as the hold stands now (see [`PresenceFor`]), and nothing else in
    /// the core calls it. It checks, in this order: that a desktop shell exists, the grant (without using it), that the hold is
    /// open, that its task is still running, that the command can be read whole, and the always-denied list again, now; then uses
    /// the grant up and decides, once. A refusal at any step leaves the grant as it was.
    pub async fn autopilot_approve_once(
        &self,
        id: &str,
        nonce: Option<&str>,
    ) -> Result<wire::AutopilotHeld> {
        self.autopilot_approve_once_at(id, nonce, unix_now()).await
    }

    pub(crate) async fn autopilot_approve_once_at(
        &self,
        id: &str,
        nonce: Option<&str>,
        now: i64,
    ) -> Result<wire::AutopilotHeld> {
        self.crew_preview_only()?;
        super::super::merge::valid_id(id)?;
        if !self.shell.attached() {
            return Err(CoreError::DesktopRequired);
        }
        self.held_sweep(now);
        // A hold that is not there has no grant, so it answers as a missing grant does.
        let seen = self.held_book().get(id).cloned();
        let want = |held: Option<&Held>| PresenceFor::CrewApproveOnce {
            hold: id.to_owned(),
            thread: held.map(|h| h.thread_id.clone()).unwrap_or_default(),
            task: held.map(|h| h.task_id.clone()).unwrap_or_default(),
            command_sha256: held.map(|h| h.bound.clone()).unwrap_or_default(),
        };
        if !self
            .presence
            .confirmed_for(&want(seen.as_ref()), nonce, now)
        {
            return Err(CoreError::PresenceRequired);
        }
        let held = self.held_book().open(id).map_err(Self::held_failure)?;
        let Some((task, run)) = self
            .live_worker(&held.thread_id)?
            .filter(|(t, _)| t.id == held.task_id)
        else {
            self.held_ended_by_task(id);
            return Err(Self::held_failure(Failure::Over));
        };
        if !held.readable {
            return Err(CoreError::Invalid(
                "This command cannot be shown whole, so it cannot be approved once.".into(),
            ));
        }
        if let Some(refusal) = self.refuse_now(&task, &run, &held).await? {
            let closed = self.held_book().close(id, Stage::Denied);
            if let Some(closed) = closed {
                let mut body = json!({ "decided_by": "hard_rule", "actor": "user", "rule": refusal.id, "name": refusal.rule, "why": "always_denied_at_approval" });
                if let Some(detail) = &refusal.detail {
                    body["detail"] = json!(detail);
                }
                self.held_row(&closed, "denied_by_person", &body);
                self.notify_needs_you_changed();
            }
            return Err(CoreError::PolicyDenied(super::super::review::denied_words(
                refusal.id,
                refusal.rule,
                refusal.detail.as_deref(),
            )));
        }
        if self.targets_changed(&task, &run, &held).await? {
            return Err(CoreError::PolicyDenied(
                "The target changed since this command was held, so it cannot be approved. Ask the worker to run it again."
                    .into(),
            ));
        }
        // The grant is used up here, then the one decision is made: a racing deny or a second approve loses.
        if !self.presence.take(&want(Some(&held)), nonce, now) {
            return Err(CoreError::PresenceRequired);
        }
        let decided = self.held_book().decide(id, now, Stage::Approved);
        let held = decided.map_err(Self::held_failure)?;
        self.held_row(
            &held,
            "approved_once",
            &json!({ "via": "desktop_presence", "expires_in_secs": APPROVAL_LIFETIME_SECS }),
        );
        self.notify_needs_you_changed();
        Ok(HeldBook::view(&held, now))
    }

    /// Whether the guard now resolves the held command to other targets than it did when it was held (a git remote that was pointed
    /// elsewhere, say). A hold the guard did not make never changes.
    async fn targets_changed(&self, task: &CrewTask, run: &CrewRun, held: &Held) -> Result<bool> {
        let Some(then) = held.guard.as_ref().map(|g| g.get("resolved").cloned()) else {
            return Ok(false);
        };
        let (Some(ask), Some(key), Some(worktree)) = (
            held.ask.as_ref(),
            self.store.crew_answer_key(&task.id)?,
            run.worktree.as_deref().map(std::path::PathBuf::from),
        ) else {
            return Err(CoreError::Gone(
                "This command can no longer be checked.".into(),
            ));
        };
        let ground =
            super::super::review::Ground::read(self, &worktree, run.base_commit.as_deref()).await;
        let scene: Scene<'_> = ground.scene(&key.protected_paths);
        let ctx = hard::context(ask.kind, &ask.target, &ask.paths, &scene);
        let now: Vec<String> = self
            .guard_of(&ctx, &worktree)
            .await?
            .map(|g| g.resolved)
            .unwrap_or_default();
        Ok(then != Some(json!(now)))
    }

    /// The always-denied list, against the exact request, as it stands now.
    async fn refuse_now(
        &self,
        task: &CrewTask,
        run: &CrewRun,
        held: &Held,
    ) -> Result<Option<hard::Refusal>> {
        let (Some(ask), Some(key), Some(worktree)) = (
            held.ask.as_ref(),
            self.store.crew_answer_key(&task.id)?,
            run.worktree.as_deref().map(std::path::PathBuf::from),
        ) else {
            return Err(CoreError::Gone(
                "This command can no longer be checked.".into(),
            ));
        };
        let ground =
            super::super::review::Ground::read(self, &worktree, run.base_commit.as_deref()).await;
        let scene: Scene<'_> = ground.scene(&key.protected_paths);
        Ok(hard::refuse(ask.kind, &ask.target, &ask.paths, &scene))
    }

    /// Denies a held command: the worker is not told to retry, and the same command is not held again for the rest of the hold's
    /// time. No password: it only ever refuses.
    pub fn autopilot_deny_held(&self, id: &str) -> Result<wire::AutopilotHeld> {
        self.decide_held(id, Decision::Deny, unix_now())
    }

    /// Dismisses a held command from the list without a decision. A retry may be held again.
    pub fn autopilot_dismiss_held(&self, id: &str) -> Result<wire::AutopilotHeld> {
        self.decide_held(id, Decision::Dismiss, unix_now())
    }

    pub(crate) fn decide_held(
        &self,
        id: &str,
        how: Decision,
        now: i64,
    ) -> Result<wire::AutopilotHeld> {
        self.crew_preview_only()?;
        super::super::merge::valid_id(id)?;
        self.held_sweep(now);
        let (stage, kind) = match how {
            Decision::Deny => (Stage::Denied, "denied_by_person"),
            Decision::Dismiss => (Stage::Dismissed, "dismissed_by_person"),
        };
        let held = self
            .held_book()
            .decide(id, now, stage)
            .map_err(Self::held_failure)?;
        self.held_row(&held, kind, &json!({ "via": "local_session" }));
        self.notify_needs_you_changed();
        Ok(HeldBook::view(&held, now))
    }
}
