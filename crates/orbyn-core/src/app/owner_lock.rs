//! Data-directory ownership lock, permissions, and stale run-directory cleanup.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use crate::error::{CoreError, Result};

/// Releases ownership even while a child between fork and exec holds a duplicate.
pub(super) struct OwnerLock(File);

impl Drop for OwnerLock {
    fn drop(&mut self) {
        if let Err(error) = self.0.unlock() {
            tracing::warn!(%error, "could not release the data-directory owner lock");
        }
    }
}

/// Keeps the data folder owner-only: the account files and `service.json` sit
/// directly in it. Windows keeps the per-user app-data ACL.
#[cfg(unix)]
pub(super) fn restrict_data_dir(data_dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::metadata(data_dir) else {
        return;
    };
    if meta.permissions().mode() & 0o777 != 0o700 {
        let _ = std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700));
    }
}

#[cfg(not(unix))]
pub(super) fn restrict_data_dir(_: &Path) {}

/// One live owner per data directory: a second process must not fence the first.
pub(super) fn take_owner_lock(data_dir: &Path) -> Result<OwnerLock> {
    let path = data_dir.join("orbynd.lock");
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)?;
    let give_up = std::time::Instant::now() + OWNER_LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                let owner = std::fs::read_to_string(&path).ok();
                if owner_is_alive(owner.as_deref()) || std::time::Instant::now() >= give_up {
                    return Err(CoreError::DataDirLocked);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    // Own the unlock before either fallible PID write, including startup failures.
    let mut owner = OwnerLock(file);
    owner.0.set_len(0)?;
    owner
        .0
        .write_all(std::process::id().to_string().as_bytes())?;
    Ok(owner)
}

/// How long a lock whose owner has died may stay held. A child caught between fork and
/// exec when its parent died shares the lock until the exec finishes, and on macOS a
/// first exec can be scanned for seconds.
const OWNER_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

/// True when the lock file names a live process, or says nothing usable.
#[cfg(unix)]
fn owner_is_alive(owner: Option<&str>) -> bool {
    let Some(pid) = owner.and_then(|text| text.trim().parse::<i32>().ok()) else {
        return true;
    };
    // SAFETY: signal 0 delivers nothing; it only asks whether the process exists.
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Windows drops the lock with the process, and a child does not inherit it.
#[cfg(not(unix))]
fn owner_is_alive(_owner: Option<&str>) -> bool {
    true
}

/// Run directories can hold an MCP token, which died with its process anyway.
pub(super) fn clean_stale_run_dirs(runs_dir: &Path) {
    if let Err(error) = std::fs::remove_dir_all(runs_dir)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "could not clear old run directories");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::app::{Core, CoreConfig};

    #[cfg(unix)]
    #[test]
    fn the_data_directory_is_created_private_and_tightened_when_it_exists() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::testing::TempDir::new();
        let fresh = dir.path().join("fresh");
        let mut config = CoreConfig::new(fresh.clone(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        assert_eq!(
            std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(core);

        let existing = dir.path().join("existing");
        std::fs::create_dir(&existing).unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut config = CoreConfig::new(existing.clone(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        assert_eq!(
            std::fs::metadata(&existing).unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(core);
    }

    #[test]
    fn the_data_directory_has_one_owner_until_its_guard_is_dropped() {
        let dir = crate::testing::TempDir::new();
        let owner = take_owner_lock(dir.path()).unwrap();
        assert!(matches!(
            take_owner_lock(dir.path()),
            Err(CoreError::DataDirLocked)
        ));
        drop(owner);
        assert!(take_owner_lock(dir.path()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn releasing_the_owner_unlocks_a_file_description_inherited_by_a_child() {
        let dir = crate::testing::TempDir::new();
        let owner = take_owner_lock(dir.path()).unwrap();
        // dup shares the open file description, just as fork does before exec.
        let inherited = owner.0.try_clone().unwrap();
        assert!(matches!(
            take_owner_lock(dir.path()),
            Err(CoreError::DataDirLocked)
        ));
        drop(owner);
        let next = take_owner_lock(dir.path()).unwrap();
        // Closing the old child's copy must not unlock the new owner's file.
        drop(inherited);
        assert!(matches!(
            take_owner_lock(dir.path()),
            Err(CoreError::DataDirLocked)
        ));
        drop(next);
        assert!(take_owner_lock(dir.path()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_left_by_a_dead_owner_clears_and_a_live_owner_refuses_at_once() {
        let dir = crate::testing::TempDir::new();
        let path = dir.path().join("orbynd.lock");
        let holder = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .unwrap();
        holder.lock().unwrap();

        std::fs::write(&path, std::process::id().to_string()).unwrap();
        let started = std::time::Instant::now();
        assert!(matches!(
            take_owner_lock(dir.path()),
            Err(CoreError::DataDirLocked)
        ));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));

        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let dead = gone.id();
        gone.wait().unwrap();
        std::fs::write(&path, dead.to_string()).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(holder);
        });
        let file = take_owner_lock(dir.path()).unwrap();
        release.join().unwrap();
        drop(file);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            std::process::id().to_string()
        );
    }
}
