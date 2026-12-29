//! Exclusive filesystem operations on checked parents. No overwrite fallback.

use super::Location;
use std::io;

#[cfg(unix)]
fn name(location: &Location) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(
        location
            .path
            .file_name()
            .ok_or(io::ErrorKind::InvalidInput)?
            .as_bytes(),
    )
    .map_err(|_| io::ErrorKind::InvalidInput.into())
}

#[cfg(unix)]
fn result(code: libc::c_int) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(unix)]
pub(super) fn create_handle(at: &Location) -> io::Result<std::fs::File> {
    // Staged edits may contain private data. Never expose bytes under the
    // new-file defaults, even briefly, before restoring the destination mode.
    create_with_mode(at, 0o600)
}

#[cfg(unix)]
fn create_with_mode(at: &Location, mode: libc::c_uint) -> io::Result<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let name = name(at)?;
    // SAFETY: the parent descriptor and NUL-terminated name live through openat.
    // O_EXCL refuses every existing entry, including a link, without overwriting.
    let fd = unsafe {
        libc::openat(
            at.parent().as_raw_fd(),
            name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            mode,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful openat returned a new owned descriptor, transferred once.
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

#[cfg(unix)]
pub(super) fn create_directory(at: &Location) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let name = name(at)?;
    // SAFETY: borrowed live parent and owned NUL-terminated leaf name.
    result(unsafe { libc::mkdirat(at.parent().as_raw_fd(), name.as_ptr(), 0o777) })
}

#[cfg(unix)]
pub(super) fn delete(at: &Location, directory: bool) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let name = name(at)?;
    let flags = if directory { libc::AT_REMOVEDIR } else { 0 };
    // SAFETY: borrowed live parent and owned NUL-terminated leaf name. unlinkat
    // never follows the final link; AT_REMOVEDIR removes empty directories only.
    result(unsafe { libc::unlinkat(at.parent().as_raw_fd(), name.as_ptr(), flags) })
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn move_entry(from: &Location, to: &Location) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let (source, dest) = (name(from)?, name(to)?);
    let (source_fd, dest_fd) = (from.parent().as_raw_fd(), to.parent().as_raw_fd());
    #[cfg(target_os = "macos")]
    // SAFETY: both descriptors and NUL-terminated leaf names live through the call.
    // RENAME_EXCL atomically refuses an occupied destination, including folders.
    let code = unsafe {
        libc::renameatx_np(
            source_fd,
            source.as_ptr(),
            dest_fd,
            dest.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[cfg(target_os = "linux")]
    // SAFETY: same descriptor/name ownership as above; no flags allow replacement.
    let code = unsafe {
        libc::renameat2(
            source_fd,
            source.as_ptr(),
            dest_fd,
            dest.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    result(code).map_err(unsupported)
}

/// A file system that cannot do an exclusive rename (an old kernel, FUSE, some network
/// shares) answers with one of a few errors. They become `Unsupported`, so the person sees
/// that the folder cannot move files safely instead of a raw system error, and nothing falls
/// back to a rename that could overwrite.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(in crate::project::explorer) fn unsupported(error: io::Error) -> io::Error {
    let code = error.raw_os_error();
    if code
        .is_some_and(|code| code == libc::ENOSYS || code == libc::ENOTSUP || code == libc::EINVAL)
    {
        return io::ErrorKind::Unsupported.into();
    }
    error
}

#[cfg(windows)]
pub(super) fn create_handle(at: &Location) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&at.path)
}

pub(super) fn create_file(at: &Location) -> io::Result<()> {
    #[cfg(unix)]
    let file = create_with_mode(at, 0o666);
    #[cfg(windows)]
    let file = create_handle(at);
    file.map(drop)
}

#[cfg(unix)]
pub(super) fn replace(from: &Location, to: &Location) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let (source, dest) = (name(from)?, name(to)?);
    // SAFETY: both checked parent descriptors and both C strings outlive renameat.
    result(unsafe {
        libc::renameat(
            from.parent().as_raw_fd(),
            source.as_ptr(),
            to.parent().as_raw_fd(),
            dest.as_ptr(),
        )
    })
}

#[cfg(windows)]
pub(super) fn replace(from: &Location, to: &Location) -> io::Result<()> {
    std::fs::rename(&from.path, &to.path)
}

#[cfg(windows)]
pub(super) fn create_directory(at: &Location) -> io::Result<()> {
    std::fs::create_dir(&at.path)
}

#[cfg(windows)]
pub(super) fn delete(at: &Location, directory: bool) -> io::Result<()> {
    if directory {
        std::fs::remove_dir(&at.path)
    } else {
        std::fs::remove_file(&at.path)
    }
}

#[cfg(windows)]
pub(super) fn move_entry(from: &Location, to: &Location) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let source: Vec<u16> = from.path.as_os_str().encode_wide().chain(Some(0)).collect();
    let dest: Vec<u16> = to.path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: both UTF-16 buffers are NUL-terminated and remain alive throughout.
    // Zero flags refuses an existing destination and cross-volume copy fallback.
    if unsafe { MoveFileExW(source.as_ptr(), dest.as_ptr(), 0) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub(super) fn move_entry(_: &Location, _: &Location) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Whether `a` and `b` refer to the exact same existing filesystem entry.
pub(super) fn same_entry(a: &std::path::Path, b: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) {
            (Ok(ma), Ok(mb)) => (ma.dev(), ma.ino()) == (mb.dev(), mb.ino()),
            _ => false,
        }
    }
    #[cfg(windows)]
    {
        if std::fs::symlink_metadata(a).is_err() || std::fs::symlink_metadata(b).is_err() {
            return false;
        }
        match (crate::util::canonicalize(a), crate::util::canonicalize(b)) {
            (Ok(ca), Ok(cb)) => ca == cb,
            _ => false,
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (a, b);
        false
    }
}

/// Detects a same-parent rename where the leaf differs only in letter case and both
/// spellings point to the same existing filesystem entry (e.g. `Foo.ts` -> `foo.ts`
/// on case-insensitive APFS or NTFS).
pub(super) fn is_case_only_rename(source: &Location, dest: &Location) -> bool {
    let (Some(parent), Some(dest_parent)) = (source.path.parent(), dest.path.parent()) else {
        return false;
    };
    if parent != dest_parent && !same_entry(parent, dest_parent) {
        return false;
    }
    let (Some(src_name), Some(dest_name)) = (source.path.file_name(), dest.path.file_name()) else {
        return false;
    };
    if src_name == dest_name
        || src_name.to_string_lossy().to_lowercase() != dest_name.to_string_lossy().to_lowercase()
    {
        return false;
    }
    if !same_entry(&source.path, &dest.path) {
        return false;
    }
    // On case-sensitive filesystems, two distinct hardlinks share `(dev, ino)` while both exact
    // directory entries exist in `parent`. Refuse via normal exclusive rename instead of moving
    // `source` away first.
    let Ok(entries) = std::fs::read_dir(parent) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        if entry.file_name() == dest_name {
            return false;
        }
    }
    true
}

/// Two-step exclusive rename via a unique sibling temporary name, rolling back if step 2 fails.
pub(super) fn move_via_temp(from: &Location, temp: &Location, to: &Location) -> io::Result<()> {
    move_entry(from, temp)?;
    if let Err(error) = move_entry(temp, to) {
        if let Err(rollback) = move_entry(temp, from) {
            let temp_name = temp
                .path
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_default();
            tracing::warn!(
                from = %from.path.display(),
                to = %to.path.display(),
                temp = %temp.path.display(),
                %error,
                %rollback,
                "case-only rename failed and rollback could not restore original path"
            );
            return Err(io::Error::other(format!(
                "{error}; rollback failed ({rollback}); entry remains at '{temp_name}'"
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(all(unix, test))]
#[test]
fn save_handle_is_private_before_its_first_write() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let parent = std::fs::File::open(dir.path()).unwrap();
    let temp = Location {
        rel: String::new(),
        path: dir.path().join(".orbyn-save-test"),
        parents: vec![(dir.path().to_path_buf(), parent)],
    };
    let handle = create_handle(&temp).unwrap();
    let metadata = handle.metadata().unwrap();
    assert_eq!(metadata.len(), 0);
    assert_eq!(metadata.permissions().mode() & 0o077, 0);
}

#[test]
fn move_via_temp_rolls_back_when_second_step_fails() {
    let dir = crate::testing::TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    let guard = super::Guard::new(&root, &root.join("data"), None).unwrap();
    let src_path = root.join("src.txt");
    let dst_path = root.join("occupied.txt");
    let tmp_path = root.join(".orbyn-rename-test");
    std::fs::write(&src_path, "source-data").unwrap();
    std::fs::write(&dst_path, "existing-data").unwrap();

    let loc = |path: std::path::PathBuf| Location {
        rel: String::new(),
        path,
        parents: vec![(root.clone(), guard.write_dir(&root).unwrap())],
    };
    let err = move_via_temp(
        &loc(src_path.clone()),
        &loc(tmp_path.clone()),
        &loc(dst_path.clone()),
    )
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&src_path).unwrap(), "source-data");
    assert_eq!(std::fs::read_to_string(&dst_path).unwrap(), "existing-data");
    assert!(!tmp_path.exists());
}

#[cfg(unix)]
#[test]
fn distinct_hardlinks_differing_only_in_case_are_not_treated_as_case_only_rename() {
    let dir = crate::testing::TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    let upper = root.join("Foo.ts");
    let lower = root.join("foo.ts");
    std::fs::write(&upper, "shared\n").unwrap();
    if std::fs::hard_link(&upper, &lower).is_err() {
        // Case-insensitive volume (e.g. default APFS): distinct case-variant hardlinks cannot
        // coexist in the same directory; verify a single entry IS detected as case-only.
        let guard = super::Guard::new(&root, &root.join("data"), None).unwrap();
        let src = Location::new(&guard, "Foo.ts").unwrap();
        let dst = Location::new(&guard, "foo.ts").unwrap();
        assert!(is_case_only_rename(&src, &dst));
        return;
    }
    let guard = super::Guard::new(&root, &root.join("data"), None).unwrap();
    let src = Location::new(&guard, "Foo.ts").unwrap();
    let dst = Location::new(&guard, "foo.ts").unwrap();
    assert!(
        !is_case_only_rename(&src, &dst),
        "distinct hardlinks must fail atomically instead of taking the temp-move path"
    );
    let err = super::apply(
        &guard,
        &orbyn_contracts::ExplorerFileAction::Move {
            path: "Foo.ts".into(),
            destination: "foo.ts".into(),
        },
    )
    .unwrap_err();
    assert!(matches!(err, crate::error::CoreError::Invalid(_)));
    assert_eq!(std::fs::read_to_string(&upper).unwrap(), "shared\n");
    assert_eq!(std::fs::read_to_string(&lower).unwrap(), "shared\n");
}
