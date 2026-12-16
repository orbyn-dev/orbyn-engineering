//! Native watches shared by focused windows. A lease owns every OS handle and task.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, TryLockError, Weak};
use std::time::Duration;

use notify::RecommendedWatcher;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use super::{CoreError, locked};

mod reconcile;
mod worker;

#[cfg(test)]
mod tests;

pub(super) const MAX_WATCHES: usize = 64;
pub(super) const MAX_DIRECTORIES: usize = 512;
/// Every watched directory costs one OS handle. The default Linux inotify limit is 8,192
/// per user, shared with every other program, so the whole service takes at most half.
pub(super) const MAX_TOTAL_DIRECTORIES: usize = 4096;
pub(super) const MAX_ENTRIES: usize = 20_000;
/// Directory handles held open at once while a level is registered and read.
pub(super) const OPEN_CHUNK: usize = 64;
/// Directory-shaped changes rebuild the watched set at most this often. A change that
/// arrives inside the gap runs once more when it ends, so the last one is never lost.
pub(super) const RECONCILE_GAP: Duration = Duration::from_secs(1);
/// Windows (`ReadDirectoryChangesW`) and macOS (`FSEvents`) watch one recursive root handle
/// without traversing symlinks outside the root and filter denied paths in `event_allowed`,
/// whereas Linux (`inotify`) registers one non-recursive watch per directory up to `MAX_DIRECTORIES`.
pub(super) const RECURSIVE_ROOT_WATCH: bool = cfg!(any(windows, target_os = "macos"));

pub(super) struct Watches {
    held: Mutex<HashMap<String, Weak<ExplorerWatch>>>,
    slots: Arc<Semaphore>,
    /// One permit per watched directory, across every watch.
    directories: Arc<Semaphore>,
}

impl Default for Watches {
    fn default() -> Self {
        Self {
            held: Mutex::default(),
            slots: Arc::new(Semaphore::new(MAX_WATCHES)),
            directories: Arc::new(Semaphore::new(MAX_TOTAL_DIRECTORIES)),
        }
    }
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct Stats {
    pub(super) reconciles: usize,
    pub(super) added: usize,
    pub(super) removed: usize,
    pub(super) commits: usize,
}

/// Which folder a watch was made for. A folder deleted and recreated under the same
/// name is another folder, and some backends drop their watch when the old one goes.
pub(super) type Identity = (u64, u64);

pub(super) struct Watched {
    pub(super) _permit: OwnedSemaphorePermit,
    pub(super) identity: Identity,
}

#[cfg(unix)]
pub(super) fn identity(handle: &std::fs::File) -> Identity {
    use std::os::unix::fs::MetadataExt;
    handle
        .metadata()
        .map_or((0, 0), |meta| (meta.dev(), meta.ino()))
}

#[cfg(windows)]
pub(super) fn identity(handle: &std::fs::File) -> Identity {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    // SAFETY: the handle stays owned by the caller; the struct is plain data the call fills.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a live handle and a writable struct of the expected type.
    if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
        return (0, 0);
    }
    (
        u64::from(info.dwVolumeSerialNumber),
        u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
    )
}

#[cfg(not(any(unix, windows)))]
pub(super) fn identity(_: &std::fs::File) -> Identity {
    (0, 0)
}

pub(super) struct Resources {
    pub(super) native: RecommendedWatcher,
    /// Each watched directory with the permit it holds on the service-wide budget.
    pub(super) directories: BTreeMap<PathBuf, Watched>,
    /// Folders to watch again at the next scan; filled by the worker from native events.
    pub(super) rewatch: BTreeSet<PathBuf>,
    pub(super) budget: Arc<Semaphore>,
    _slot: OwnedSemaphorePermit,
    #[cfg(test)]
    pub(super) stats: Stats,
}

impl Resources {
    pub(super) fn new(
        native: RecommendedWatcher,
        slot: OwnedSemaphorePermit,
        budget: Arc<Semaphore>,
    ) -> Self {
        Self {
            native,
            directories: BTreeMap::new(),
            rewatch: BTreeSet::new(),
            budget,
            _slot: slot,
            #[cfg(test)]
            stats: Stats::default(),
        }
    }
}

/// Kept by the response stream. Its last drop stops the native watcher and worker.
pub struct ExplorerWatch {
    pub(super) state: Arc<WatchState>,
    pub(super) worker: Mutex<Option<tokio::task::AbortHandle>>,
}

pub(super) struct WatchState {
    pub(super) resources: Mutex<Option<Resources>>,
    pub(super) stopped: CancellationToken,
}

impl ExplorerWatch {
    /// Resolves when authority or the native backend fails; the transport closes.
    pub async fn stopped(&self) {
        self.state.stopped.cancelled().await;
    }
}

impl WatchState {
    /// Cancels first: a scan holding the lock sees it and stops, and this never waits for
    /// one. When a scan is running it drops the handles itself once it stops.
    pub(super) fn revoke(&self) {
        self.stopped.cancel();
        match self.resources.try_lock() {
            Ok(mut held) => drop(held.take()),
            Err(TryLockError::Poisoned(poisoned)) => drop(poisoned.into_inner().take()),
            Err(TryLockError::WouldBlock) => {}
        }
    }
}

impl Drop for ExplorerWatch {
    fn drop(&mut self) {
        self.state.revoke();
        if let Some(worker) = locked(&self.worker).take() {
            worker.abort();
        }
    }
}

pub(super) fn unavailable() -> CoreError {
    CoreError::WatchUnavailable(
        "Explorer file watching is unavailable. Refresh to read changes.".into(),
    )
}

/// What the callback tells the worker. The flags survive a full wake-up channel.
#[derive(Default)]
pub(super) struct Pending {
    /// A directory may have appeared, vanished or moved: the watched set needs a rebuild.
    pub(super) structure: AtomicBool,
    pub(super) failed: AtomicBool,
    /// Where a folder was removed or renamed. Some backends drop their own watch on such
    /// a folder, so the next rebuild watches it again whatever its identity says.
    pub(super) removed: Mutex<BTreeSet<PathBuf>>,
}

/// More removed paths than this stand for "everything under the root".
pub(super) const MAX_REMOVED: usize = 1024;
