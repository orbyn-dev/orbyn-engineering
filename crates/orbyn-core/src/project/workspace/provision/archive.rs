use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use super::super::CLONE_SYMLINKS;
use crate::error::{CoreError, Result};
use crate::source_control::git::git;

/// The name a provisioned library has under the data folder.
pub(super) const LIBRARY_DIR: &str = "workspace";
/// A folder being built. Whatever has this name at startup was interrupted.
pub(super) const STAGING: &str = ".workspace-";
/// A library being replaced, until its `repo/` has moved across.
pub(super) const REPLACED: &str = ".workspace-old-";
/// Something unusable found where the library goes. Kept for a person to look at.
pub(super) const SET_ASIDE: &str = ".workspace-broken-";
/// The revision of a library made with no bundle, as in a bare `orbynd`.
pub(in crate::project::workspace) const UNBUNDLED: &str = "unbundled";
/// The revision of a library found with no record of where it came from.
pub(super) const UNKNOWN: &str = "unknown";
pub(super) const CLONE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
pub(super) const FIRST_ATTEMPT: Duration = Duration::from_secs(5);
pub(super) const LONGEST_GAP: Duration = Duration::from_secs(6 * 60 * 60);
/// How often a finished clone looks for a moment with no run.
const IDLE_POLL: Duration = Duration::from_secs(30);
/// Far more than the library holds: this bounds a damaged bundle.
const MAX_BUNDLE_ENTRIES: usize = 200_000;

pub(in crate::project::workspace) fn idle_poll() -> Duration {
    IDLE_POLL
}

/// Removes a staging folder however its owner ends.
pub(super) struct Staging(pub(super) PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(error) = cleanup_staging(&self.0, |path| std::fs::remove_dir_all(path)) {
            tracing::warn!(path = %self.0.display(), kind = ?error.kind(), os_error = ?error.raw_os_error(), error = %error, "could not remove owned library staging directory");
        }
    }
}

/// Kill requests can complete before Windows releases a helper's cwd or file
/// handles. Only fresh directories owned by `Staging` reach this boundary;
/// retries never change permissions or extend to another path.
pub(super) const STAGING_CLEANUP_BUDGET: Duration = Duration::from_secs(1);
const STAGING_CLEANUP_INTERVAL: Duration = Duration::from_millis(20);

pub(super) fn cleanup_staging(
    path: &Path,
    mut remove: impl FnMut(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let deadline = std::time::Instant::now() + STAGING_CLEANUP_BUDGET;
    loop {
        match remove(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if !transient_staging_error(&error) || remaining.is_zero() {
                    return Err(error);
                }
                std::thread::sleep(STAGING_CLEANUP_INTERVAL.min(remaining));
                if std::time::Instant::now() >= deadline {
                    return Err(error);
                }
            }
        }
    }
}

pub(super) fn transient_staging_error(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::DirectoryNotEmpty {
        return true;
    }
    // Access denied can describe a cwd still held by a terminating process.
    // Sharing/lock violations may have a different ErrorKind on Windows. An
    // enduring ACL/read-only error is returned after the same bounded grace;
    // no permission repair is attempted.
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// `<dir>/library.tar`, a `git archive` of the revision named in `<dir>/REVISION`.
pub(super) fn read_bundle(dir: &Path) -> Option<(PathBuf, String)> {
    let archive = dir.join("library.tar");
    let revision = std::fs::read_to_string(dir.join("REVISION")).ok()?;
    let revision = revision.trim();
    (archive.is_file() && !revision.is_empty()).then(|| (archive, revision.to_owned()))
}

/// The path of an entry inside `into`, or `None` for one that would leave it.
fn inside(into: &Path, name: &Path) -> Option<PathBuf> {
    let plain = name
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    (plain && name.components().next().is_some()).then(|| into.join(name))
}

/// True when a link at `link` pointing to `target` stays inside `into`.
pub(super) fn link_stays_inside(into: &Path, link: &Path, target: &Path) -> bool {
    let Some(mut place) = link.parent().map(Path::to_path_buf) else {
        return false;
    };
    for part in target.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => place.push(name),
            Component::ParentDir => {
                if !place.pop() {
                    return false;
                }
            }
            _ => return false,
        }
    }
    place.starts_with(into)
}

/// Makes a link, or where the OS will not allow one, what Git leaves in that case: a
/// text file holding the target. `native_skills_available` then reports the MCP route.
fn make_link(link: &Path, target: &Path) -> Result<()> {
    if create_link(link, target).is_err() {
        std::fs::write(link, target.to_string_lossy().replace('\\', "/"))?;
    }
    Ok(())
}

#[cfg(unix)]
fn create_link(link: &Path, target: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn create_link(link: &Path, target: &Path) -> std::io::Result<()> {
    // Windows reads a link's target literally, and a tar stores it with `/`.
    let target = PathBuf::from(target.to_string_lossy().replace('/', "\\"));
    let resolved = link.parent().map(|parent| parent.join(&target));
    if resolved.is_some_and(|path| path.is_dir()) {
        std::os::windows::fs::symlink_dir(&target, link)
    } else {
        std::os::windows::fs::symlink_file(&target, link)
    }
}

#[cfg(unix)]
fn keep_executable(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if mode & 0o111 != 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn keep_executable(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

/// Unpacks into a fresh folder. Links wait for the files, so that Windows can tell a
/// folder link from a file link, and anything aimed outside refuses the whole bundle.
pub(super) fn unpack(archive: &Path, into: &Path) -> Result<()> {
    let damaged = || CoreError::Internal("The bundled library is damaged.".into());
    let file = std::fs::File::open(archive)?;
    let mut reader = tar::Archive::new(file);
    let mut links = Vec::new();
    for (count, entry) in reader.entries()?.enumerate() {
        if count > MAX_BUNDLE_ENTRIES {
            return Err(damaged());
        }
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir() || kind.is_symlink()) {
            continue;
        }
        let name = entry.path()?.into_owned();
        let path = inside(into, &name).ok_or_else(damaged)?;
        if kind.is_dir() {
            std::fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if kind.is_symlink() {
            let target = entry.link_name()?.ok_or_else(damaged)?.into_owned();
            if !link_stays_inside(into, &path, &target)
                || path
                    .strip_prefix(into)
                    .is_ok_and(|rel| rel.starts_with("skills"))
            {
                return Err(damaged());
            }
            links.push((path, target));
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        std::fs::write(&path, bytes)?;
        keep_executable(&path, entry.header().mode().unwrap_or(0))?;
    }
    for (link, target) in links {
        make_link(&link, &target)?;
    }
    if into.join("skills/catalog.json").is_file() && into.join("AGENTS.md").is_file() {
        Ok(())
    } else {
        Err(damaged())
    }
}

/// With no bundle there are no skills yet, but everything else still works, and the
/// clone brings them.
pub(super) fn write_empty_library(into: &Path) -> Result<()> {
    std::fs::create_dir_all(into.join("skills"))?;
    std::fs::write(into.join("skills/catalog.json"), r#"{"skills":[]}"#)?;
    std::fs::write(into.join(".gitignore"), "/repo/\n")?;
    std::fs::write(
        into.join("AGENTS.md"),
        "# Orbyn skills library\n\nThe skills are still on their way.\n",
    )?;
    Ok(())
}

pub(super) fn trace_phase(phase: &'static str, stage: &'static str) {
    tracing::debug!(phase, stage, "library provisioning");
}

/// One local commit, so the snapshot is the Git root everything else expects: boundary
/// checks, ignored `repo/` and dirty state all come from Git. A machine with no Git
/// keeps a plain folder, and clones nothing either.
pub(super) async fn commit_snapshot(into: &Path, revision: &str) {
    let init_step: &[&str] = &[
        "-c",
        CLONE_SYMLINKS,
        "init",
        "--quiet",
        "--template=",
        "--initial-branch=main",
    ];
    let config_step: &[&str] = &["config", "--local", "core.symlinks", "true"];
    let add_step: &[&str] = &["add", "--all"];
    let commit_step: &[&str] = &[
        "-c",
        "user.name=Orbyn",
        "-c",
        "user.email=orbyn@localhost",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "--no-verify",
        "-m",
        revision,
    ];
    let mut steps: Vec<(&'static str, &[&str])> = Vec::with_capacity(4);
    steps.push(("snapshot.git.init", init_step));
    if cfg!(unix) {
        steps.push(("snapshot.git.config", config_step));
    }
    steps.push(("snapshot.git.add", add_step));
    steps.push(("snapshot.git.commit", commit_step));
    for (phase, step) in steps {
        trace_phase(phase, "begin");
        if let Err(error) = git(into, step).await {
            tracing::debug!(
                phase,
                stage = "failed",
                code = error.code(),
                "library provisioning"
            );
            let _ = std::fs::remove_dir_all(into.join(".git"));
            return;
        }
        trace_phase(phase, "end");
    }
}

/// Finishes a replacement a crash left: back to the old library if the new one never
/// arrived, otherwise on with moving `repo/` across.
pub(super) fn recover_replacement(data: &Path) -> Result<()> {
    let root = data.join(LIBRARY_DIR);
    for entry in std::fs::read_dir(data)?.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(REPLACED) {
            continue;
        }
        if root.exists() {
            settle_replaced(&root, &entry.path())?;
        } else {
            std::fs::rename(entry.path(), &root)?;
        }
    }
    Ok(())
}

/// Hands `repo/` to the new library, since projects live there, then drops the old
/// one. A `repo/` that cannot be handed over keeps the old folder, and with it the work.
pub(super) fn settle_replaced(root: &Path, old: &Path) -> Result<()> {
    let repo = root.join("repo");
    let held = old.join("repo");
    if held.exists() {
        // Only an empty one: `remove_dir` refuses anything else.
        let _ = std::fs::remove_dir(&repo);
        if repo.exists() {
            return Ok(());
        }
        std::fs::rename(held, repo)?;
    }
    let _ = std::fs::remove_dir_all(old);
    Ok(())
}

pub(super) fn clear_staging(data: &Path) -> Result<()> {
    for entry in std::fs::read_dir(data)?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let kept = name.starts_with(REPLACED) || name.starts_with(SET_ASIDE);
        if name.starts_with(STAGING) && !kept {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::project::workspace) fn tar_for_tests(
    path: &Path,
    entries: &[(&str, Option<&str>, &str)],
) {
    let file = std::fs::File::create(path).unwrap();
    let mut archive = tar::Builder::new(file);
    for (name, link, body) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        match link {
            Some(target) => {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_size(0);
                header.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
                header.set_link_name(target).unwrap();
                header.set_cksum();
                archive.append(&header, std::io::empty()).unwrap();
            }
            None => {
                header.set_size(body.len() as u64);
                header.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
                header.set_cksum();
                archive.append(&header, body.as_bytes()).unwrap();
            }
        }
    }
    archive.finish().unwrap();
}
