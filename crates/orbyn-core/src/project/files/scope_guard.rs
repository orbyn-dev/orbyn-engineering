use std::path::{Component, Path, PathBuf};

use orbyn_contracts::{ExplorerEntryKind, FileMetadata, Thread};

use crate::error::{CoreError, Result};
use crate::governance::approvals::WriteScope;
use crate::store::thread_repos::ThreadRepoRecord;
use crate::util::sha256_hex;

#[cfg(target_os = "macos")]
pub(crate) fn opened_path(file: &std::fs::File) -> std::io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStringExt;
    let mut bytes = [0u8; libc::PATH_MAX as usize];
    // SAFETY: this file owns a live fd and F_GETPATH writes at most PATH_MAX
    // bytes into this initialized writable buffer. No descriptor is transferred.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, bytes.as_mut_ptr()) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    let name = std::ffi::CStr::from_bytes_until_nul(&bytes)
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(
        name.to_bytes().to_vec(),
    )))
}

#[cfg(windows)]
pub(crate) fn opened_path(file: &std::fs::File) -> std::io::Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };
    let mut buffer = vec![0u16; 32768];
    // SAFETY: the handle remains owned by file and the UTF-16 buffer has exactly
    // the passed writable capacity. This API does not close or take the handle.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            32768,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    };
    if length == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if length as usize >= buffer.len() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let path = std::ffi::OsString::from_wide(&buffer[..length as usize]);
    // Normalize only the prefix; never reopen a returned path to authorize bytes.
    let path = path
        .to_str()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
    Ok(PathBuf::from(crate::util::strip_verbatim(path)))
}

#[cfg(target_os = "linux")]
pub(crate) fn opened_path(file: &std::fs::File) -> std::io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub(crate) fn opened_path(_: &std::fs::File) -> std::io::Result<PathBuf> {
    Err(std::io::ErrorKind::Unsupported.into())
}

pub(super) fn scope_of(data_dir: &Path, root: &Path, thread: &Thread) -> WriteScope {
    let checkout = PathBuf::from(&thread.cwd);
    WriteScope {
        excluded: if checkout == root {
            vec![root.join("repo")]
        } else {
            Vec::new()
        },
        engine_cwd: checkout.clone(),
        checkout,
        data_dir: Some(data_dir.to_path_buf()),
    }
}

/// True when any part of `path` names Git's folder, in any case, because a
/// case-insensitive disk finds `.GIT` too.
pub(crate) fn names_git(path: &Path) -> bool {
    path.components().any(|part| {
        matches!(part, Component::Normal(name)
            if name.to_string_lossy().eq_ignore_ascii_case(".git"))
    })
}

/// True when `path` reaches Git's folder through a link or another spelling.
fn lands_in_git(scope: &WriteScope, path: &str) -> bool {
    let Ok(checkout) = crate::util::canonicalize(&scope.checkout) else {
        return true;
    };
    scope
        .resolved(path)
        .is_none_or(|real| real.strip_prefix(&checkout).map_or(true, names_git))
}

/// Resolves a relative path inside the checkout, or refuses it.
pub(crate) fn inside(scope: &WriteScope, path: &str) -> Result<PathBuf> {
    let relative = Path::new(path);
    if relative.is_absolute()
        || names_git(relative)
        || !scope.permits(path)
        || lands_in_git(scope, path)
    {
        return Err(CoreError::Invalid(
            "That path is outside this checkout.".into(),
        ));
    }
    Ok(scope.checkout.join(relative))
}

/// Opens the resolved file without following a link at the last step, then checks the
/// path again. That way a folder swapped for a link after the first check cannot point
/// this read somewhere else.
pub(crate) fn open_inside(
    scope: &WriteScope,
    path: &str,
    full: &Path,
) -> Result<(std::fs::File, std::fs::Metadata)> {
    let resolved = crate::util::canonicalize(full)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let refused = || CoreError::Invalid("That path is outside this checkout.".into());
    let file = options.open(&resolved).map_err(|_| refused())?;
    let opened = file.metadata()?;
    if !opened.is_file() || !scope.permits(path) {
        return Err(refused());
    }
    Ok((file, opened))
}

pub(super) fn revision_of(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

/// What one entry of a checkout is, from its own record: kind, size, permissions and
/// time. Nothing is read and the entry is not opened, so a device, pipe or socket can
/// be described without a reader blocking on it. Only a final link can lead elsewhere,
/// and its target is judged, never returned.
pub(super) fn describe(scope: &WriteScope, path: &str, full: &Path) -> Result<FileMetadata> {
    let meta = match std::fs::symlink_metadata(full) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(FileMetadata {
                path: path.to_owned(),
                exists: false,
                kind: None,
                size: 0,
                mode: None,
                read_only: false,
                modified: None,
                inside: true,
            });
        }
        Err(error) => return Err(error.into()),
    };
    let (mode, read_only) = permissions_of(&meta);
    Ok(FileMetadata {
        path: path.to_owned(),
        exists: true,
        kind: entry_kind(&meta),
        size: meta.len(),
        mode,
        read_only,
        modified: meta.modified().ok().and_then(modified_time),
        // A plain file or folder is where it says it is; only a link has a target.
        inside: !meta.file_type().is_symlink() || link_lands_inside(scope, full),
    })
}

/// The entry's own kind, or `None` for a device, pipe or socket, which is never opened.
fn entry_kind(meta: &std::fs::Metadata) -> Option<ExplorerEntryKind> {
    let kind = meta.file_type();
    if kind.is_symlink() {
        Some(ExplorerEntryKind::Symlink)
    } else if kind.is_dir() {
        Some(ExplorerEntryKind::Directory)
    } else if kind.is_file() {
        Some(ExplorerEntryKind::File)
    } else {
        None
    }
}

/// Permission bits and the read-only flag the platform reports. Unix has mode bits;
/// Windows reports only the read-only attribute, so its `mode` is `None`.
fn permissions_of(meta: &std::fs::Metadata) -> (Option<u32>, bool) {
    let read_only = meta.permissions().readonly();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (Some(meta.permissions().mode() & 0o777), read_only)
    }
    #[cfg(not(unix))]
    {
        (None, read_only)
    }
}

/// The contract's timestamp form, RFC 3339 UTC.
fn modified_time(at: std::time::SystemTime) -> Option<String> {
    let seconds = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    time::OffsetDateTime::from_unix_timestamp(i64::try_from(seconds).ok()?)
        .ok()?
        .format(&time::format_description::well_known::Rfc3339)
        .ok()
}

/// Where a final link lands, links followed: inside the checkout and out of the places a
/// file read refuses. A target that names another machine is never resolved, so no host
/// is contacted, and one that does not exist answers `false`.
pub(super) fn link_lands_inside(scope: &WriteScope, full: &Path) -> bool {
    let Ok(target) = std::fs::read_link(full) else {
        return false;
    };
    // A relative link is read from the folder holding it, as the system reads it.
    let target = match full.parent() {
        Some(parent) if !target.is_absolute() => parent.join(&target),
        _ => target,
    };
    if crate::project::outside_files::reaches_remote(&target) {
        return false;
    }
    let (Ok(real), Ok(checkout)) = (
        crate::util::canonicalize(&target),
        crate::util::canonicalize(&scope.checkout),
    ) else {
        return false;
    };
    let Ok(relative) = real.strip_prefix(&checkout) else {
        return false;
    };
    !names_git(relative)
        && !scope.excluded.iter().any(|excluded| {
            crate::util::canonicalize(excluded).is_ok_and(|excluded| real.starts_with(excluded))
        })
}

/// Whether two path segments name the same entry, as the platform compares them.
fn same_name(left: &std::ffi::OsStr, right: &std::ffi::OsStr) -> bool {
    if cfg!(windows) {
        left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase()
    } else {
        left == right
    }
}

/// A model can repeat the selected workspace suffix in a relative link. Prefer
/// the longest matching suffix, but only when its stripped target is a real file.
pub(super) fn repeated_workspace_path(cwd: &Path, path: &Path) -> Option<PathBuf> {
    let cwd: Vec<_> = cwd
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();
    let parts: Vec<_> = path.components().collect();
    if !parts
        .iter()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    for count in (1..=cwd.len().min(parts.len().saturating_sub(1))).rev() {
        let matches = cwd[cwd.len() - count..]
            .iter()
            .zip(&parts[..count])
            .all(|(left, right)| same_name(left, right.as_os_str()));
        if matches {
            return Some(parts[count..].iter().collect());
        }
    }
    None
}

/// The repository a task-folder reference names with its first segment: a thread's worktrees sit in the
/// task folder, so `planner/src/x.ts` is the `planner` repository's `src/x.ts`. Answers that repository and
/// the path inside its worktree; a path whose first segment is no repository's folder is no reference to one.
pub(super) fn task_folder_repository<'a>(
    repos: &'a [ThreadRepoRecord],
    path: &Path,
) -> Option<(&'a ThreadRepoRecord, PathBuf)> {
    let mut parts = path.components();
    // A reference may spell out the folder it is already relative to (`./planner/src/x.ts`); the leading `.` is
    // not a segment of it. An absolute path and a `..` stay what they are and name no repository.
    let first = match parts.next() {
        Some(Component::CurDir) => parts.next(),
        other => other,
    };
    let Some(Component::Normal(first)) = first else {
        return None;
    };
    let repository = repos.iter().find(|repo| {
        Path::new(&repo.worktree_path)
            .file_name()
            .is_some_and(|folder| same_name(folder, first))
    })?;
    Some((repository, parts.as_path().to_path_buf()))
}

pub(super) fn navigation_file(scope: &WriteScope, target: &Path) -> Option<String> {
    let cwd = crate::util::canonicalize(&scope.checkout).ok()?;
    let target = crate::governance::approvals::resolve_existing(target)?;
    let relative = target.strip_prefix(cwd).ok()?;
    let path = relative.to_string_lossy().replace('\\', "/");
    let full = inside(scope, &path).ok()?;
    std::fs::symlink_metadata(full)
        .ok()?
        .is_file()
        .then_some(path)
}
