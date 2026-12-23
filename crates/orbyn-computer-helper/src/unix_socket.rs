//! Hardened Unix domain socket binding, lockfile ownership, peer UID verification,
//! token-file permission enforcement, and parent-PID liveness checks.

#![cfg(unix)]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tokio::net::{UnixListener, UnixStream};

static UMASK_LOCK: Mutex<()> = Mutex::new(());

struct UmaskGuard {
    previous: libc::mode_t,
}

impl UmaskGuard {
    fn set(mask: libc::mode_t) -> Self {
        // SAFETY: serialized by `UMASK_LOCK`; `umask` always succeeds and returns previous mask.
        let previous = unsafe { libc::umask(mask) };
        Self { previous }
    }
}

impl Drop for UmaskGuard {
    fn drop(&mut self) {
        // SAFETY: restores the prior process umask while `UMASK_LOCK` is still held.
        unsafe {
            libc::umask(self.previous);
        }
    }
}

fn open_verified_token_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("token file {} must be a regular file", path.display()),
        ));
    }
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let euid = unsafe { libc::geteuid() };
    if meta.uid() != euid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "token file {} is owned by uid {}, expected {euid}",
                path.display(),
                meta.uid()
            ),
        ));
    }
    let mode = meta.mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "token file {} has unsafe permissions {:04o}; expected 0600",
                path.display(),
                mode
            ),
        ));
    }
    Ok(file)
}

/// Reads and trims a bearer token from `path` via a single `O_NOFOLLOW | O_CLOEXEC` open and
/// `fstat` verification (regular file, current EUID ownership, mode `0600` or stricter).
pub fn read_token_file(path: &Path) -> io::Result<String> {
    let mut file = open_verified_token_file(path)?;
    let mut raw = String::new();
    file.read_to_string(&mut raw)?;
    let trimmed = raw.trim_end_matches(['\r', '\n']).to_owned();
    if trimmed.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "helper token file is empty",
        ));
    }
    Ok(trimmed)
}

/// Validates that `path` opens without following symlinks and is a regular file owned by the
/// current effective UID with no group or world permission bits (`mode & 0o077 == 0`).
pub fn verify_token_file_permissions(path: &Path) -> io::Result<()> {
    let _ = open_verified_token_file(path)?;
    Ok(())
}

/// Verifies that the remote peer connected to `stream` runs under the exact same effective UID
/// using `LOCAL_PEERCRED` on macOS and `SO_PEERCRED` on Linux.
pub fn verify_peer_same_uid(stream: &UnixStream) -> io::Result<()> {
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let expected_uid = unsafe { libc::geteuid() };
    let peer_uid = peer_effective_uid(stream)?;
    if peer_uid != expected_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("rejected helper IPC peer uid {peer_uid} (expected {expected_uid})"),
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn peer_effective_uid(stream: &UnixStream) -> io::Result<libc::uid_t> {
    let mut cred: libc::xucred = unsafe { std::mem::zeroed() };
    let expected_len = std::mem::size_of::<libc::xucred>();
    let mut len = expected_len as libc::socklen_t;
    // SAFETY: `stream.as_raw_fd()` is a live Unix socket fd; `cred` and `len` match `LOCAL_PEERCRED`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERCRED,
            (&raw mut cred).cast(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if (len as usize) < expected_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("short LOCAL_PEERCRED struct ({len} < {expected_len})"),
        ));
    }
    if cred.cr_version != libc::XUCRED_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unexpected LOCAL_PEERCRED version {}", cred.cr_version),
        ));
    }
    Ok(cred.cr_uid)
}

#[cfg(target_os = "linux")]
fn peer_effective_uid(stream: &UnixStream) -> io::Result<libc::uid_t> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let expected_len = std::mem::size_of::<libc::ucred>();
    let mut len = expected_len as libc::socklen_t;
    // SAFETY: `stream.as_raw_fd()` is a live Unix socket fd; `cred` and `len` match `SO_PEERCRED`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if (len as usize) < expected_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("short SO_PEERCRED struct ({len} < {expected_len})"),
        ));
    }
    Ok(cred.uid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn peer_effective_uid(stream: &UnixStream) -> io::Result<libc::uid_t> {
    Ok(stream.peer_cred()?.uid())
}

/// Owned Unix domain socket listener paired with an exclusive lockfile and automatic socket unlink.
pub struct BoundUnixListener {
    listener: UnixListener,
    socket_path: PathBuf,
    _lock_file: File,
}

impl BoundUnixListener {
    /// Creates parent directories (`0700`), acquires an exclusive non-blocking lockfile to prevent
    /// clobbering another live instance, removes any stale socket, binds `socket_path` under a
    /// temporary `0177` umask, and reinforces the socket mode to `0600`.
    pub fn bind(socket_path: &Path) -> io::Result<Self> {
        if let Some(parent) = socket_path.parent()
            && !parent.as_os_str().is_empty()
        {
            ensure_secure_parent_dir(parent)?;
        }

        // SAFETY: `geteuid` takes no arguments and cannot fail.
        let euid = unsafe { libc::geteuid() };
        let lock_path = lock_path_for(socket_path);
        let lock_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&lock_path)?;
        let lock_meta = lock_file.metadata()?;
        if !lock_meta.file_type().is_file() || lock_meta.uid() != euid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "lock file {} must be a regular file owned by uid {euid}",
                    lock_path.display()
                ),
            ));
        }
        // SAFETY: `lock_file` is an open file descriptor owned by this process.
        if unsafe { libc::fchmod(lock_file.as_raw_fd(), 0o600) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `lock_file` is an open file descriptor owned by this process.
        let flock_rc = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if flock_rc != 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock
                || err.raw_os_error() == Some(libc::EWOULDBLOCK)
            {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!(
                        "helper socket {} is already owned by another live instance",
                        socket_path.display()
                    ),
                ));
            }
            return Err(err);
        }

        if let Ok(meta) = fs::symlink_metadata(socket_path) {
            if meta.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "socket path {} points to a directory",
                        socket_path.display()
                    ),
                ));
            }
            fs::remove_file(socket_path)?;
        }

        let listener = {
            let _umask_lock = UMASK_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let _umask_guard = UmaskGuard::set(0o177);
            UnixListener::bind(socket_path)?
        };
        fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600))?;

        Ok(Self {
            listener,
            socket_path: socket_path.to_path_buf(),
            _lock_file: lock_file,
        })
    }

    pub fn listener(&self) -> &UnixListener {
        &self.listener
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

impl Drop for BoundUnixListener {
    fn drop(&mut self) {
        // Unlink only the socket; keep the lockfile inode intact so a racing successor never
        // locks a different inode than the one currently held by a peer.
        let _ = fs::remove_file(&self.socket_path);
    }
}

fn ensure_secure_parent_dir(parent: &Path) -> io::Result<()> {
    if !parent.exists() {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(parent)?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        return Ok(());
    }
    let meta = fs::symlink_metadata(parent)?;
    if !meta.file_type().is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "socket parent {} must be a real directory (not a symlink)",
                parent.display()
            ),
        ));
    }
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let euid = unsafe { libc::geteuid() };
    let mode = meta.mode();
    let is_sticky = mode & 0o1000 != 0;
    if !is_sticky {
        if meta.uid() != euid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "socket parent {} is owned by uid {}, expected {euid}",
                    parent.display(),
                    meta.uid()
                ),
            ));
        }
        if mode & 0o002 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "socket parent {} is world-writable without sticky bit ({:04o})",
                    parent.display(),
                    mode & 0o777
                ),
            ));
        }
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn lock_path_for(socket_path: &Path) -> PathBuf {
    let mut os = socket_path.as_os_str().to_os_string();
    os.push(".lock");
    PathBuf::from(os)
}

/// Checks whether the supervising logical owner PID (`--parent-pid`) is still alive.
///
/// Note: Under macOS LaunchServices (`/usr/bin/open -a`), `getppid()` is always `1` (`launchd`)
/// even while the supervising `orbynd` process is alive, so liveness MUST probe `parent_pid`
/// directly via `kill(pid, 0)` rather than checking `getppid() == 1`.
pub fn is_parent_alive(parent_pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(parent_pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    // SAFETY: `kill(pid, 0)` performs an existence/permission check without delivering a signal.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}
