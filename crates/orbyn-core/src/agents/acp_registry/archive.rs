use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use tokio::process::Command;

use super::*;
use crate::error::{CoreError, Result};

/// A relative command inside the install folder.
pub(super) fn command_path(root: &Path, cmd: &str) -> Result<PathBuf> {
    let refused = || CoreError::Unsupported("That agent's command is not inside its files.".into());
    let relative = Path::new(cmd);
    let plain = relative
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if !plain {
        return Err(refused());
    }
    let full = crate::util::canonicalize(&root.join(relative)).map_err(|_| refused())?;
    let base = crate::util::canonicalize(root)?;
    if !full.starts_with(&base) || !full.is_file() {
        return Err(refused());
    }
    Ok(full)
}

/// Fails if anything extracted is a link leading out, so a bad archive cannot aim the
/// install at another file.
pub(super) fn check_tree(root: &Path) -> Result<()> {
    let base = crate::util::canonicalize(root)?;
    let mut folders = vec![base.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                let target = crate::util::canonicalize(&entry.path());
                if !target.is_ok_and(|target| target.starts_with(&base)) {
                    return Err(CoreError::Unsupported(
                        "That archive holds a link out of its own folder.".into(),
                    ));
                }
            } else if kind.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    Ok(())
}

pub(super) fn unsafe_archive_error() -> CoreError {
    CoreError::Unsupported("That agent's archive contains an unsafe path.".into())
}

pub(super) fn validate_archive_entry_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains('\0') || name.starts_with('/') || name.starts_with('\\') {
        return Err(unsafe_archive_error());
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(unsafe_archive_error());
    }
    if name.split(['/', '\\']).any(|segment| segment == "..") {
        return Err(unsafe_archive_error());
    }
    if Path::new(name).components().any(|component| {
        matches!(
            component,
            Component::Prefix(_) | Component::RootDir | Component::ParentDir
        )
    }) {
        return Err(unsafe_archive_error());
    }
    Ok(())
}

pub(super) fn validate_tar_gz_entries(archive: &Path) -> Result<()> {
    let file = std::fs::File::open(archive)?;
    let decoder = GzDecoder::new(BufReader::new(file));
    let mut tar = tar::Archive::new(decoder);
    let entries = tar.entries().map_err(|_| {
        CoreError::EngineUnavailable("That agent's archive could not be read.".into())
    })?;
    for (count, entry) in entries.enumerate() {
        if count >= MAX_ARCHIVE_ENTRIES {
            return Err(CoreError::Unsupported(
                "That agent's archive has too many entries.".into(),
            ));
        }
        let entry = entry.map_err(|_| {
            CoreError::EngineUnavailable("That agent's archive could not be read.".into())
        })?;
        let path_bytes = entry.path_bytes();
        let name = std::str::from_utf8(&path_bytes).map_err(|_| unsafe_archive_error())?;
        validate_archive_entry_name(name)?;
        if entry.header().entry_type().is_hard_link()
            && let Some(link_bytes) = entry.link_name_bytes()
        {
            let link = std::str::from_utf8(&link_bytes).map_err(|_| unsafe_archive_error())?;
            validate_archive_entry_name(link)?;
        }
    }
    Ok(())
}

pub(super) fn zip_entry_names(archive: &Path) -> Result<Vec<String>> {
    let invalid = || CoreError::EngineUnavailable("That agent's archive could not be read.".into());
    let mut file = std::fs::File::open(archive)?;
    let file_len = file.metadata()?.len();
    if file_len < 22 {
        return Err(invalid());
    }
    let tail_len = usize::try_from(file_len.min(22 + 65_535)).unwrap_or(22 + 65_535);
    file.seek(SeekFrom::Start(file_len - tail_len as u64))?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail)?;

    let eocd_pos = (0..=tail.len().saturating_sub(22))
        .rev()
        .find(|&pos| {
            &tail[pos..pos + 4] == b"PK\x05\x06"
                && usize::from(u16::from_le_bytes([tail[pos + 20], tail[pos + 21]]))
                    == tail.len() - pos - 22
        })
        .ok_or_else(invalid)?;

    let total_entries = u16::from_le_bytes([tail[eocd_pos + 10], tail[eocd_pos + 11]]);
    let cd_size = u32::from_le_bytes([
        tail[eocd_pos + 12],
        tail[eocd_pos + 13],
        tail[eocd_pos + 14],
        tail[eocd_pos + 15],
    ]);
    let cd_offset = u32::from_le_bytes([
        tail[eocd_pos + 16],
        tail[eocd_pos + 17],
        tail[eocd_pos + 18],
        tail[eocd_pos + 19],
    ]);
    if total_entries == u16::MAX || cd_size == u32::MAX || cd_offset == u32::MAX {
        return Err(CoreError::Unsupported(
            "That agent's archive format is not supported.".into(),
        ));
    }
    let cd_size_usize = usize::try_from(cd_size).map_err(|_| invalid())?;
    if cd_size_usize > MAX_ZIP_CENTRAL_DIR_BYTES
        || u64::from(cd_offset)
            .checked_add(u64::from(cd_size))
            .is_none_or(|end| end > file_len)
    {
        return Err(invalid());
    }

    file.seek(SeekFrom::Start(u64::from(cd_offset)))?;
    let mut cd = vec![0u8; cd_size_usize];
    file.read_exact(&mut cd)?;

    let mut names = Vec::with_capacity(usize::from(total_entries));
    let mut cursor = 0usize;
    for _ in 0..total_entries {
        if cursor + 46 > cd.len() || &cd[cursor..cursor + 4] != b"PK\x01\x02" {
            return Err(invalid());
        }
        let name_len = usize::from(u16::from_le_bytes([cd[cursor + 28], cd[cursor + 29]]));
        let extra_len = usize::from(u16::from_le_bytes([cd[cursor + 30], cd[cursor + 31]]));
        let comment_len = usize::from(u16::from_le_bytes([cd[cursor + 32], cd[cursor + 33]]));
        let name_start = cursor + 46;
        let next = name_start
            .checked_add(name_len)
            .and_then(|v| v.checked_add(extra_len))
            .and_then(|v| v.checked_add(comment_len))
            .ok_or_else(invalid)?;
        if next > cd.len() {
            return Err(invalid());
        }
        let name = std::str::from_utf8(&cd[name_start..name_start + name_len])
            .map_err(|_| unsafe_archive_error())?;
        names.push(name.to_owned());
        cursor = next;
    }
    Ok(names)
}

pub(super) fn validate_zip_entries(archive: &Path) -> Result<()> {
    for name in zip_entry_names(archive)? {
        validate_archive_entry_name(&name)?;
    }
    Ok(())
}

async fn validate_archive(archive: &Path, lower_name: &str) -> Result<()> {
    if lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz") {
        let archive = archive.to_path_buf();
        return tokio::task::spawn_blocking(move || validate_tar_gz_entries(&archive))
            .await
            .map_err(|_| CoreError::Internal("Archive check failed.".into()))?;
    }
    if lower_name.ends_with(".zip") {
        let archive = archive.to_path_buf();
        return tokio::task::spawn_blocking(move || validate_zip_entries(&archive))
            .await
            .map_err(|_| CoreError::Internal("Archive check failed.".into()))?;
    }
    if lower_name.ends_with(".tar.bz2") || lower_name.ends_with(".tbz2") {
        let mut command = Command::new("tar");
        command.arg("-tf").arg(archive);
        crate::host::child_env::for_tool(command.as_std_mut());
        command.kill_on_drop(true);
        let output = tokio::time::timeout(EXTRACT_TIMEOUT, command.output())
            .await
            .map_err(|_| {
                CoreError::EngineUnavailable(
                    "Inspecting that agent's archive took too long.".into(),
                )
            })??;
        if !output.status.success() {
            return Err(CoreError::EngineUnavailable(
                "That agent's archive could not be read.".into(),
            ));
        }
        for (count, line) in String::from_utf8_lossy(&output.stdout).lines().enumerate() {
            if count >= MAX_ARCHIVE_ENTRIES {
                return Err(CoreError::Unsupported(
                    "That agent's archive has too many entries.".into(),
                ));
            }
            let entry = line.trim_end_matches('\r');
            if !entry.is_empty() {
                validate_archive_entry_name(entry)?;
            }
        }
    }
    Ok(())
}

/// `tar` reads every form on macOS and Windows, and refuses `..` in names by default.
/// GNU `tar` has no zip, so Linux uses `unzip` for those.
pub(super) async fn extract(archive: &Path, name: &str, into: &Path) -> Result<()> {
    let lower = name.to_ascii_lowercase();
    let zip = lower.ends_with(".zip");
    let packed = zip
        || [".tar.gz", ".tgz", ".tar.bz2", ".tbz2"]
            .iter()
            .any(|end| lower.ends_with(end));
    if !packed {
        validate_archive_entry_name(name)?;
        let target = into.join(name);
        std::fs::rename(archive, target)?;
        return Ok(());
    }
    validate_archive(archive, &lower).await?;
    let mut command = if zip && cfg!(target_os = "linux") {
        let mut unzip = Command::new("unzip");
        unzip.arg("-q").arg(archive).arg("-d").arg(into);
        unzip
    } else {
        let mut tar = Command::new("tar");
        tar.arg("-xf").arg(archive).arg("-C").arg(into);
        tar
    };
    crate::host::child_env::for_tool(command.as_std_mut());
    command.kill_on_drop(true);
    let run = command.output();
    let finished = tokio::time::timeout(EXTRACT_TIMEOUT, run)
        .await
        .map_err(|_| {
            CoreError::EngineUnavailable("Unpacking that agent took too long.".into())
        })??;
    if !finished.status.success() {
        return Err(CoreError::EngineUnavailable(
            "That agent's archive could not be unpacked.".into(),
        ));
    }
    let _ = std::fs::remove_file(archive);
    Ok(())
}

pub(super) fn make_runnable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
