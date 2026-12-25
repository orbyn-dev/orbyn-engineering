//! One folder level of a worktree, read lazily.

use std::collections::HashSet;

use orbyn_contracts::{ExplorerChange, ExplorerEntry, ExplorerEntryKind};

use super::guard::Guard;
use super::status::Snapshot;
use super::{COLD_WAIT, Core, Duration, ExplorerTree, Target};
use crate::error::{CoreError, Result};

/// Entries one answer carries. More is `truncated`.
pub(super) const TREE_LIMIT: usize = 1_000;
/// Directory entries looked at before the read gives up on seeing the rest. It also bounds
/// the count: a folder past it reports a floor, not the whole.
pub(super) const SCAN_LIMIT: usize = 20_000;

pub(super) struct Level {
    pub entries: Vec<ExplorerEntry>,
    pub truncated: bool,
    /// Matching entries, counted before the cut to `TREE_LIMIT`.
    pub total: u32,
    /// The scan stopped at `SCAN_LIMIT`, so `total` is a floor.
    pub total_at_least: bool,
}

fn child(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// Lists the folder `raw`: folders first, then names, each case-insensitively, at most
/// `TREE_LIMIT` of those whose name contains `filter`. A link is listed as itself, never
/// followed. Without a snapshot the entries carry no letters and nothing is ignored.
pub(super) fn list(
    guard: &Guard,
    raw: &str,
    filter: &str,
    snapshot: Option<&Snapshot>,
) -> Result<Level> {
    let resolved = guard.resolve(raw)?;
    let dir = resolved.rel.as_str();
    let inherited = snapshot
        .map(|status| status.inherited(dir))
        .unwrap_or_default();
    let needle = filter.to_lowercase();
    let wanted = |name: &str| needle.is_empty() || name.to_lowercase().contains(&needle);
    let mut entries: Vec<ExplorerEntry> = Vec::new();
    let mut truncated = false;
    let mut at_least = false;
    // Hold the folder open while it is read, and check it is still the one inside the
    // worktree afterwards, so a parent swapped for a link in between lists nothing.
    let held = match guard.open_dir(&resolved.real) {
        Ok(handle) => Some(handle),
        Err(CoreError::NotFound(_)) => None,
        Err(error) => return Err(error),
    };
    let reading = if held.is_some() {
        std::fs::read_dir(&resolved.real)
    } else {
        Err(std::io::ErrorKind::NotFound.into())
    };
    match reading {
        Ok(reader) => {
            for (seen, entry) in reader.flatten().enumerate() {
                if seen >= SCAN_LIMIT {
                    truncated = true;
                    at_least = true;
                    break;
                }
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if !wanted(&name) || !guard.lists(&resolved.real, &name) {
                    continue;
                }
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let (kind, size) = if kind.is_dir() {
                    (ExplorerEntryKind::Directory, None)
                } else if kind.is_file() {
                    (
                        ExplorerEntryKind::File,
                        entry.metadata().ok().map(|m| m.len()),
                    )
                } else if kind.is_symlink() {
                    (ExplorerEntryKind::Symlink, None)
                } else {
                    // Devices, pipes and sockets are not files anyone can open.
                    continue;
                };
                let path = child(dir, &name);
                let is_dir = kind == ExplorerEntryKind::Directory;
                let (mut change, mut has_changes, mut ignored) = (None, false, inherited.ignored);
                if let Some(status) = snapshot {
                    ignored |= status.ignored.contains(&path);
                    change = status.changes.get(&path).copied();
                    if inherited.untracked && change.is_none() {
                        change = Some(ExplorerChange::Untracked);
                    }
                    if is_dir {
                        has_changes = status.has_changes_below(&path);
                        if status.untracked_dirs.contains(&path) {
                            change = Some(ExplorerChange::Untracked);
                        }
                    }
                    has_changes |= change.is_some() && is_dir;
                }
                entries.push(ExplorerEntry {
                    name,
                    path,
                    kind,
                    size,
                    ignored,
                    change,
                    has_changes,
                });
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // A folder Git sees deleted is listed from its deleted files alone.
            if snapshot.is_none_or(|status| status.deleted_under(dir).is_empty()) {
                return Err(CoreError::NotFound("folder".into()));
            }
        }
        Err(_) => return Err(CoreError::NotFound("folder".into())),
    }
    if let Some(handle) = &held {
        guard.confirm_dir(handle, &resolved.real)?;
    }
    if let Some(status) = snapshot {
        let deleted = status.deleted_under(dir);
        if !deleted.is_empty() {
            let existing: HashSet<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
            let mut added: HashSet<String> = HashSet::new();
            let mut deleted_entries = Vec::new();
            for (name, is_dir) in deleted {
                if !wanted(&name) || existing.contains(name.as_str()) || !added.insert(name.clone())
                {
                    continue;
                }
                deleted_entries.push(ExplorerEntry {
                    path: child(dir, &name),
                    name,
                    kind: if is_dir {
                        ExplorerEntryKind::Directory
                    } else {
                        ExplorerEntryKind::File
                    },
                    size: None,
                    ignored: false,
                    change: (!is_dir).then_some(ExplorerChange::Deleted),
                    has_changes: is_dir,
                });
            }
            entries.extend(deleted_entries);
        }
    }
    sort_entries(&mut entries);
    let total = u32::try_from(entries.len()).unwrap_or(u32::MAX);
    if entries.len() > TREE_LIMIT {
        entries.truncate(TREE_LIMIT);
        truncated = true;
    }
    Ok(Level {
        entries,
        truncated,
        total,
        total_at_least: at_least,
    })
}

fn sort_entries(entries: &mut Vec<ExplorerEntry>) {
    let mut keyed: Vec<(bool, String, ExplorerEntry)> = std::mem::take(entries)
        .into_iter()
        .map(|entry| {
            let not_dir = entry.kind != ExplorerEntryKind::Directory;
            let lower = entry.name.to_lowercase();
            (not_dir, lower, entry)
        })
        .collect();
    keyed.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.name.cmp(&b.2.name))
    });
    *entries = keyed.into_iter().map(|(_, _, entry)| entry).collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(name: &str, kind: ExplorerEntryKind) -> ExplorerEntry {
        ExplorerEntry {
            name: name.into(),
            path: name.into(),
            kind,
            size: None,
            ignored: false,
            change: None,
            has_changes: false,
        }
    }

    #[test]
    fn sort_entries_orders_dirs_first_case_insensitively_with_exact_tie_break() {
        let mut entries = vec![
            mk("beta.rs", ExplorerEntryKind::File),
            mk("alpha.rs", ExplorerEntryKind::File),
            mk("Alpha.rs", ExplorerEntryKind::File),
            mk("zeta", ExplorerEntryKind::Directory),
            mk("Assets", ExplorerEntryKind::Directory),
            mk("assets", ExplorerEntryKind::Directory),
        ];
        sort_entries(&mut entries);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Assets", "assets", "zeta", "Alpha.rs", "alpha.rs", "beta.rs"
            ]
        );
    }
}

impl Core {
    pub(super) async fn list_tree(
        &self,
        target: &Target,
        guard: Guard,
        path: &str,
        filter: &str,
        refresh: bool,
    ) -> Result<ExplorerTree> {
        let wait = if refresh {
            Duration::from_secs(30)
        } else {
            COLD_WAIT
        };
        let (snapshot, changes) = self.explorer_status(target, refresh, wait).await;
        let (raw, filter) = (path.to_owned(), filter.to_owned());
        let shown = snapshot.clone();
        let level =
            tokio::task::spawn_blocking(move || list(&guard, &raw, &filter, shown.as_deref()))
                .await
                .map_err(|_| CoreError::Internal("The read stopped.".into()))??;
        Ok(ExplorerTree {
            worktree_id: target.id.clone(),
            path: super::guard::clean(path, cfg!(windows))?,
            entries: level.entries,
            truncated: level.truncated,
            total: level.total,
            total_at_least: level.total_at_least,
            changes,
            read_only: target.reason().is_some(),
        })
    }
}
