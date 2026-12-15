//! Helpers shared by unit tests.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// How many times a removal is retried before the guard reports the folder as left
/// behind. A scan or a process that has just exited can hold a file for a moment.
const REMOVAL_ATTEMPTS: u32 = 5;

/// The pause between removal attempts.
const REMOVAL_PAUSE: Duration = Duration::from_millis(20);

/// A folder under the system temp folder, removed when this guard drops.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "orbyn-desktop-test-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("create test temp dir");
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let mut failure = None;
        for attempt in 0..REMOVAL_ATTEMPTS {
            match std::fs::remove_dir_all(&self.0) {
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
        // Never panic here: a panic while unwinding aborts the whole test binary. Say
        // it instead, so a folder that outlives its test is a visible leak rather than
        // silent growth in the temp folder. Reporting it can fail too, so the write's
        // result is ignored: the diagnostic must not become the thing that kills the run.
        if let Some(error) = failure {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "TempDir left {} behind: {error}",
                self.0.display()
            );
        }
    }
}
