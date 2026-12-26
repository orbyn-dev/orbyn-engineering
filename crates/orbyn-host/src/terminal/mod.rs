//! PTY sessions, any number per thread. portable-pty uses ConPTY on Windows.
//! Output is broadcast to any attached client and kept in a bounded scrollback,
//! so a reconnecting client sees recent output. A thread's `main` terminal is the
//! one a plain socket opens; the others are named by the client.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use orbyn_contracts::TerminalInfo;

use crate::blocks::BlockStore;
use orbyn_util::error::{CoreError, Result};

pub mod browser;
mod pty;
mod shell;
mod spawn;
#[cfg(test)]
mod tests;

pub use pty::{PtyChunk, PtyOutputState, PtySession, PtySpec, REPAINT_WINDOW, RunSecrets};
pub use shell::{
    default_shell, library_shell_command, plain_quoted_invocation, shell_command, windows_shell,
};

use pty::lock;
use spawn::spawn;

const MAX_TERMINALS: usize = 32;
const MAX_RETAINED_TERMINALS: usize = 64;
const MAX_TITLE_CHARS: usize = 80;

/// The terminal a thread's plain socket and a terminal-tier run use.
pub const MAIN_TERMINAL: &str = "main";

struct Entry {
    info: TerminalInfo,
    session: Arc<PtySession>,
    seq: u64,
}

type Key = (String, String);

#[derive(Default)]
pub struct TerminalManager {
    sessions: Mutex<HashMap<Key, Entry>>,
    /// The command-block store shared by every terminal; `None` in tests that
    /// only exercise PTY output.
    blocks: Option<Arc<BlockStore>>,
    next_seq: AtomicU64,
}

/// What a new terminal is called and where it sits.
#[derive(Clone, Debug, Default)]
pub struct TerminalLabel {
    pub title: Option<String>,
    pub group: Option<String>,
    pub direction: Option<String>,
    pub script: Option<String>,
}

fn key(thread_id: &str, id: &str) -> Key {
    (thread_id.to_owned(), id.to_owned())
}

fn current(entry: &Entry) -> TerminalInfo {
    TerminalInfo {
        alive: entry.session.is_alive(),
        exit_code: entry.session.exit_code(),
        clients: entry.session.attached_clients(),
        ..entry.info.clone()
    }
}

impl TerminalManager {
    /// A manager whose terminals keep command blocks, redacted by the store's rules.
    pub fn with_blocks(blocks: Arc<BlockStore>) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            blocks: Some(blocks),
            next_seq: AtomicU64::new(0),
        }
    }

    /// Returns the thread's live main terminal, or starts one from `spec`.
    pub fn open(&self, thread_id: &str, spec: PtySpec) -> Result<Arc<PtySession>> {
        self.open_main(thread_id, spec, false)
    }

    pub fn open_main(
        &self,
        thread_id: &str,
        spec: PtySpec,
        browser: bool,
    ) -> Result<Arc<PtySession>> {
        let mut sessions = lock(&self.sessions);
        if let Some(existing) = sessions
            .get(&key(thread_id, MAIN_TERMINAL))
            .filter(|entry| entry.session.is_alive())
        {
            return Ok(existing.session.clone());
        }
        let label = TerminalLabel {
            title: Some("Terminal".to_owned()),
            ..TerminalLabel::default()
        };
        let blocks = self
            .blocks
            .as_ref()
            .map(|blocks| blocks.terminal(thread_id, MAIN_TERMINAL));
        let cwd = cwd_of(&spec.cwd);
        let session = spawn(spec, None, blocks, browser)?;
        prune_exited(&mut sessions, thread_id, MAIN_TERMINAL);
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        insert(
            &mut sessions,
            thread_id,
            MAIN_TERMINAL,
            label,
            cwd,
            session.clone(),
            seq,
        );
        Ok(session)
    }

    /// Starts another terminal on this thread, replacing an ended one of that id.
    pub fn open_named(
        &self,
        thread_id: &str,
        id: &str,
        label: TerminalLabel,
        spec: PtySpec,
    ) -> Result<TerminalInfo> {
        self.open_named_with(thread_id, id, label, spec, None)
    }

    /// `open_named` for a workflow run: with its environment values and the mask over its output. A terminal that runs an engine
    /// never takes these (an environment set attaches to workflow runs only).
    pub fn open_named_with(
        &self,
        thread_id: &str,
        id: &str,
        label: TerminalLabel,
        spec: PtySpec,
        secrets: Option<RunSecrets>,
    ) -> Result<TerminalInfo> {
        self.open_named_shell(thread_id, id, label, spec, secrets, false)
    }

    /// Verifies that opening `id` under `thread_id` will not exceed the active terminal limit.
    pub fn check_capacity(&self, thread_id: &str, id: &str) -> Result<()> {
        check_capacity_locked(&lock(&self.sessions), thread_id, id)
    }

    pub fn open_named_shell(
        &self,
        thread_id: &str,
        id: &str,
        mut label: TerminalLabel,
        spec: PtySpec,
        secrets: Option<RunSecrets>,
        browser: bool,
    ) -> Result<TerminalInfo> {
        if secrets.is_some() && spec.engine {
            return Err(CoreError::Invalid(
                "An environment set attaches to a workflow run, never to an engine.".into(),
            ));
        }
        if let Some(title) = label.title {
            label.title = Some(validate_title(&title)?);
        }
        let mut sessions = lock(&self.sessions);
        check_capacity_locked(&sessions, thread_id, id)?;
        if let Some(entry) = sessions.remove(&key(thread_id, id)) {
            entry.session.kill();
        }
        let blocks = self
            .blocks
            .as_ref()
            .map(|blocks| blocks.terminal(thread_id, id));
        let cwd = cwd_of(&spec.cwd);
        let session = spawn(spec, secrets, blocks, browser && label.script.is_none())?;
        prune_exited(&mut sessions, thread_id, id);
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let info = insert(&mut sessions, thread_id, id, label, cwd, session, seq);
        Ok(info)
    }

    /// The live main terminal for a thread, if any.
    pub fn session(&self, thread_id: &str) -> Option<Arc<PtySession>> {
        self.named(thread_id, MAIN_TERMINAL)
            .filter(|session| session.is_alive())
    }

    /// A terminal by id, ended or not, so its last output can still be read.
    pub fn named(&self, thread_id: &str, id: &str) -> Option<Arc<PtySession>> {
        lock(&self.sessions)
            .get(&key(thread_id, id))
            .map(|entry| entry.session.clone())
    }

    /// Owners of live terminals with the given id, e.g. sessions that may hold a checkout.
    pub fn live_owners_named(&self, id: &str) -> Vec<String> {
        lock(&self.sessions)
            .iter()
            .filter(|((_, name), entry)| name == id && entry.session.is_alive())
            .map(|((owner, _), _)| owner.clone())
            .collect()
    }

    /// The group a terminal belongs to, so a split can join it.
    pub fn group_of(&self, thread_id: &str, id: &str) -> Option<String> {
        lock(&self.sessions)
            .get(&key(thread_id, id))
            .map(|entry| entry.info.group.clone())
    }

    pub fn list(&self, thread_id: &str) -> Vec<TerminalInfo> {
        let sessions = lock(&self.sessions);
        let mut list: Vec<TerminalInfo> = sessions
            .iter()
            .filter(|((owner, _), _)| owner == thread_id)
            .map(|(_, entry)| current(entry))
            .collect();
        list.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        list
    }

    pub fn rename(&self, thread_id: &str, id: &str, title: &str) -> Result<TerminalInfo> {
        let title = validate_title(title)?;
        let mut sessions = lock(&self.sessions);
        let entry = sessions
            .get_mut(&key(thread_id, id))
            .ok_or_else(|| CoreError::NotFound("terminal".into()))?;
        entry.info.title = title;
        Ok(current(entry))
    }

    pub fn close_one(&self, thread_id: &str, id: &str) -> Result<()> {
        let entry = lock(&self.sessions)
            .remove(&key(thread_id, id))
            .ok_or_else(|| CoreError::NotFound("terminal".into()))?;
        entry.session.kill();
        Ok(())
    }

    /// Closes every terminal of a thread.
    pub fn close(&self, thread_id: &str) {
        self.close_matching(|owner| owner == thread_id);
    }

    /// Release every shell in an owner namespace when its project is removed.
    pub fn close_matching(&self, matches: impl Fn(&str) -> bool) {
        lock(&self.sessions).retain(|(owner, _), entry| {
            let keep = !matches(owner);
            if !keep {
                entry.session.kill();
            }
            keep
        });
    }

    /// Terminals still running, on every thread.
    pub fn count(&self) -> usize {
        lock(&self.sessions)
            .values()
            .filter(|entry| entry.session.is_alive())
            .count()
    }

    pub fn close_all(&self) {
        for (_, entry) in lock(&self.sessions).drain() {
            entry.session.kill();
        }
    }
}

pub fn validate_title(raw: &str) -> Result<String> {
    if raw.chars().any(char::is_control) {
        return Err(CoreError::Invalid(
            "Terminal title cannot contain control characters.".into(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid("Terminal title cannot be empty.".into()));
    }
    let capped: String = trimmed.chars().take(MAX_TITLE_CHARS).collect();
    Ok(capped.trim_end().to_owned())
}

fn check_capacity_locked(sessions: &HashMap<Key, Entry>, thread_id: &str, id: &str) -> Result<()> {
    let open = sessions
        .iter()
        .filter(|((owner, existing_id), entry)| {
            owner == thread_id && existing_id != id && entry.session.is_alive()
        })
        .count();
    if open >= MAX_TERMINALS {
        return Err(CoreError::Invalid(format!(
            "This workspace already has {MAX_TERMINALS} active terminals."
        )));
    }
    Ok(())
}

fn prune_exited(sessions: &mut HashMap<Key, Entry>, thread_id: &str, keep_id: &str) {
    let total = sessions
        .keys()
        .filter(|(owner, existing_id)| owner == thread_id && existing_id != keep_id)
        .count();
    let excess = (total + 1).saturating_sub(MAX_RETAINED_TERMINALS);
    if excess == 0 {
        return;
    }
    let mut exited: Vec<(u64, String)> = sessions
        .iter()
        .filter(|((owner, existing_id), entry)| {
            owner == thread_id && existing_id != keep_id && !entry.session.is_alive()
        })
        .map(|((_, existing_id), entry)| (entry.seq, existing_id.clone()))
        .collect();
    exited.sort_unstable_by_key(|(seq, _)| *seq);
    for (_, stale_id) in exited.into_iter().take(excess) {
        sessions.remove(&key(thread_id, &stale_id));
    }
}

pub(super) fn cwd_of(path: &std::path::Path) -> Option<String> {
    let cwd = path.to_string_lossy();
    (!cwd.is_empty()).then(|| cwd.into_owned())
}

fn insert(
    sessions: &mut HashMap<Key, Entry>,
    thread_id: &str,
    id: &str,
    label: TerminalLabel,
    cwd: Option<String>,
    session: Arc<PtySession>,
    seq: u64,
) -> TerminalInfo {
    let info = TerminalInfo {
        id: id.to_owned(),
        thread_id: thread_id.to_owned(),
        title: label.title.unwrap_or_else(|| "Terminal".to_owned()),
        group: label.group.unwrap_or_else(|| id.to_owned()),
        direction: label.direction,
        alive: true,
        exit_code: None,
        clients: 0,
        script: label.script,
        created_at: orbyn_util::util::now(),
        cwd,
    };
    let entry = Entry { info, session, seq };
    let shown = current(&entry);
    sessions.insert(key(thread_id, id), entry);
    shown
}
