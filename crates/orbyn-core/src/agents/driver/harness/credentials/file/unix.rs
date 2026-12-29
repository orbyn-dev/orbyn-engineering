//! All leaf operations use the same checked directory descriptor.
use super::Open;
use std::ffi::CString;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

pub(super) fn directory(path: &Path, create: bool) -> io::Result<File> {
    if create {
        match DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => File::open(super::parent(path)?)?.sync_all()?,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
    }
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    check(dir, true)
}

fn check(file: File, directory: bool) -> io::Result<File> {
    let m = file.metadata()?;
    let mode = if directory { 0o700 } else { 0o600 };
    // SAFETY: geteuid has no preconditions.
    if m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o7777 != mode
        || (!directory && (!m.is_file() || m.nlink() != 1))
    {
        return Err(ErrorKind::PermissionDenied.into());
    }
    #[cfg(target_os = "macos")]
    require_mode_only(&file)?;
    Ok(file)
}

fn leaf(path: &Path) -> io::Result<CString> {
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    Ok(CString::new(name.as_encoded_bytes())?)
}

pub(super) fn open(dir: &File, path: &Path, mode: Open) -> io::Result<File> {
    let name = leaf(path)?;
    let flags = match mode {
        Open::Read => libc::O_RDONLY,
        Open::Lock => libc::O_RDWR | libc::O_CREAT,
        Open::Stage => libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
    } | libc::O_NOFOLLOW
        | libc::O_NONBLOCK
        | libc::O_CLOEXEC;
    // SAFETY: live parent and terminated leaf; exclusive creation for staging.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, 0o600u32) };
    if fd < 0 {
        let e = io::Error::last_os_error();
        return Err(if e.raw_os_error() == Some(libc::ELOOP) {
            ErrorKind::PermissionDenied.into()
        } else {
            e
        });
    }
    // SAFETY: openat returned an owned file descriptor, transferred once.
    check(unsafe { File::from_raw_fd(fd) }, false)
}

pub(super) fn publish(dir: &File, stage: &Path, path: &Path) -> io::Result<()> {
    let (from, to) = (leaf(stage)?, leaf(path)?);
    let fd = dir.as_raw_fd();
    // SAFETY: both leaves and their common parent live through the call.
    if unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn sync(dir: &File) -> io::Result<()> {
    dir.sync_all()
}

pub(super) fn discard(dir: &File, stage: &Path) {
    if let Ok(name) = leaf(stage) {
        // SAFETY: live parent and terminated name of our own staging file.
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0);
        }
    }
}

// macOS extended ACLs can grant additional access despite owner-only mode.
// Reject any extended ACL, including one inherited at creation.
#[cfg(target_os = "macos")]
fn require_mode_only(file: &File) -> io::Result<()> {
    unsafe extern "C" {
        fn acl_get_fd_np(fd: i32, kind: i32) -> *mut libc::c_void;
        fn acl_free(acl: *mut libc::c_void) -> i32;
    }
    // SAFETY: sys/acl.h returns an owned ACL or ENOENT for no extended ACL.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
    if !acl.is_null() {
        unsafe {
            acl_free(acl);
        }
    } else if io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
        return Ok(());
    }
    Err(ErrorKind::PermissionDenied.into())
}
