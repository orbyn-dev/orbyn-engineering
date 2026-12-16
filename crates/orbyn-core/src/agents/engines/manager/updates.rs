use std::collections::HashSet;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{EngineStatus, EngineUpdateProgress, InstallKind};
use serde_json::json;
use tokio::io::AsyncReadExt;

use super::super::known::known_engine;
use super::super::outcomes::{Attempt, Ran};
use super::super::{EngineManager, install, lock, maintenance, outcomes, strip_escapes};
use crate::agents::driver::{EngineDriver, UpdatePlan};
use crate::error::{CoreError, Result};
use crate::host::process::{ManagedChild, engine_command, resolve};
use crate::store::AuditRecord;
use crate::util::tail;

pub const UPDATE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// The longest installer line sent as progress, in characters.
const PROGRESS_LINE: usize = 500;

impl EngineManager {
    /// Each step of every update from now on: the installer's command, the lines
    /// it prints, then how it ended.
    pub fn update_events(&self) -> tokio::sync::broadcast::Receiver<EngineUpdateProgress> {
        self.progress.subscribe()
    }

    /// One lock per installer or agent, so two installs of the same thing never overlap.
    pub(crate) fn installer_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.installer_locks)
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    pub(crate) fn emit(&self, event: EngineUpdateProgress) {
        // No listener is not an error: progress is only for whoever is watching.
        let _ = self.progress.send(event);
    }

    /// Updates an engine through its owning installer, then verifies by probing.
    pub async fn update(&self, id: &str, actor: &str) -> Result<EngineStatus> {
        self.update_to(id, actor, None).await
    }

    /// Updates, one at a time, every engine reporting a newer version that an owning
    /// installer can update. Instances and engines sharing one binary update once, and
    /// an engine with a signed warning is left to its recommended install. Each one
    /// goes through `update`, so a busy engine or a failed installer is reported and
    /// the rest still run.
    pub async fn update_all(
        &self,
        actor: &str,
    ) -> Result<Vec<orbyn_contracts::EngineUpdateOutcome>> {
        let mut binaries = std::collections::HashSet::new();
        let mut outcomes = Vec::new();
        for status in self.statuses(true).await? {
            if !wants_update(&status) {
                continue;
            }
            if let Some(path) = &status.path
                && !binaries.insert(path.clone())
            {
                continue;
            }
            let outcome = match self.update(&status.id, actor).await {
                Ok(after) => orbyn_contracts::EngineUpdateOutcome {
                    id: status.id,
                    name: status.name,
                    version: after.version,
                    error: None,
                },
                Err(error) => orbyn_contracts::EngineUpdateOutcome {
                    id: status.id,
                    name: status.name,
                    version: None,
                    error: Some(error.to_string()),
                },
            };
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    /// Installs the version the signed manifest recommends, through the installer
    /// that owns the binary. Refused when the manifest recommends nothing, when
    /// that installer cannot install one exact version, or while a run is active.
    pub async fn install_recommended(&self, id: &str, actor: &str) -> Result<EngineStatus> {
        let driver = self.driver(id)?;
        let recommended = self.manifest.recommended(&driver.family()).ok_or_else(|| {
            CoreError::UpdateUnavailable(format!("No recommended version is recorded for {id}."))
        })?;
        self.update_to(id, actor, Some(&recommended)).await
    }

    async fn update_to(
        &self,
        id: &str,
        actor: &str,
        version: Option<&str>,
    ) -> Result<EngineStatus> {
        let driver = self.driver(id)?;
        let before = driver.probe().await;
        let resolved = maintenance::resolve_provider(
            &driver.family(),
            &before,
            driver.update_plan(&before).await,
        )
        .await;
        let env_overrides = resolved.env_overrides;
        let manual_hint = resolved.manual_hint.or_else(|| driver.manual_hint());
        let plan = resolved.plan.ok_or_else(|| {
            CoreError::UpdateUnavailable(manual_hint.clone().unwrap_or_else(|| {
                "Orbyn cannot prove which installer owns this engine.".to_owned()
            }))
        })?;
        let plan = match version {
            None => plan,
            Some(version) => {
                if self.manifest.recommended(&driver.family()).as_deref() != Some(version) {
                    return Err(CoreError::Invalid(format!(
                        "{version} is not the recommended version for {id}."
                    )));
                }
                if before.version.as_deref() == Some(version) {
                    return Err(CoreError::UpdateUnavailable(format!(
                        "{id} is already on {version}."
                    )));
                }
                maintenance::pinned(&plan, version).ok_or_else(|| {
                    CoreError::UpdateUnavailable(manual_hint.clone().unwrap_or_else(|| {
                        "Orbyn cannot prove which installer owns this engine.".to_owned()
                    }))
                })?
            }
        };
        let _marker = self.begin_update(id)?;
        let installer_lock = {
            let mut locks = lock(&self.installer_locks);
            locks.entry(plan.lock_key.clone()).or_default().clone()
        };
        let _installer = installer_lock.lock().await;
        self.emit(EngineUpdateProgress::Started {
            engine: id.to_owned(),
            command: outcomes::hide(&plan.display()),
        });
        let attempt = Attempt::begin(
            id,
            if version.is_some() {
                InstallKind::Install
            } else {
                InstallKind::Update
            },
            Some(&plan.display()),
            before.version.clone(),
        );
        let mut finish = Finish {
            engines: self,
            id: id.to_owned(),
            attempt: Some(attempt),
            sent: false,
        };
        let mut ran = Ran::default();
        let result = self
            .apply_update(
                id,
                driver.as_ref(),
                &plan,
                &env_overrides,
                before.version,
                actor,
                &mut ran,
            )
            .await;
        finish.sent = true;
        if let Some(attempt) = finish.attempt.take() {
            self.keep_outcome(&attempt.finish(
                &ran,
                result.as_ref().err(),
                result.as_ref().ok().and_then(|after| after.version.clone()),
            ));
        }
        self.emit(EngineUpdateProgress::Finished {
            engine: id.to_owned(),
            version: result.as_ref().ok().and_then(|after| after.version.clone()),
            error: result
                .as_ref()
                .err()
                .map(|error| outcomes::hide(&error.to_string())),
        });
        result
    }

    /// Runs the installer and checks what it did. The caller holds the update marker
    /// and the installer lock.
    #[allow(clippy::too_many_arguments)]
    async fn apply_update(
        &self,
        id: &str,
        driver: &dyn EngineDriver,
        plan: &UpdatePlan,
        env_overrides: &[(String, Option<String>)],
        before: Option<String>,
        actor: &str,
        ran: &mut Ran,
    ) -> Result<EngineStatus> {
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "engine.update".into(),
            target: outcomes::hide(&plan.display()),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: json!({ "engine": id, "from": before }),
        })?;
        let result = self.run_update(id, plan, env_overrides, ran).await;
        let after = driver.probe().await;
        self.store.append_audit(&AuditRecord {
            actor: "system:update".into(),
            action: "engine.update.result".into(),
            target: id.to_owned(),
            decision: None,
            source: "system".into(),
            thread_id: None,
            run_id: None,
            detail: json!({
                "ok": result.is_ok(),
                "from": before,
                "to": after.version,
                // The audit log is read back too, so it holds the same hidden text.
                "output": outcomes::hide(
                    &result.as_ref().map_or_else(|error| error.to_string(), Clone::clone),
                ),
            }),
        })?;
        result?;
        if after.version.is_none() {
            return Err(CoreError::UpdateFailed(
                "The update ran, but the engine no longer reports a version.".into(),
            ));
        }
        // An installer's exit code says it finished, not that anything changed.
        if after.version == before {
            self.invalidate().await;
            return Err(CoreError::UpdateFailed(format!(
                "The update ran, but this is still version {}.",
                after.version.unwrap_or_default()
            )));
        }
        self.invalidate().await;
        // Instances may share the installation, so every engine's list is read again.
        self.model_reads.invalidate_all();
        self.model_reads.announce("models");
        self.status(id).await
    }

    /// Instances may share the installation being updated. Admission holds this
    /// same lock through its durable write, so either the run or update wins.
    pub(in crate::agents::engines) fn begin_update(&self, id: &str) -> Result<UpdateMarker<'_>> {
        let mut updating = lock(&self.updating);
        let operations = lock(&self.native_operations);
        if updating.contains(id)
            || !operations.is_empty()
            || *lock(&self.warming) > 0
            || !self.store.active_runs()?.is_empty()
        {
            return Err(CoreError::EngineBusy(id.to_owned()));
        }
        updating.insert(id.to_owned());
        // Instances can share the binary, and Windows cannot replace a running one.
        let warm = std::mem::take(&mut *lock(&self.warm));
        drop(warm);
        self.changes.send_modify(|count| *count += 1);
        Ok(UpdateMarker {
            set: &self.updating,
            changes: &self.changes,
            id: id.to_owned(),
        })
    }

    /// Installs a missing engine using its official non-interactive installer, then
    /// re-probes immediately so newly installed engines become available.
    pub async fn install_engine(&self, id: &str, actor: &str) -> Result<EngineStatus> {
        if known_engine(id).is_some() && self.known_engine_for(id).is_none() {
            return Err(CoreError::UpdateUnavailable(format!(
                "{id} is not available in this configuration."
            )));
        }
        self.install_with_plan(id, actor, install::install_plan(id))
            .await
    }

    pub(crate) async fn install_with_plan(
        &self,
        id: &str,
        actor: &str,
        plan: Option<install::InstallPlan>,
    ) -> Result<EngineStatus> {
        let plan = plan.ok_or_else(|| {
            CoreError::UpdateUnavailable(format!(
                "No automatic installer is available for {id} on this platform."
            ))
        })?;
        let _marker = self.begin_update(id)?;
        let installer_lock = self.installer_lock(&plan.lock_key);
        let _installer = installer_lock.lock().await;
        self.emit(EngineUpdateProgress::Started {
            engine: id.to_owned(),
            command: outcomes::hide(&plan.display_command),
        });
        let attempt = Attempt::begin(id, InstallKind::Install, Some(&plan.display_command), None);
        let mut finish = Finish {
            engines: self,
            id: id.to_owned(),
            attempt: Some(attempt),
            sent: false,
        };
        let mut ran = Ran::default();
        let result = self.apply_install(id, &plan, actor, &mut ran).await;
        finish.sent = true;
        if let Some(attempt) = finish.attempt.take() {
            self.keep_outcome(&attempt.finish(
                &ran,
                result.as_ref().err(),
                result.as_ref().ok().and_then(|after| after.version.clone()),
            ));
        }
        self.emit(EngineUpdateProgress::Finished {
            engine: id.to_owned(),
            version: result.as_ref().ok().and_then(|after| after.version.clone()),
            error: result
                .as_ref()
                .err()
                .map(|error| outcomes::hide(&error.to_string())),
        });
        result
    }

    /// Runs the install command, records its audit rows, and immediately re-probes
    /// so newly installed known engines are discovered.
    async fn apply_install(
        &self,
        id: &str,
        plan: &install::InstallPlan,
        actor: &str,
        ran: &mut Ran,
    ) -> Result<EngineStatus> {
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "engine.install".into(),
            target: outcomes::hide(&plan.display_command),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: json!({ "engine": id }),
        })?;
        let result = self
            .run_plan_command(id, &plan.program, &plan.args, &[], "install", ran)
            .await;
        let outcome = match result {
            Ok(output) => {
                self.invalidate().await;
                match self.statuses(true).await {
                    Ok(statuses) => match statuses
                        .into_iter()
                        .find(|status| status.id == id && status.installed)
                    {
                        Some(mut status) => {
                            status.updating = false;
                            Ok((status, output))
                        }
                        None => Err(CoreError::UpdateFailed(format!(
                            "The install ran, but {id} was not found."
                        ))),
                    },
                    Err(error) => Err(error),
                }
            }
            Err(error) => Err(error),
        };
        self.store.append_audit(&AuditRecord {
            actor: "system:install".into(),
            action: "engine.install.result".into(),
            target: id.to_owned(),
            decision: None,
            source: "system".into(),
            thread_id: None,
            run_id: None,
            detail: json!({
                "ok": outcome.is_ok(),
                "to": outcome
                    .as_ref()
                    .ok()
                    .and_then(|(status, _)| status.version.as_deref()),
                "output": outcomes::hide(&outcome.as_ref().map_or_else(
                    |error| error.to_string(),
                    |(_, output)| output.clone(),
                )),
            }),
        })?;
        outcome.map(|(status, _)| status)
    }

    /// Runs the installer to the end, sending each line it prints as progress. It is
    /// never stopped partway by a person: that could leave a half-written engine.
    async fn run_update(
        &self,
        id: &str,
        plan: &UpdatePlan,
        env_overrides: &[(String, Option<String>)],
        ran: &mut Ran,
    ) -> Result<String> {
        self.run_plan_command(id, &plan.program, &plan.args, env_overrides, "update", ran)
            .await
    }

    async fn run_plan_command(
        &self,
        id: &str,
        program: &str,
        args: &[String],
        env_overrides: &[(String, Option<String>)],
        verb: &str,
        ran: &mut Ran,
    ) -> Result<String> {
        let command = resolve(program)
            .ok_or_else(|| CoreError::UpdateFailed(format!("{program} was not found.")))?;
        let args: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
        let mut builder = engine_command(&command, &args, &std::env::temp_dir());
        for (key, value) in env_overrides {
            match value {
                Some(val) => {
                    builder.env(key, val);
                }
                None => {
                    builder.env_remove(key);
                    for (existing_key, _) in std::env::vars_os() {
                        if existing_key.to_string_lossy().eq_ignore_ascii_case(key) {
                            builder.env_remove(&existing_key);
                        }
                    }
                }
            }
        }
        builder.stdin(Stdio::null());
        let mut child = ManagedChild::spawn(builder)?;
        let mut stdout = child.child_mut().stdout.take();
        let mut stderr = child.child_mut().stderr.take();
        // Kept outside the timed block, so a timeout still leaves what the installer printed.
        let mut out = Vec::new();
        let mut err = Vec::new();
        let outcome = tokio::time::timeout(self.config.update_timeout, async {
            let progress = |line: String| {
                self.emit(EngineUpdateProgress::Output {
                    engine: id.to_owned(),
                    line: outcomes::hide(&line),
                });
            };
            let (_, _, status) = tokio::join!(
                read_lines(stdout.as_mut(), &mut out, progress),
                read_lines(stderr.as_mut(), &mut err, progress),
                child.wait()
            );
            status
        })
        .await;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        );
        ran.output = tail(&text, 4096);
        let Ok(status) = outcome else {
            return Err(CoreError::UpdateFailed(format!(
                "The {verb} did not finish in time and was stopped."
            )));
        };
        ran.exit = status
            .as_ref()
            .ok()
            .and_then(std::process::ExitStatus::code);
        match status {
            Ok(status) if status.success() => Ok(tail(&text, 4096)),
            _ => {
                ran.failed = true;
                // Hidden at the source: this text reaches the error body, the audit row and the stream.
                Err(CoreError::UpdateFailed(outcomes::hide(&tail(&text, 1024))))
            }
        }
    }
}

/// Reads to the end, keeping every byte, and hands over each line as it finishes.
/// A carriage return ends a line too, because progress bars redraw with one.
async fn read_lines(
    source: Option<&mut (impl tokio::io::AsyncRead + Unpin)>,
    into: &mut Vec<u8>,
    line: impl Fn(String),
) {
    let Some(source) = source else { return };
    let mut chunk = [0u8; 4096];
    let mut start = into.len();
    loop {
        let read = match source.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        into.extend_from_slice(&chunk[..read]);
        while let Some(end) = into[start..]
            .iter()
            .position(|byte| *byte == b'\n' || *byte == b'\r')
        {
            send_line(&into[start..start + end], &line);
            start += end + 1;
        }
    }
    send_line(&into[start..], &line);
}

/// One printable line, without colour codes or other control characters, cut to
/// `PROGRESS_LINE` characters. Blank lines are skipped.
fn send_line(bytes: &[u8], line: &impl Fn(String)) {
    let text = strip_escapes(&String::from_utf8_lossy(bytes));
    let text = text.trim();
    if !text.is_empty() {
        line(text.chars().take(PROGRESS_LINE).collect());
    }
}

/// Sends `finished` for an update dropped before it ended, so no listener is left
/// showing it as running.
pub(crate) struct Finish<'a> {
    pub(crate) engines: &'a EngineManager,
    pub(crate) id: String,
    pub(crate) attempt: Option<Attempt>,
    pub(crate) sent: bool,
}

impl Drop for Finish<'_> {
    fn drop(&mut self) {
        if !self.sent {
            if let Some(attempt) = self.attempt.take() {
                let error = CoreError::UpdateFailed("It stopped before it finished.".into());
                self.engines
                    .keep_outcome(&attempt.finish(&Ran::default(), Some(&error), None));
            }
            self.engines.emit(EngineUpdateProgress::Finished {
                engine: std::mem::take(&mut self.id),
                version: None,
                error: Some("It stopped before it finished.".into()),
            });
        }
    }
}

pub(in crate::agents::engines) struct UpdateMarker<'a> {
    set: &'a Mutex<HashSet<String>>,
    changes: &'a tokio::sync::watch::Sender<u64>,
    id: String,
}

impl Drop for UpdateMarker<'_> {
    fn drop(&mut self) {
        lock(self.set).remove(&self.id);
        self.changes.send_modify(|count| *count += 1);
    }
}

/// An engine `update_all` takes: not an instance, with an update an owning installer
/// can run, a newer version than the installed one, and no signed warning.
pub(in crate::agents::engines) fn wants_update(status: &EngineStatus) -> bool {
    status.instance_of.is_none()
        && status.update_command.is_some()
        && status.compatibility.is_none()
        && status
            .latest
            .as_deref()
            .is_some_and(|latest| status.version.as_deref() != Some(latest))
}
