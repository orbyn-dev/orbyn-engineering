use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use notify::event::{ModifyKind, RemoveKind};
use notify::{Config, Event, EventKind, RecommendedWatcher, Watcher};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::super::{ANNOUNCE_GAP, Core, CoreError, Result, key, locked};
use super::reconcile::{changes_structure, event_allowed, reconcile};
use super::{
    ExplorerWatch, MAX_REMOVED, Pending, RECONCILE_GAP, RECURSIVE_ROOT_WATCH, Resources,
    WatchState, unavailable,
};

impl Core {
    /// Names are ids, never paths. At most 32 pairs belong to one window connection.
    pub async fn explorer_watch(
        self: &Arc<Self>,
        pairs: &[(String, String)],
    ) -> Result<Vec<Arc<ExplorerWatch>>> {
        if pairs.is_empty() || pairs.len() > 32 {
            return Err(CoreError::Invalid(
                "Watch between 1 and 32 worktrees.".into(),
            ));
        }
        let mut watches = Vec::new();
        for (project, worktree) in pairs.iter().collect::<BTreeSet<_>>() {
            let projects = self.store.project_changes();
            let target = self.explorer_target(project, worktree).await?;
            let guard = self.explorer_guard(&target)?;
            let key = key(&[project, worktree]);
            let existing = locked(&self.explorer.watches.held)
                .get(&key)
                .and_then(Weak::upgrade);
            if let Some(existing) = existing.filter(|watch| !watch.state.stopped.is_cancelled()) {
                watches.push(existing);
                continue;
            }
            let slot = self
                .explorer
                .watches
                .slots
                .clone()
                .try_acquire_owned()
                .map_err(|_| unavailable())?;
            let (send, receive) = mpsc::channel(1);
            let pending = Arc::new(Pending::default());
            let callback_pending = pending.clone();
            let root = target.path;
            let real_root = crate::util::canonicalize(&root).unwrap_or_else(|_| root.clone());
            let (callback_root, callback_real) = (root.clone(), real_root);
            let event_guard = guard.clone();
            let native = RecommendedWatcher::new(
                move |event: notify::Result<Event>| {
                    match &event {
                        Err(_) => callback_pending.failed.store(true, Ordering::Release),
                        // Reading a folder must not wake its own watcher forever.
                        Ok(event) if matches!(event.kind, EventKind::Access(_)) => return,
                        Ok(event)
                            if RECURSIVE_ROOT_WATCH
                                && !event_allowed(&event_guard, &callback_real, event) =>
                        {
                            return;
                        }
                        Ok(event) => {
                            if changes_structure(
                                event,
                                &[callback_root.as_path(), callback_real.as_path()],
                            ) {
                                callback_pending.structure.store(true, Ordering::Release);
                                if event.need_rescan()
                                    || matches!(
                                        event.kind,
                                        EventKind::Remove(RemoveKind::Folder | RemoveKind::Any)
                                            | EventKind::Modify(ModifyKind::Name(_))
                                    )
                                {
                                    let mut removed = locked(&callback_pending.removed);
                                    if event.need_rescan() || removed.len() >= MAX_REMOVED {
                                        removed.insert(callback_real.clone());
                                    } else {
                                        removed.extend(event.paths.iter().cloned());
                                    }
                                }
                            }
                        }
                    }
                    let _ = send.try_send(());
                },
                Config::default().with_follow_symlinks(false),
            )
            .map_err(|_| unavailable())?;
            let mut resources =
                Resources::new(native, slot, self.explorer.watches.directories.clone());
            let cancel = CancellationToken::new();
            let scan_cancel = cancel.clone();
            let resources = tokio::task::spawn_blocking(move || {
                reconcile(&mut resources, &guard, &root, &scan_cancel)?;
                Ok::<_, CoreError>(resources)
            })
            .await
            .map_err(|_| unavailable())??;
            let watch = Arc::new(ExplorerWatch {
                state: Arc::new(WatchState {
                    resources: Mutex::new(Some(resources)),
                    stopped: cancel,
                }),
                worker: Mutex::default(),
            });
            // Another window may have registered while the blocking scan ran.
            {
                let mut held = locked(&self.explorer.watches.held);
                held.retain(|_, watch| watch.strong_count() > 0);
                if let Some(existing) = held
                    .get(&key)
                    .and_then(Weak::upgrade)
                    .filter(|watch| !watch.state.stopped.is_cancelled())
                {
                    watches.push(existing);
                    continue;
                }
                held.insert(key, Arc::downgrade(&watch));
            }
            let worker = tokio::spawn(follow(
                Arc::downgrade(self),
                Arc::downgrade(&watch.state),
                project.clone(),
                worktree.clone(),
                receive,
                projects,
                pending,
            ));
            *locked(&watch.worker) = Some(worker.abort_handle());
            watches.push(watch);
        }
        // Recheck after registration and before handing leases to transport. The stream
        // sends each window its ready frame, so nothing is announced here; kept answers
        // from before the watch existed are still forgotten.
        for (project, _) in pairs {
            self.explorer_project(project)?;
            self.explorer.forget(project);
        }
        Ok(watches)
    }
}

async fn follow(
    core: Weak<Core>,
    lease: Weak<WatchState>,
    project: String,
    worktree: String,
    mut events: mpsc::Receiver<()>,
    mut projects: tokio::sync::watch::Receiver<u64>,
    pending: Arc<Pending>,
) {
    let mut last_rebuild: Option<Instant> = None;
    loop {
        let native = tokio::select! {
            event = events.recv() => { if event.is_none() { return; } true },
            change = projects.changed() => { if change.is_err() { return; } false },
        };
        if native {
            tokio::time::sleep(ANNOUNCE_GAP).await;
            while events.try_recv().is_ok() {}
            // Build and install storms: rebuild once per gap, with a trailing run.
            if pending.structure.load(Ordering::Acquire)
                && let Some(wait) = last_rebuild
                    .map(|at| RECONCILE_GAP.saturating_sub(at.elapsed()))
                    .filter(|wait| !wait.is_zero())
            {
                tokio::time::sleep(wait).await;
                while events.try_recv().is_ok() {}
            }
        }
        let (Some(core), Some(lease)) = (core.upgrade(), lease.upgrade()) else {
            return;
        };
        let rebuild = pending.structure.swap(false, Ordering::AcqRel);
        let removed = std::mem::take(&mut *locked(&pending.removed));
        if pending.failed.load(Ordering::Acquire) {
            core.explorer.changed(&project);
            lease.revoke();
            return;
        }
        if !native || rebuild {
            // A project change only needs its authority checked; so does a rebuild.
            let checked = async {
                let target = core.explorer_target(&project, &worktree).await?;
                let guard = core.explorer_guard(&target)?;
                if !rebuild {
                    return Ok(());
                }
                let lease = lease.clone();
                tokio::task::spawn_blocking(move || {
                    let mut held = locked(&lease.resources);
                    let resources = held.as_mut().ok_or_else(unavailable)?;
                    resources.rewatch.extend(removed);
                    let done = reconcile(resources, &guard, &target.path, &lease.stopped);
                    if lease.stopped.is_cancelled() {
                        // The lease was dropped mid-scan; its handles go with this thread.
                        drop(held.take());
                        return Err(unavailable());
                    }
                    done
                })
                .await
                .map_err(|_| unavailable())?
            }
            .await;
            if checked.is_err() {
                core.explorer.changed(&project);
                lease.revoke();
                return;
            }
            if rebuild {
                last_rebuild = Some(Instant::now());
            }
        }
        if native {
            // Never serve a cached membership after the event that could have changed it.
            core.explorer.changed(&project);
        }
    }
}
