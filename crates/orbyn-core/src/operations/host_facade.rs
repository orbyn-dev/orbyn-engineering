//! `Core` facade methods bridging `app::Core` with `host::ide`, `host::shell`, and `host::blocks`.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    IdeOpenFileRequest, IdeSelectionHandoff, IdeStatus, RunState, SetIdeMode, ShellEvent,
};
use serde_json::json;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::host::blocks::{BlockRedactor, BlockStore};
use crate::host::shell::Activity;
use crate::store::Store;

/// Who opened a preview for a link another app handed to the desktop app.
const LINK_ACTOR: &str = "desktop_link";
/// How often the shell's picture of running work is brought up to date.
const ACTIVITY_EVERY: Duration = Duration::from_secs(2);

pub(crate) struct TerminalBlockRedactor(pub(crate) Arc<crate::redaction::Redactor>);

impl BlockRedactor for TerminalBlockRedactor {
    fn dotted(&self, text: &str) -> String {
        self.0.dotted(text)
    }

    fn span_ranges(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        self.0.span_ranges(text)
    }
}

/// Builds the terminal command-block store wired to live `Surface::Terminal` redaction rules.
pub(crate) fn terminal_block_store(store: Arc<Store>) -> Arc<BlockStore> {
    Arc::new(BlockStore::new(Arc::new(move || {
        crate::redaction::redactor_from(&store, crate::redaction::Surface::Terminal, None)
            .map(|redactor| Arc::new(TerminalBlockRedactor(redactor)) as Arc<dyn BlockRedactor>)
    })))
}

impl Core {
    /// Returns the current ADE ↔ IDE mode status.
    pub fn ide_status(&self) -> IdeStatus {
        self.ide.status()
    }

    /// Switches between ADE and IDE mode (and optional dock state) and notifies windows.
    pub fn set_ide_mode(&self, req: SetIdeMode) -> Result<IdeStatus> {
        self.ide.set_mode(&self.shell, req)
    }

    /// Opens a file location in the IDE shell and optionally switches into IDE mode.
    pub fn open_in_ide(&self, req: IdeOpenFileRequest) -> Result<IdeStatus> {
        self.ide.open_file(&self.shell, req)
    }

    /// Validates and forwards a code selection or diagnostic from the IDE to ADE windows.
    pub fn handoff_ide_selection(&self, handoff: IdeSelectionHandoff) -> Result<()> {
        self.ide.handoff_selection(&self.shell, handoff)
    }

    /// Opens a web link another app handed to the desktop app in a preview tab, when
    /// the person turned that on. It goes to the live thread in a trusted project
    /// that changed last, since a preview belongs to a thread and runs that thread's
    /// browser. The link never goes back to the system: if this app is the system's
    /// default browser, that would hand it straight back here.
    pub async fn open_web_link(&self, url: &str) -> Result<orbyn_contracts::PreviewTab> {
        if self.preference("open_web_links_in_app", None)? != json!(true) {
            return Err(CoreError::Unsupported(
                "Another app sent Orbyn a link. To open links like this in the Browser panel, turn on Open links from other apps here in Settings.".to_owned(),
            ));
        }
        let Some(thread) = self.store.latest_trusted_thread()? else {
            return Err(CoreError::Unsupported(
                "Another app sent Orbyn a link, but there's no thread in a trusted project to open it in.".to_owned(),
            ));
        };
        self.open_preview(
            &thread.id,
            url,
            (None, None),
            LINK_ACTOR,
            crate::browser::preview::OpenHow::default(),
        )
        .await
    }

    /// Opens web links from the shell one at a time, until `stop` fires.
    pub async fn run_web_links(&self, stop: tokio_util::sync::CancellationToken) {
        let Some(mut links) = self.shell.take_waiting_web_links() else {
            return;
        };
        loop {
            let link = tokio::select! {
                () = stop.cancelled() => return,
                link = links.recv() => match link {
                    Some(link) => link,
                    None => return,
                },
            };
            let event = match self.open_web_link(&link).await {
                Ok(tab) => {
                    tracing::info!(thread = %tab.thread_id, tab = %tab.id, "opened a web link from another app");
                    ShellEvent::ShowPreview {
                        thread_id: tab.thread_id,
                        tab_id: tab.id,
                    }
                }
                Err(error) => {
                    tracing::info!(%error, "did not open a web link from another app");
                    ShellEvent::Failed {
                        message: error.to_string(),
                    }
                }
            };
            self.shell.publish(event);
        }
    }

    pub(crate) fn shell_activity(&self) -> Result<Activity> {
        let runs = self.store.active_runs()?;
        let waiting = runs
            .iter()
            .filter(|run| run.state == RunState::AwaitingApproval)
            .count();
        let allowed = self.preference("keep_awake_during_runs", None)? != json!(false);
        let quit = self.preference("quit_confirmation", None)?;
        let quit_confirmation = match quit.as_str() {
            Some("hold") => "hold",
            Some("double_press") => "double_press",
            _ => "direct",
        };
        Ok(Activity {
            running: runs.len(),
            waiting,
            unread: self.store.unread_threads()?,
            keep_awake: allowed && !runs.is_empty(),
            quit_confirmation,
        })
    }

    /// Tells the shell whenever the picture changes, until `stop` fires.
    pub async fn run_shell_activity(&self, stop: tokio_util::sync::CancellationToken) {
        let mut ticks = tokio::time::interval(ACTIVITY_EVERY);
        let mut told = Activity::default();
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            match self.shell_activity() {
                Ok(now) if now != told && self.shell.send(now.line()) => told = now,
                Ok(_) => {}
                Err(error) => tracing::debug!(%error, "could not read running work"),
            }
        }
    }
}
