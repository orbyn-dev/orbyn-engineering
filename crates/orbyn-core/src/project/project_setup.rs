//! First-turn admission for a worktree's captured setup action. The database owns
//! the fence; the terminal manager owns processes. There are no detached waiters.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::error::{CoreError, Result};
use crate::host::terminal::PtySession;
use crate::store::{SetupState, Store};

/// Immutable preparation input. Runtime authority and current thread preferences
/// stay outside this capture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PreparationCapture {
    pub script: orbyn_contracts::ProjectScript,
    pub prompt: String,
    pub attachments: Vec<String>,
    pub engine: String,
    pub selection: orbyn_contracts::ModelSelection,
}

/// Retry cannot silently substitute a fallback for the saved model. Explicit
/// custom models retain the existing catalog owner's declaration semantics.
pub(crate) fn check_captured_selection(
    store: &Store,
    engine: &str,
    chosen: &orbyn_contracts::ModelSelection,
    catalog: &orbyn_contracts::EngineModels,
) -> Result<()> {
    if catalog.error.is_some() {
        return Err(CoreError::EngineUnavailable(
            "The saved engine could not verify its model selection.".into(),
        ));
    }
    if catalog.source == "engine"
        && !catalog.fallback
        && let Some(model) = &chosen.model
        && !catalog.models.iter().any(|known| &known.id == model)
    {
        let custom = crate::settings::preferences::stored_preference(store, "custom_models", None)?;
        let declared = custom.as_array().is_some_and(|list| {
            list.iter()
                .any(|item| item["engine"] == engine && item["id"] == model.as_str())
        });
        if !declared {
            return Err(CoreError::UnsupportedOption(
                "The saved model is no longer available on its engine.".into(),
            ));
        }
    }
    crate::agents::selection::check(catalog, chosen)
}

impl crate::Core {
    /// The thread's setup action, or `None` when its checkout has none.
    pub fn thread_setup(&self, thread: &str) -> Result<Option<orbyn_contracts::ThreadSetup>> {
        self.store.thread(thread)?;
        self.setups.status(thread)
    }

    /// A receiver that moves each time any thread's setup changes (its record, its terminal's exit, a cancel). A reader asks
    /// `thread_setup` after each move: the value says only that something changed.
    pub fn setup_changes(&self) -> watch::Receiver<u64> {
        self.setups.changes.subscribe()
    }

    /// Stops the thread's setup action and audits that it was asked to.
    pub fn cancel_setup(
        &self,
        thread: &str,
        actor: &str,
    ) -> Result<Option<orbyn_contracts::ThreadSetup>> {
        self.store.thread(thread)?;
        if self.setups.cancel(thread)? {
            self.store.append_audit(&crate::store::AuditRecord {
                actor: actor.to_owned(),
                action: "setup.cancel".into(),
                target: thread.to_owned(),
                decision: None,
                source: "user".into(),
                thread_id: Some(thread.to_owned()),
                run_id: None,
                detail: serde_json::Value::Null,
            })?;
        }
        self.setups.status(thread)
    }

    pub async fn retry_preparation(
        &self,
        thread: &str,
        failed_run: &str,
        actor: &str,
    ) -> Result<orbyn_contracts::Run> {
        let capture = self.store.preparation_capture(thread, failed_run)?;
        self.engines.check_enabled(&capture.engine)?;
        self.engines
            .driver(&capture.engine)?
            .check_launch_available()?;
        let catalog = self.engines.models(&capture.engine, true).await?;
        check_captured_selection(&self.store, &capture.engine, &capture.selection, &catalog)?;
        self.runs
            .retry_preparation(thread, failed_run, actor, &capture, |thread, script| {
                self.start_setup_script(thread, script)
            })
    }
}

pub(crate) struct SetupManager {
    store: Arc<Store>,
    sessions: Mutex<HashMap<String, OwnedSetup>>,
    changes: watch::Sender<u64>,
}

#[derive(Clone)]
struct OwnedSetup {
    terminal_id: String,
    session: Arc<PtySession>,
}

impl SetupManager {
    pub(crate) fn new(store: Arc<Store>) -> Result<Self> {
        store.recover_setups()?;
        let (changes, _) = watch::channel(0);
        Ok(Self {
            store,
            sessions: Mutex::new(HashMap::new()),
            changes,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, OwnedSetup>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn notify(&self) {
        self.changes
            .send_modify(|version| *version = version.wrapping_add(1));
    }

    /// Created before committing the thread, so every later early return records
    /// a failed preparation instead of leaving another caller waiting forever.
    pub(crate) fn registration(&self, thread: &str) -> Registration<'_> {
        Registration {
            manager: self,
            thread: thread.into(),
            armed: true,
        }
    }

    pub(crate) fn launch(
        &self,
        thread: &str,
        spawn: impl FnOnce() -> Result<(String, Arc<PtySession>)>,
    ) -> Result<()> {
        // Cancellation and process creation use the same owner lock. If cancel
        // wins, project code never starts later while the handler is finishing.
        let mut sessions = self.lock();
        let pending = self.store.setup(thread)?.is_some_and(|record| {
            record.owner == self.store.epoch() && matches!(record.state, SetupState::Preparing)
        });
        if !pending {
            return Err(CoreError::StaleOwner);
        }
        let (terminal, session) = spawn()?;
        if let Err(error) = self.store.start_setup(thread, &terminal) {
            session.kill();
            return Err(error);
        }
        let mut exited = session.exited();
        sessions.insert(
            thread.into(),
            OwnedSetup {
                terminal_id: terminal,
                session,
            },
        );
        drop(sessions);
        self.notify();
        // The process ending is a change too (its phase turns to finished and its code appears), though nothing is written for
        // it: tell the readers, so a stream topic need not poll.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let changes = self.changes.clone();
            runtime.spawn(async move {
                while exited.borrow().is_none() {
                    if exited.changed().await.is_err() {
                        break;
                    }
                }
                changes.send_modify(|version| *version = version.wrapping_add(1));
            });
        }
        Ok(())
    }

    pub(crate) fn cancel_run(&self, thread: &str, run: &str) -> Result<()> {
        let mut sessions = self.lock();
        if self.store.cancel_preparation_run(thread, run)? {
            if let Some(owned) = sessions.remove(thread) {
                owned.session.kill();
            }
            drop(sessions);
            self.notify();
        }
        Ok(())
    }

    /// Where the thread's setup stands. An async action's exit is read from its
    /// process; only the waiter of a synchronous action records an exit.
    pub(crate) fn status(&self, thread: &str) -> Result<Option<orbyn_contracts::ThreadSetup>> {
        use orbyn_contracts::SetupPhase;
        let sessions = self.lock();
        let Some(record) = self.store.setup(thread)? else {
            return Ok(None);
        };
        let current = record.owner == self.store.epoch();
        let (phase, exit_code, cancellable) = match &record.state {
            SetupState::Preparing => (SetupPhase::Preparing, None, current),
            SetupState::Running { terminal_id } => {
                let exited = sessions
                    .get(thread)
                    .filter(|owned| &owned.terminal_id == terminal_id)
                    .and_then(|owned| owned.session.exit_code());
                match exited {
                    Some(code) => (SetupPhase::Finished, Some(code), false),
                    None => (SetupPhase::Running, None, current),
                }
            }
            SetupState::Finished { code } => (SetupPhase::Finished, Some(*code), false),
            SetupState::Failed { .. } => (SetupPhase::Stopped, None, false),
        };
        Ok(Some(orbyn_contracts::ThreadSetup {
            name: record.name,
            blocking: record.wait_for_exit,
            phase,
            exit_code,
            terminal_id: record.terminal_id,
            cancellable,
        }))
    }

    /// Stops a setup this service is preparing or running. A synchronous setup
    /// then fails its first turn, which keeps its Retry; an async one stops
    /// without holding the thread. Returns false when there was nothing to stop.
    pub(crate) fn cancel(&self, thread: &str) -> Result<bool> {
        let mut sessions = self.lock();
        let Some(record) = self.store.setup(thread)? else {
            return Err(CoreError::NotFound("setup".into()));
        };
        if record.owner != self.store.epoch() {
            return Ok(false);
        }
        match &record.state {
            SetupState::Preparing => {}
            SetupState::Running { terminal_id } => {
                let exited = sessions
                    .get(thread)
                    .filter(|owned| &owned.terminal_id == terminal_id)
                    .is_some_and(|owned| owned.session.exit_code().is_some());
                if exited {
                    return Ok(false);
                }
            }
            SetupState::Finished { .. } | SetupState::Failed { .. } => return Ok(false),
        }
        self.store.fail_setup(thread)?;
        if let Some(owned) = sessions.remove(thread) {
            owned.session.kill();
        }
        drop(sessions);
        self.notify();
        Ok(true)
    }

    pub(crate) fn fail_preparation(&self, thread: &str, run: &str) {
        if let Err(error) = self.cancel_run(thread, run) {
            tracing::warn!(%error, "could not fail preparation");
        }
    }

    /// The original turn and explicit preparation retries own this fence. An
    /// ordinary later user turn never implicitly reruns project code.
    pub(crate) async fn before_prepared_turn(
        &self,
        thread: &str,
        run: &str,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        if !self.store.owns_preparation(thread, run)? {
            return Ok(true);
        }
        let mut guard = Waiting {
            manager: self,
            thread,
            run,
            armed: true,
        };
        let result = self.wait_for_setup(thread, run, cancel).await;
        if matches!(result, Ok(true)) {
            guard.armed = false;
        }
        result
    }

    async fn wait_for_setup(
        &self,
        thread: &str,
        run: &str,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let mut changes = self.changes.subscribe();
        loop {
            if cancel.is_cancelled() {
                self.cancel_run(thread, run)?;
                return Ok(false);
            }
            let Some(record) = self.store.setup(thread)? else {
                return Ok(true);
            };
            if record.run_id.as_deref().is_some_and(|owner| owner != run) {
                return Err(CoreError::StaleOwner);
            }
            let failed = || {
                CoreError::Invalid(format!(
                    "Setup script {} did not finish successfully.",
                    record.name
                ))
            };
            match record.state {
                SetupState::Finished { code } => {
                    return if !record.wait_for_exit || code == 0 {
                        Ok(true)
                    } else {
                        Err(failed())
                    };
                }
                SetupState::Failed { started } => {
                    return if started && !record.wait_for_exit {
                        Ok(true)
                    } else {
                        Err(failed())
                    };
                }
                SetupState::Preparing | SetupState::Running { .. }
                    if record.owner != self.store.epoch() =>
                {
                    return Err(failed());
                }
                SetupState::Running { terminal_id } => {
                    let owned = self
                        .lock()
                        .get(thread)
                        .filter(|entry| entry.terminal_id == terminal_id)
                        .cloned();
                    if let Some(owned) = owned {
                        let session = owned.session;
                        if !record.wait_for_exit {
                            return Ok(true);
                        }
                        let mut exited = session.exited();
                        loop {
                            let code = *exited.borrow_and_update();
                            if let Some(code) = code {
                                // A cancel that won the race already stopped it.
                                match self.store.finish_owned_setup(
                                    thread,
                                    &owned.terminal_id,
                                    code,
                                ) {
                                    Ok(()) => {}
                                    Err(CoreError::StaleOwner) => return Err(failed()),
                                    Err(error) => return Err(error),
                                }
                                self.lock().remove(thread);
                                return if code == 0 { Ok(true) } else { Err(failed()) };
                            }
                            tokio::select! {
                                () = cancel.cancelled() => {
                                    self.cancel_run(thread, run)?;
                                    return Ok(false);
                                }
                                changed = exited.changed() => {
                                    if changed.is_err() { return Err(failed()); }
                                }
                            }
                        }
                    }
                    // Registration commits before installing its process handle.
                    // The notification after installation closes that small gap.
                }
                SetupState::Preparing => {}
            }
            tokio::select! {
                () = cancel.cancelled() => { self.cancel_run(thread, run)?; return Ok(false); }
                changed = changes.changed() => { if changed.is_err() { return Err(failed()); } }
            }
        }
    }

    pub(crate) fn forget(&self, thread: &str) {
        if let Some(owned) = self.lock().remove(thread) {
            owned.session.kill();
        }
        self.notify();
    }

    /// Called while the Core still owns its data lock. Completed actions survive
    /// a normal restart; unknown or still-running synchronous work stays failed.
    pub(crate) fn shutdown(&self) {
        for (thread, owned) in self.lock().drain() {
            let session = owned.session;
            let result = if let Some(code) = session.exit_code() {
                self.store
                    .finish_owned_setup(&thread, &owned.terminal_id, code)
            } else {
                self.store.fail_setup(&thread)
            };
            session.kill();
            if let Err(error) = result {
                tracing::warn!(%error, "could not close project setup");
            }
        }
        self.notify();
    }
}

pub(crate) struct Registration<'a> {
    manager: &'a SetupManager,
    thread: String,
    armed: bool,
}

impl Registration<'_> {
    pub(crate) fn complete(mut self) {
        self.armed = false;
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        if self.armed {
            if let Err(error) = self.manager.store.fail_setup(&self.thread) {
                tracing::warn!(%error, "could not close failed setup preparation");
            }
            self.manager.notify();
        }
    }
}

struct Waiting<'a> {
    manager: &'a SetupManager,
    thread: &'a str,
    run: &'a str,
    armed: bool,
}
impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if self.armed
            && let Err(error) = self.manager.cancel_run(self.thread, self.run)
        {
            tracing::warn!(%error, "could not cancel project setup");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        store::{Admission, NewProject, NewSetup, NewThread},
        testing::TempDir,
    };

    fn fixture() -> (TempDir, Arc<Store>, SetupManager, String) {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("state.db"), "fixture").unwrap());
        let project = store
            .add_project(NewProject {
                path: dir.path().to_str().unwrap(),
                name: "Fixture",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "fixture").unwrap();
        let manager = SetupManager::new(store.clone()).unwrap();
        store
            .create_registered_thread(
                "thread",
                NewThread {
                    project_id: project.id,
                    title: "Fixture".into(),
                    engine: "fixture".into(),
                    model: None,
                    cwd: dir.path().to_string_lossy().into_owned(),
                    worktree: None,
                    skill_profile: None,
                    parent_thread_id: None,
                    relation: None,
                    scratch: false,
                },
                Some(&NewSetup {
                    name: "Setup".into(),
                    wait_for_exit: true,
                    script: Some(serde_json::from_value(serde_json::json!({"name":"Setup", "command":"echo setup", "async":false})).unwrap()),
                }),
            )
            .unwrap();
        let run = store
            .admit_run(Admission {
                thread_id: "thread",
                prompt: "First turn",
                actor: "fixture",
            })
            .unwrap();
        (dir, store, manager, run.id)
    }

    #[tokio::test]
    async fn a_cancelled_first_turn_fences_process_creation_before_it_happens() {
        let (_dir, store, manager, run) = fixture();
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(
            !manager
                .before_prepared_turn("thread", &run, &cancelled)
                .await
                .unwrap()
        );
        let invoked = std::cell::Cell::new(false);
        assert!(
            manager
                .launch("thread", || {
                    invoked.set(true);
                    Err(CoreError::Invalid("should not run".into()))
                })
                .is_err()
        );
        assert!(!invoked.get(), "Project code started after cancellation");
        assert!(matches!(
            store.setup("thread").unwrap().unwrap().state,
            SetupState::Failed { started: false }
        ));
    }

    #[test]
    fn stopping_an_admitted_preparation_fences_a_later_spawn() {
        let (_dir, store, manager, run) = fixture();
        manager.cancel_run("thread", &run).unwrap();
        assert!(matches!(
            store.setup("thread").unwrap().unwrap().state,
            SetupState::Failed { started: false }
        ));
        let spawned = std::sync::atomic::AtomicBool::new(false);
        assert!(matches!(
            manager.launch("thread", || {
                spawned.store(true, std::sync::atomic::Ordering::SeqCst);
                unreachable!("a stopped preparation must not spawn")
            }),
            Err(CoreError::StaleOwner)
        ));
        assert!(!spawned.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test]
    async fn an_old_wait_guard_cannot_cancel_a_new_retry_attempt() {
        let (_dir, store, manager, run) = fixture();
        let cancellation = CancellationToken::new();
        let next;
        {
            let waiting = manager.before_prepared_turn("thread", &run, &cancellation);
            tokio::pin!(waiting);
            assert!(futures_util::poll!(&mut waiting).is_pending());
            store.fail_setup("thread").unwrap();
            store
                .finish_run(
                    &run,
                    orbyn_contracts::RunState::Failed,
                    Some("preparation failed"),
                )
                .unwrap();
            let capture = store.preparation_capture("thread", &run).unwrap();
            next = store
                .retry_preparation("thread", &run, "user", &capture)
                .unwrap();
        }
        assert!(matches!(
            store.setup("thread").unwrap().unwrap().state,
            SetupState::Preparing
        ));
        assert!(store.owns_preparation("thread", &next.run.id).unwrap());
    }

    #[tokio::test]
    async fn dropping_preparation_wakes_an_admitted_first_turn_with_failure() {
        let (_dir, _store, manager, run) = fixture();
        let cancel = CancellationToken::new();
        let wait = manager.before_prepared_turn("thread", &run, &cancel);
        tokio::pin!(wait);
        assert!(futures_util::poll!(&mut wait).is_pending());
        drop(manager.registration("thread"));
        assert!(wait.await.is_err());
    }
    #[tokio::test]
    async fn dropping_a_wait_fences_preparation_before_process_creation() {
        let (_dir, store, manager, run) = fixture();
        let cancel = CancellationToken::new();
        {
            let wait = manager.before_prepared_turn("thread", &run, &cancel);
            tokio::pin!(wait);
            assert!(futures_util::poll!(&mut wait).is_pending());
        }
        assert!(matches!(
            store.setup("thread").unwrap().unwrap().state,
            SetupState::Failed { started: false }
        ));
        assert!(
            manager
                .launch("thread", || panic!(
                    "Setup started after its wait was dropped"
                ))
                .is_err()
        );
    }
    #[tokio::test]
    async fn a_later_admission_does_not_change_which_run_owns_preparation() {
        let (_dir, store, manager, run) = fixture();
        store
            .finish_run(&run, orbyn_contracts::RunState::Cancelled, None)
            .unwrap();
        let next = store
            .admit_run(Admission {
                thread_id: "thread",
                prompt: "New turn",
                actor: "user",
            })
            .unwrap();
        assert!(store.owns_preparation("thread", &run).unwrap());
        assert!(!store.owns_preparation("thread", &next.id).unwrap());
        let cancel = CancellationToken::new();
        let wait = manager.before_prepared_turn("thread", &run, &cancel);
        tokio::pin!(wait);
        assert!(futures_util::poll!(&mut wait).is_pending());
        drop(manager.registration("thread"));
        assert!(wait.await.is_err());
    }
}
