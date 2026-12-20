use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Instant;

use super::super::policy::{lock_unpoisoned, stopped};
use super::super::time_left;

/// The work a job does before it creates its window: the folders earlier jobs had to leave are tried
/// again, and then the job asks whether it still wants a window at all. The question is put after
/// the sweep on purpose - the sweep is unbounded work for other jobs, so a job abandoned during it,
/// or one whose limit passed during it, must not go on to create a window for nobody.
pub(super) fn may_open(deadline: Instant, ended: &AtomicBool, sweep: impl FnOnce()) -> bool {
    sweep();
    !stopped(deadline, ended)
}

/// Profile folders a job had to leave behind: the runtime still had their files open when the job
/// ended. An entry leaves this list only after its folder is gone, and every new image job and every
/// browser-process exit whose callback is still registered tries again - a retry, never a promise:
/// a removal can still fail, and an exit nothing is registered for is not observed at all. A
/// status-only check opens no window and sweeps nothing.
static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The list of folders still waiting, copied out for a pass.
#[cfg(test)]
pub(super) fn pending_paths() -> Vec<PathBuf> {
    lock_unpoisoned(&PENDING).clone()
}

/// True once the folder is gone: removed now, or never there to begin with.
pub(super) fn gone(path: &Path) -> bool {
    std::fs::remove_dir_all(path).is_ok() || !path.exists()
}

/// One pass over `pending`: a folder that is gone leaves the list, one that cannot be removed yet is
/// kept for the next pass, and nothing is forgotten before its deletion succeeded. Returns the
/// folders still waiting.
pub(super) fn sweep(pending: &mut Vec<PathBuf>, mut remove: impl FnMut(&Path) -> bool) -> usize {
    pending.retain(|path| !remove(path));
    pending.len()
}

/// Keeps one folder for another attempt.
pub(super) fn remember(path: &Path) {
    let mut pending = lock_unpoisoned(&PENDING);
    if !pending.iter().any(|held| held == path) {
        pending.push(path.to_path_buf());
    }
}

/// Tries every folder that is still waiting; failures stay for the next pass.
pub(super) fn sweep_pending() {
    let mut pending = lock_unpoisoned(&PENDING);
    let _ = sweep(&mut pending, gone);
}

/// The job's profile folder, removed however the job ends. The runtime keeps the folder's files open
/// for a moment after the window is destroyed, so a folder that is still held waits for the exit of
/// the browser process that owned it before it is tried again.
pub(super) struct Folder {
    path: PathBuf,
    browser_gone: Option<mpsc::Receiver<()>>,
    deadline: Instant,
}

impl Folder {
    pub(super) fn new(path: PathBuf, browser_gone: mpsc::Receiver<()>, deadline: Instant) -> Self {
        Self {
            path,
            browser_gone: Some(browser_gone),
            deadline,
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if gone(&self.path) {
            return;
        }
        // Still held: keep it on the list, and give the browser process the rest of the job's limit
        // to exit before the job answers.
        remember(&self.path);
        let Some(gone_signal) = self.browser_gone.take() else {
            return;
        };
        let Some(left) = time_left(self.deadline) else {
            return;
        };
        if gone_signal.recv_timeout(left).is_ok() {
            sweep_pending();
        }
    }
}
