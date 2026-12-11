//! The folder a route suite serves from, and the service that serves it.
//!
//! Both are guards, and both are guards for the same reason: Windows refuses to remove a
//! file another handle still has open, so a folder removed while the store in it is open
//! stays behind, one folder per test. The store is open for as long as the service serves,
//! which is why the service runs on a runtime of its own: a task left on the test's runtime
//! outlives the test body that dropped this guard, and the folder goes with it.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use axum::Router;

/// How many times a removal is retried before the guard reports the folder as left
/// behind. A handle that is about to let go is caught; one held longer is reported.
const REMOVAL_ATTEMPTS: u32 = 5;

/// The pause between removal attempts.
const REMOVAL_PAUSE: Duration = Duration::from_millis(20);

/// A folder for one fixture under the system temp folder, removed when this guard drops.
///
/// The same guard as `orbyn_core::testing::TempDir`, and for the same reason. Its parent is
/// named fresh for every fixture: a name keyed on the pid alone is taken again by the next
/// run with that pid, and a leftover from a killed run collides with it. The name the test
/// asked for stays as the leaf, under a parent nothing else can take.
pub(super) struct TempDir {
    /// The parent named for this fixture only: what a removal takes.
    root: PathBuf,
    /// The folder the test asked for, inside `root`.
    leaf: PathBuf,
}

impl TempDir {
    /// Creates the folder `leaf` under a parent named for this fixture only.
    pub(super) fn new(leaf: &str) -> Self {
        let root = std::env::temp_dir().join(format!("orbynd-test-{}", orbyn_core::util::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        // Temp folders sit behind a symlink on macOS, and the workspace refuses those.
        let root = orbyn_core::util::canonicalize(&root).unwrap();
        let leaf = root.join(leaf);
        std::fs::create_dir_all(&leaf).unwrap();
        Self { root, leaf }
    }

    /// The folder the test asked for.
    pub(super) fn path(&self) -> &Path {
        &self.leaf
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let mut failure = None;
        for attempt in 0..REMOVAL_ATTEMPTS {
            match std::fs::remove_dir_all(&self.root) {
                Ok(()) => return,
                // Another owner of the same path removed it.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) => {
                    failure = Some(error);
                    if attempt + 1 < REMOVAL_ATTEMPTS {
                        std::thread::sleep(REMOVAL_PAUSE);
                    }
                }
            }
        }
        // Never panic here: a panic while unwinding aborts the whole test binary. Say it
        // instead, so a folder that outlives its test is a visible leak rather than silent
        // growth in the temp folder.
        if let Some(error) = failure {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "TempDir left {} behind: {error}",
                self.root.display()
            );
        }
    }
}

/// A service on a loopback port, stopped when this guard drops, and the folder it serves.
///
/// The store the service keeps open in that folder is what stops a removal on Windows, so
/// the runtime stops first and the folder is removed after it, the way the integration
/// fixtures declare their `TempDir` after the service.
pub(super) struct Server {
    port: u16,
    /// Told to the serving task when this guard drops: it ends the accept loop, and
    /// dropping that future takes every connection task with the runtime that runs them.
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    /// Declared last, so it drops last: removed once the store is closed.
    _folder: TempDir,
}

impl Server {
    /// Serves `app` on a free loopback port until this guard drops, and owns `folder`.
    pub(super) fn start(app: Router, folder: TempDir) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free loopback port");
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a test runtime");
            runtime.block_on(async move {
                let listener =
                    tokio::net::TcpListener::from_std(listener).expect("a loopback listener");
                tokio::select! {
                    _ = std::future::IntoFuture::into_future(axum::serve(listener, app)) => {}
                    _ = stopped => {}
                }
            });
        });
        Self {
            port,
            stop: Some(stop),
            thread: Some(thread),
            _folder: folder,
        }
    }

    /// The port the service listens on.
    pub(super) fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // The send fails only once the serving task has returned, which is still stopped.
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // The folder drops here, after the runtime took the store with it.
    }
}
