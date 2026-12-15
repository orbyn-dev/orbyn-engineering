use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use notify::event::{CreateKind, ModifyKind, RemoveKind};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use tokio_util::sync::CancellationToken;

use super::super::{CoreError, Guard, Result};
use super::{
    Identity, MAX_DIRECTORIES, MAX_ENTRIES, OPEN_CHUNK, RECURSIVE_ROOT_WATCH, Resources, Watched,
    identity, unavailable,
};

/// On Windows and macOS one recursive handle covers the tree and events name paths inside
/// it, including ones the view never shows. They are dropped here, before they announce.
pub(super) fn event_allowed(guard: &Guard, root: &Path, event: &Event) -> bool {
    event.paths.is_empty()
        || event.paths.iter().any(|path| {
            let Ok(inside) = path.strip_prefix(root) else {
                return true;
            };
            let mut dir = root.to_path_buf();
            for part in inside.components() {
                let Some(name) = part.as_os_str().to_str() else {
                    return false;
                };
                if !guard.lists(&dir, name) {
                    return false;
                }
                dir.push(part);
            }
            true
        })
}

/// Plain file content changes never alter which directories exist.
pub(super) fn changes_structure(event: &Event, roots: &[&Path]) -> bool {
    matches!(
        event.kind,
        EventKind::Create(CreateKind::Folder | CreateKind::Any)
            | EventKind::Remove(RemoveKind::Folder | RemoveKind::Any)
            | EventKind::Modify(ModifyKind::Name(_))
    ) || event.need_rescan()
        || event
            .paths
            .iter()
            .any(|path| roots.contains(&path.as_path()))
}

/// Stops a scan that hit a failure under the root only; one folder that vanished or
/// cannot be read is skipped instead.
fn skipped(dir: &Path, root: &Path, error: impl Into<CoreError>) -> Result<()> {
    if dir == root {
        Err(error.into())
    } else {
        Ok(())
    }
}

/// Releases watches in one native restart. Some backends restart their stream on every
/// change to the set, so changes are always batched.
fn release(resources: &mut Resources, gone: &[PathBuf]) -> Result<()> {
    if gone.is_empty() {
        return Ok(());
    }
    let mut paths = resources.native.paths_mut();
    for old in gone {
        let _ = paths.remove(old);
        resources.directories.remove(old);
    }
    #[cfg(test)]
    {
        resources.stats.removed += gone.len();
        resources.stats.commits += 1;
    }
    paths.commit().map_err(|_| unavailable())
}

/// Watches the directories not yet watched, and those whose folder was replaced under the
/// same name, in one native restart; says which of the given directories are watched now.
/// Admission is decided first, so a tree past a bound costs no native call at all.
fn register(
    resources: &mut Resources,
    dirs: &[(&Path, Identity)],
    root: &Path,
    mode: RecursiveMode,
    marks: &BTreeSet<PathBuf>,
) -> Result<Vec<bool>> {
    let mut batch = Vec::new();
    let mut replaced = Vec::new();
    for (dir, identity) in dirs {
        match resources.directories.get(*dir) {
            Some(watched)
                if watched.identity == *identity
                    && !dir.ancestors().any(|above| marks.contains(above)) => {}
            Some(_) => {
                // Keep its permit: the replacement takes the place of the old watch.
                if let Some(old) = resources.directories.remove(*dir) {
                    replaced.push(*dir);
                    batch.push((*dir, *identity, old._permit));
                }
            }
            None => {
                if resources.directories.len() + batch.len() >= MAX_DIRECTORIES {
                    continue;
                }
                if let Ok(permit) = resources.budget.clone().try_acquire_owned() {
                    batch.push((*dir, *identity, permit));
                }
            }
        }
    }
    if !batch.is_empty() {
        let mut paths = resources.native.paths_mut();
        for dir in &replaced {
            let _ = paths.remove(dir);
        }
        for (dir, identity, permit) in batch {
            match paths.add(dir, mode) {
                Ok(()) => {
                    resources.directories.insert(
                        dir.to_path_buf(),
                        Watched {
                            _permit: permit,
                            identity,
                        },
                    );
                    #[cfg(test)]
                    {
                        resources.stats.added += 1;
                    }
                }
                Err(_) if dir == root => return Err(unavailable()),
                Err(_) => {}
            }
        }
        #[cfg(test)]
        {
            resources.stats.removed += replaced.len();
            resources.stats.commits += 1;
        }
        paths.commit().map_err(|_| unavailable())?;
    }
    Ok(dirs
        .iter()
        .map(|(dir, _)| resources.directories.contains_key(*dir))
        .collect())
}

/// No recursive native registration: that could follow a link or traverse denied data.
/// Each level is watched before it is listed, closing the scan/register gap. Only the
/// difference from the watched set reaches the backend, so a tree that did not change
/// costs no native call at all.
pub(super) fn reconcile(
    resources: &mut Resources,
    guard: &Guard,
    root: &Path,
    cancel: &CancellationToken,
) -> Result<()> {
    // Children are compared with this spelling, so /var and /private/var agree.
    let root =
        crate::util::canonicalize(root).map_err(|_| CoreError::NotFound("worktree".into()))?;
    scan(resources, guard, &root, cancel, vec![root.clone()])
}

pub(super) fn scan(
    resources: &mut Resources,
    guard: &Guard,
    root: &Path,
    cancel: &CancellationToken,
    mut level: Vec<PathBuf>,
) -> Result<()> {
    #[cfg(test)]
    {
        resources.stats.reconciles += 1;
    }
    let marks = std::mem::take(&mut resources.rewatch);
    if RECURSIVE_ROOT_WATCH {
        return scan_root(resources, guard, root, cancel, &marks);
    }
    // Free what is gone first: after a large rename the old names would otherwise
    // count against the bound next to the new ones.
    let gone: Vec<PathBuf> = resources
        .directories
        .keys()
        .filter(|dir| !std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()))
        .cloned()
        .collect();
    release(resources, &gone)?;
    let mut seen = BTreeSet::new();
    let mut entries = 0;
    while !level.is_empty() {
        let mut next = Vec::new();
        for chunk in level.chunks(OPEN_CHUNK) {
            if cancel.is_cancelled() {
                return Ok(());
            }
            let mut open = Vec::with_capacity(chunk.len());
            for dir in chunk {
                match guard.open_dir(dir) {
                    Ok(handle) => open.push((dir.as_path(), handle)),
                    Err(error) => skipped(dir, root, error)?,
                }
            }
            let dirs: Vec<(&Path, Identity)> = open
                .iter()
                .map(|(dir, handle)| (*dir, identity(handle)))
                .collect();
            let watched = register(resources, &dirs, root, RecursiveMode::NonRecursive, &marks)?;
            for ((dir, handle), watched) in open.into_iter().zip(watched) {
                if cancel.is_cancelled() {
                    return Ok(());
                }
                if !watched {
                    skipped(dir, root, unavailable())?;
                    continue;
                }
                let listing = match std::fs::read_dir(dir) {
                    Ok(listing) => listing,
                    Err(error) => {
                        skipped(dir, root, error)?;
                        continue;
                    }
                };
                let mut children = Vec::new();
                for entry in listing {
                    if entries == MAX_ENTRIES {
                        break;
                    }
                    entries += 1;
                    let Ok(entry) = entry else { continue };
                    let name = entry.file_name();
                    let Some(name) = name.to_str() else { continue };
                    let Ok(kind) = entry.file_type() else {
                        continue;
                    };
                    if guard.lists(dir, name) && kind.is_dir() && !kind.is_symlink() {
                        // Resolve before opening: Windows junctions can be directories too.
                        let path = entry.path();
                        if crate::util::canonicalize(&path).is_ok_and(|real| real == path) {
                            children.push(path);
                        }
                    }
                }
                match guard.confirm_dir(&handle, dir) {
                    Ok(()) => {
                        seen.insert(dir.to_path_buf());
                        next.extend(children);
                    }
                    Err(error) => skipped(dir, root, error)?,
                }
            }
        }
        level = next;
    }
    let stale: Vec<PathBuf> = resources
        .directories
        .keys()
        .filter(|dir| !seen.contains(*dir))
        .cloned()
        .collect();
    release(resources, &stale)
}

/// Windows reads a folder through a handle that blocks renaming or deleting it, and macOS
/// FSEvents restarts the stream for every watched path, so one recursive handle on the root
/// covers the tree instead of one handle per folder.
pub(super) fn scan_root(
    resources: &mut Resources,
    guard: &Guard,
    root: &Path,
    cancel: &CancellationToken,
    marks: &BTreeSet<PathBuf>,
) -> Result<()> {
    if cancel.is_cancelled() {
        return Ok(());
    }
    let handle = guard.open_dir(root)?;
    let watched = register(
        resources,
        &[(root, identity(&handle))],
        root,
        RecursiveMode::Recursive,
        marks,
    )?;
    if !watched[0] {
        return Err(unavailable());
    }
    guard.confirm_dir(&handle, root)?;
    let others: Vec<PathBuf> = resources
        .directories
        .keys()
        .filter(|dir| dir.as_path() != root)
        .cloned()
        .collect();
    release(resources, &others)
}
