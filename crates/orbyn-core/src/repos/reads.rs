//! Concurrent repository probes without changing project or branch order.

use std::path::Path;

use futures_util::{StreamExt, stream};

use crate::source_control::git::{git, text};

/// Keep slow repositories from stalling the entire queue. Reassemble by input position
/// so completion timing never moves rows or changes the order of reported failures.
pub(crate) async fn in_project_order<F: Future>(reads: Vec<F>) -> Vec<F::Output> {
    let mut rows = stream::iter(reads.into_iter().enumerate())
        .map(|(index, read)| async move { (index, read.await) })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;
    rows.sort_unstable_by_key(|(index, _)| *index);
    rows.into_iter().map(|(_, row)| row).collect()
}

/// The branch, the branches a thread may start from (current first) and whether a remote exists.
pub(super) async fn describe(path: &Path, is_git: bool) -> (Option<String>, Vec<String>, bool) {
    if !is_git || !path.is_dir() {
        return (None, Vec::new(), false);
    }
    let (current, branches, remotes) = tokio::join!(
        git(path, &["branch", "--show-current"]),
        git(
            path,
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"]
        ),
        git(path, &["remote"]),
    );
    let current = current
        .map(|out| text(&out))
        .ok()
        .filter(|name| !name.is_empty());
    let mut branches: Vec<String> = branches
        .map(|out| {
            String::from_utf8_lossy(&out)
                .lines()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if let Some(current) = &current {
        branches.retain(|b| b != current);
        branches.insert(0, current.clone());
    }
    let has_remote = remotes.is_ok_and(|out| !text(&out).is_empty());
    (current, branches, has_remote)
}

#[cfg(test)]
mod tests {
    use super::in_project_order;
    use std::time::Duration;
    use tokio::sync::Notify;

    #[tokio::test]
    async fn later_repositories_progress_while_the_first_waits() {
        let ready = &Notify::new();
        let reads = (0..6)
            .map(|i| async move {
                if i == 0 {
                    ready.notified().await;
                } else if i == 5 {
                    ready.notify_one();
                }
                i
            })
            .collect();
        let rows = tokio::time::timeout(Duration::from_secs(5), in_project_order(reads))
            .await
            .expect("independent reads must make progress");
        assert_eq!(rows, [0, 1, 2, 3, 4, 5]);
    }
}
