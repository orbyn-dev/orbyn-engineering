//! Opening a tab: a page or a file, on a profile, with its first frame.

use super::crash::watch_document;
use super::favicon::{FAVICON, favicon_url};
use super::pump::pump;
use super::{
    AgentControl, AgentLeaseSignal, DEFAULT_SIZE, MAX_TABS, OpenHow, Tab, ZOOMS, check_size, lock,
};
use crate::app::Core;
use crate::browser::preview_bridge::{self, Bridge};
use crate::error::{CoreError, Result};
use crate::governance::computer::cdp::{
    BrowserSession, LaunchOptions, find_browser, normalize_url,
};
use crate::store::AuditRecord;
use crate::util::new_id;
use orbyn_contracts::PreviewTab;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

/// A `file:` address for an absolute path, with each part escaped.
pub(super) fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let escaped: String = text
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => {
                char::from(byte).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect();
    if escaped.starts_with('/') {
        format!("file://{escaped}")
    } else {
        format!("file:///{escaped}")
    }
}

impl Core {
    /// Opens a page. It needs a trusted folder because the usual target is a server
    /// that folder's code is running, and a browser that Orbyn can find.
    pub async fn open_preview(
        &self,
        thread_id: &str,
        url: &str,
        size: (Option<u32>, Option<u32>),
        actor: &str,
        how: OpenHow,
    ) -> Result<PreviewTab> {
        let url = normalize_url(url)?;
        self.open_page(thread_id, url, size, actor, how).await
    }

    /// Opens a file from the thread's checkout, or from the worktree of the repository
    /// `repo_id` names. Anywhere else reads as not found.
    pub async fn open_preview_file(
        &self,
        thread_id: &str,
        path: &str,
        actor: &str,
    ) -> Result<PreviewTab> {
        let file = self.preview_file(thread_id, path)?;
        let url = file_url(&file);
        self.open_page(thread_id, url, (None, None), actor, OpenHow::default())
            .await
    }

    /// The file a preview tab shows: a file inside the worktree of the repository `repo_id` names,
    /// or, when the caller named none, inside the thread's own folder as before (a multi-repository
    /// thread's task folder, which is what a terminal link's path is relative to). A path that
    /// leaves that folder, a folder and a missing file all read as not found.
    pub(crate) fn preview_file(&self, thread_id: &str, path: &str) -> Result<PathBuf> {
        let checkout = if crate::repos::repo_asked() {
            let (_, scope) = self.file_scope(thread_id)?;
            crate::util::canonicalize(&scope.checkout)?
        } else {
            let thread = self.store.thread(thread_id)?;
            crate::util::canonicalize(Path::new(&thread.cwd))?
        };
        let file = crate::util::canonicalize(&checkout.join(path))
            .map_err(|_| CoreError::NotFound("file".into()))?;
        if !file.starts_with(&checkout) || !file.is_file() {
            return Err(CoreError::NotFound("file".into()));
        }
        Ok(file)
    }

    pub(super) async fn open_page(
        &self,
        thread_id: &str,
        url: String,
        size: (Option<u32>, Option<u32>),
        actor: &str,
        how: OpenHow,
    ) -> Result<PreviewTab> {
        let thread = self.store.thread(thread_id)?;
        if !self.store.project(&thread.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let (width, height) = (
            size.0.unwrap_or(DEFAULT_SIZE.0),
            size.1.unwrap_or(DEFAULT_SIZE.1),
        );
        check_size(width, height)?;
        if lock(&self.previews.tabs).len() >= MAX_TABS {
            return Err(CoreError::Invalid(format!(
                "Close a preview first: {MAX_TABS} can be open at once."
            )));
        }
        let browser = self
            .config
            .browser_path
            .clone()
            .or_else(find_browser)
            .ok_or_else(|| CoreError::Unsupported("Install Chrome to use the preview.".into()))?;
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "preview.open".into(),
            target: url.clone(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread_id.to_owned()),
            run_id: None,
            detail: Value::Null,
        })?;
        let id = new_id();
        let (profile, keep_profile) = match (&how.profile, &how.workspace_profile) {
            (Some(name), _) => (self.claim_profile(name)?, true),
            (None, Some(base)) => {
                let directory = workspace_tab_profile(base, &id);
                std::fs::create_dir_all(&directory).map_err(|error| {
                    CoreError::Internal(format!("preview profile directory failed: {error}"))
                })?;
                (directory, false)
            }
            (None, None) => (
                self.config.data_dir.join("preview-profiles").join(&id),
                false,
            ),
        };
        let zoom = self
            .preference("preview_zoom", None)?
            .as_f64()
            .filter(|zoom| ZOOMS.contains(zoom))
            .unwrap_or(1.0);
        let appearance = self
            .preference("preview_appearance", None)?
            .as_str()
            .unwrap_or("system")
            .to_owned();
        let options = LaunchOptions {
            headless: true,
            in_process_gpu: self.config.browser_in_process_gpu,
        };
        let files = self.config.data_dir.join("preview-files").join(&id);
        let mut session = BrowserSession::launch(&browser, &profile, options).await?;
        session.set_view(width, height, zoom, false).await?;
        session.set_appearance(&appearance).await?;
        preview_bridge::enable(&mut session, &files).await?;
        let refused = session.navigate_checked(&url).await?.err();
        let title = session.title().await.unwrap_or_default();
        let favicon_url = session
            .read(FAVICON)
            .await
            .ok()
            .and_then(|value| favicon_url(&value, &url));
        let asked = url.clone();
        let (frames, _) = broadcast::channel(8);
        let (worker_frames, _) = broadcast::channel(16);
        let (worker_pointers, _) = broadcast::channel(16);
        let (pointers, _) = broadcast::channel(16);
        let from_agent = actor.starts_with("engine:");
        let (agent_paused_tx, _) = watch::channel(AgentLeaseSignal::default());
        let tab = Arc::new(Tab {
            info: Mutex::new(PreviewTab {
                id: id.clone(),
                thread_id: thread_id.to_owned(),
                url,
                control: "none".to_owned(),
                agent_control: from_agent.then(|| "active".to_owned()),
                recording: false,
                recording_error: None,
                viewers: 0,
                width,
                height,
                can_go_back: false,
                can_go_forward: false,
                title,
                favicon_url,
                zoom,
                appearance,
                mobile: false,
                private: how.private,
                profile: how.profile.clone(),
                opened_by: if from_agent {
                    "agent".to_owned()
                } else {
                    "person".to_owned()
                },
                crashed: false,
                file_chooser: None,
                downloads: Vec::new(),
                console: Vec::new(),
                load: super::load::IDLE.to_owned(),
                load_error: None,
            }),
            session: tokio::sync::Mutex::new(session),
            frames,
            worker_frames,
            worker_frame_sequence: AtomicU64::new(0),
            worker_pointers,
            worker_pointer_sequence: AtomicU64::new(0),
            initial_frame_pending: AtomicBool::new(false),
            pointers,
            trace: Mutex::new(crate::browser::preview_trace::Trace::default()),
            recording: Mutex::new(None),
            stop: CancellationToken::new(),
            stop_load: tokio::sync::Notify::new(),
            agent_control: Mutex::new(if from_agent {
                AgentControl::Active
            } else {
                AgentControl::Idle
            }),
            agent_paused_tx,
            profile,
            keep_profile,
            browser,
            options,
            bridge: Mutex::new(Bridge::default()),
            files,
            cadence_tracker: Mutex::new(super::worker_stream::PreviewCadenceTracker::default()),
            viewport_epoch: AtomicU64::new(1),
            in_flight_navigation: AtomicBool::new(false),
            workspace_mode: how.workspace_mode,
            workspace_id: how.workspace_id.unwrap_or_else(|| thread_id.to_owned()),
            workspace_generation: how.workspace_generation,
            worker_id: actor.to_owned(),
            worker_name: actor.to_owned(),
        });
        // A load another navigation superseded is not a failure; `set` leaves it idle.
        if let Some(code) = &refused {
            super::load::set(
                &mut lock(&tab.info),
                super::load::FAILED,
                Some(super::load::error(&asked, code)),
            );
        }
        watch_document(&mut *tab.session.lock().await, &tab);
        lock(&self.previews.tabs).insert(id, tab.clone());
        let view = tab.view();
        tokio::spawn(pump(tab));
        Ok(view)
    }
}

pub(super) fn workspace_tab_profile(base: &Path, id: &str) -> PathBuf {
    base.join(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_tabs_get_distinct_profiles() {
        let base = Path::new("/tmp/crew-workspace/browser-profile");
        let tab = |id| workspace_tab_profile(base, id);
        assert_ne!(tab("a"), tab("b"));
    }
}
