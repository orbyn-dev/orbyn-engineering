//! Native Claude CLI rewind and fork: the rewind point waits on the driver until the
//! next resume carries it as `--resume-session-at`, and a fork asks the CLI itself for
//! a new session with `--resume <id> --fork-session`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::ClaudeDriver;
use crate::agents::claude_history;
use crate::agents::driver::ProbeDir;
use crate::agents::driver::pipes::{
    EngineProcess, exit_message, resolve_engine, spawn_engine_with,
};
use crate::error::{CoreError, Result};
use crate::util::write_private;

/// Rewind points noted by `revert_session` and waiting for the session's next resume.
static PENDING_RESUME: LazyLock<Mutex<HashMap<(String, String), String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[cfg(test)]
pub(crate) fn pending_resume_at_for_test(instance_id: &str, session: &str) -> Option<String> {
    PENDING_RESUME
        .lock()
        .ok()?
        .get(&(instance_id.to_owned(), session.to_owned()))
        .cloned()
}

const FORK_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_FORK_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;

fn valid_session_id(session: &str) -> bool {
    !session.is_empty()
        && session.len() <= 128
        && session
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl ClaudeDriver {
    fn resume_key(&self, session: &str) -> (String, String) {
        (self.instance_id().to_owned(), session.to_owned())
    }

    pub(super) fn peek_resume_at(&self, session: Option<&str>) -> Option<String> {
        let session = session?;
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&self.resume_key(session))
            .cloned()
    }

    pub(super) fn take_resume_at(&self, session: &str) -> Option<String> {
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.resume_key(session))
            .filter(|at| claude_history::valid_uuid(at))
    }

    pub(super) fn note_resume_at(&self, session: &str, at: &str) -> Result<()> {
        if !claude_history::valid_uuid(at) {
            return Err(CoreError::Invalid(
                "A Claude rewind needs a message id.".into(),
            ));
        }
        PENDING_RESUME
            .lock()
            .map_err(|_| CoreError::Internal("The rewind point store is unavailable.".into()))?
            .insert(self.resume_key(session), at.to_owned());
        Ok(())
    }

    pub(super) fn clear_resume_at(&self) {
        let instance = self.instance_id().to_owned();
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(point_instance, _), _| *point_instance != instance);
    }

    pub(super) fn clear_resume_at_except(&self, session: &str) {
        let instance = self.instance_id().to_owned();
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(point_instance, point_session), _| {
                *point_instance != instance || point_session == session
            });
    }

    pub(super) fn forget_resume_at(&self, session: &str) {
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.resume_key(session));
    }

    fn projects_root(&self) -> Option<PathBuf> {
        super::account::env::resolve_config_dir(self.config_dir.as_deref())
            .map(|dir| dir.join("projects"))
    }

    pub(super) fn revert_cli(
        &self,
        cwd: &Path,
        session: &str,
        before_turn: &str,
    ) -> Result<Option<String>> {
        let configured_projects = self.projects_root();
        let at = match configured_projects.as_deref() {
            Some(root) => claude_history::resume_point_in(root, session, before_turn, Some(cwd))?,
            None => claude_history::resume_point(session, before_turn, Some(cwd))?,
        };
        self.note_resume_at(session, &at)?;
        let rollback_root = configured_projects
            .or_else(|| crate::agents::usage::history_root(crate::agents::usage::Engine::Claude));
        if let Some(root) = rollback_root {
            let _ = super::parity::memory_rollback::rollback_auto_memory(
                &root,
                session,
                Some(cwd),
                &at,
            );
        }
        Ok(None)
    }

    pub(super) async fn fork_cli(
        &self,
        cwd: &Path,
        session: &str,
        at_turn: Option<&str>,
    ) -> Result<Option<String>> {
        if !valid_session_id(session) {
            return Err(CoreError::Invalid(
                "That is not a Claude session id.".into(),
            ));
        }
        if let Some(at) = at_turn {
            if !claude_history::valid_uuid(at) {
                return Err(CoreError::Invalid("That is not a Claude prompt id.".into()));
            }
            // The stored turn is the prompt message, while Claude's --resume-session-at
            // names the last message included. Mapping one to the turn's closing entry is
            // not implemented yet, so an at-turn fork stays a handoff rather than dropping
            // the boundary answer and its tools.
            return Ok(None);
        }
        let mut args: Vec<OsString> = vec![
            "-p".into(),
            "--resume".into(),
            session.into(),
            "--fork-session".into(),
        ];
        let dir = ProbeDir::new()?;
        let settings = dir.path().join("settings.json");
        let mcp = dir.path().join("mcp.json");
        write_private(&settings, br#"{"disableAllHooks":true}"#)?;
        write_private(&mcp, br#"{"mcpServers":{}}"#)?;
        args.extend(
            [
                "--output-format",
                "json",
                "--strict-mcp-config",
                "--mcp-config",
            ]
            .into_iter()
            .map(OsString::from),
        );
        args.push(mcp.into_os_string());
        args.extend(["--settings"].into_iter().map(OsString::from));
        args.push(settings.into_os_string());
        args.extend(
            ["--permission-mode", "default", "--no-chrome"]
                .into_iter()
                .map(OsString::from),
        );
        let command = resolve_engine(&self.program)?;
        let env = self.control_env();
        let env_refs: Vec<(&str, &str)> = env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let process = spawn_engine_with(&command, &args, cwd, &env_refs)?;
        let EngineProcess {
            mut child,
            mut stdin,
            stdout,
            stderr,
        } = process;
        let mut output = Vec::new();
        let work = async {
            stdin.write_all(b"/context\n").await?;
            drop(stdin);
            stdout
                .take(MAX_FORK_OUTPUT_BYTES + 1)
                .read_to_end(&mut output)
                .await?;
            let status = child.wait().await?;
            Ok::<_, std::io::Error>(status)
        };
        let status = tokio::time::timeout(FORK_TIMEOUT, work)
            .await
            .map_err(|_| {
                CoreError::EngineUnavailable("Claude did not fork the session in time.".into())
            })?
            .map_err(|error| {
                CoreError::EngineUnavailable(format!("Claude could not fork the session: {error}"))
            })?;
        stderr.drained().await;
        if output.len() as u64 > MAX_FORK_OUTPUT_BYTES {
            return Err(CoreError::EngineUnavailable(
                "Claude returned too much output while forking the session.".into(),
            ));
        }
        if !status.success() {
            return Err(CoreError::EngineUnavailable(
                exit_message(Some(status), &stderr).await,
            ));
        }
        let reply: Value = serde_json::from_slice(&output).map_err(|_| {
            CoreError::EngineUnavailable("Claude returned an unreadable fork reply.".into())
        })?;
        let forked = reply
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|id| claude_history::valid_uuid(id))
            .ok_or_else(|| {
                CoreError::EngineUnavailable("Claude did not return a forked session id.".into())
            })?;
        if forked == session {
            return Err(CoreError::EngineUnavailable(
                "Claude returned the source session instead of a fork.".into(),
            ));
        }
        Ok(Some(forked.to_owned()))
    }
}
