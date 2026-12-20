//! User file actions. Resolve fresh membership, then fence admission and effects.

pub(super) mod platform;

use std::path::{Path, PathBuf};

use orbyn_contracts::{ExplorerFileAction, PolicyEffect};
use serde_json::json;

use super::{Core, CoreError, Result, Target, guard::Guard, member, plain};
use crate::source_control::git::worktree_records_hardened;
use crate::store::AuditRecord;

impl Core {
    /// Never grant mutation authority from a cached worktree list.
    pub(super) async fn fresh_target(&self, project_id: &str, id: &str) -> Result<Target> {
        let project = self.explorer_project_for_files(project_id)?;
        if !super::well_formed(id) {
            return Err(CoreError::NotFound("worktree".into()));
        }
        let entries = if project.is_git {
            // A SWR answer, even an in-flight refresh, is not write authority.
            let path = PathBuf::from(&project.path);
            let records =
                super::status::bounded(super::status::DEADLINE, worktree_records_hardened(&path))
                    .await?;
            if crate::util::canonicalize(&path).is_ok_and(|now| now != path) {
                return Err(CoreError::NotFound("worktree".into()));
            }
            member::resolve(records, &plain(&path))?
        } else {
            self.explorer_members(&project, true).await?
        };
        let target = entries
            .into_iter()
            .map(|entry| Target::new(&project, entry))
            .find(|target| target.id == id)
            .ok_or_else(|| CoreError::NotFound("worktree".into()))?;
        Ok(target)
    }

    /// Check a saved linked checkout against fresh Git membership, never a cached listing.
    pub(crate) async fn verify_linked_checkout(
        &self,
        project: &str,
        path: &Path,
        branch: &str,
    ) -> Result<()> {
        let id = super::worktree_id_of(path);
        let target = crate::in_repo(None, self.fresh_target(project, &id)).await?;
        if !target.member
            || target.is_main
            || target.subfolder
            || target.path != path
            || target.reason().is_some()
        {
            return Err(CoreError::PolicyDenied(
                "The scheduled worktree is missing, locked, or no longer belongs to this project."
                    .into(),
            ));
        }
        if target.record.detached || target.record.branch.as_deref() != Some(branch) {
            return Err(CoreError::PolicyDenied(
                "The scheduled worktree is no longer on its saved branch.".into(),
            ));
        }
        Ok(())
    }

    /// A person's action, scoped by project and opaque worktree id, never a thread.
    /// All active runs in the target block writes; no caller can claim their identity.
    pub async fn explorer_file_action(
        &self,
        project_id: &str,
        id: &str,
        action: &ExplorerFileAction,
        actor: &str,
    ) -> Result<()> {
        let _writer = self.explorer.writer.clone().lock_owned().await;
        let audit = AuditRecord {
            actor: actor.to_owned(),
            action: "explorer.file_action".into(),
            target: project_id.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: json!({"worktree_id": id, "action": kind(action)}),
        };
        // A durable attempt is required before any filesystem effect. No contents or
        // arbitrary client paths are copied to the audit record.
        self.store.append_audit(&audit)?;
        let prepared = self.fresh_target(project_id, id).await.and_then(|target| {
            if target.reason().is_some() || !target.member {
                return Err(CoreError::PolicyDenied(
                    "This worktree is read-only.".into(),
                ));
            }
            Ok(target)
        });
        let target = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return finish(&self.store, audit, Err(error)),
        };
        let (store, workspace) = (self.store.clone(), self.workspace.clone());
        let explorer = self.explorer.clone();
        let data_dir = self.config.data_dir.clone();
        let terminals = self.terminals.clone();
        let (project_id, action) = (project_id.to_owned(), action.clone());
        // Move the serialization permit into the blocking task: dropping an HTTP
        // future cannot let a second action race a still-running filesystem call.
        let permit = _writer;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let result = workspace.admit_with(|| {
                if !store.project(&project_id)?.trusted {
                    return Err(CoreError::FolderUntrustedFiles);
                }
                let guard = Guard::with_library(&target.path, &data_dir, workspace.root().ok())?;
                let roots = [target.path.clone(), guard.root().to_path_buf()];
                refuse_active_sessions(&store, &terminals, &roots)?;
                apply(&guard, &action)
            });
            if result.is_ok() {
                explorer.changed(&project_id);
            }
            finish(&store, audit, result)
        })
        .await
        .map_err(|_| CoreError::Internal("The file action ended unexpectedly.".into()))?
    }

    /// A person's create, rename (move) or nonrecursive delete in a thread's checkout:
    /// the R1 `mutate`. It uses the same guard, fresh-authority fence and effect path
    /// as the explorer's actions, addressed by thread instead of a worktree id.
    pub async fn mutate_thread_files(
        &self,
        thread_id: &str,
        action: &ExplorerFileAction,
        actor: &str,
    ) -> Result<()> {
        let _writer = self.explorer.writer.clone().lock_owned().await;
        let audit = AuditRecord {
            actor: actor.to_owned(),
            action: "file.mutate".into(),
            target: thread_id.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread_id.to_owned()),
            run_id: None,
            detail: json!({"action": kind(action)}),
        };
        // A durable attempt is required before any filesystem effect. No contents or
        // arbitrary client paths are copied to the audit record.
        self.store.append_audit(&audit)?;
        let asked_repo = crate::repos::asked_repo();
        let prepared = async {
            let thread = self.scoped_thread(thread_id)?;
            let project = self.store.project(&thread.project_id)?;
            if !project.trusted {
                return Err(CoreError::FolderUntrustedFiles);
            }
            if !Path::new(&thread.cwd).is_dir() {
                return Err(CoreError::NotFound("thread checkout".into()));
            }
            let guard = Guard::with_library_for_thread(
                Path::new(&thread.cwd),
                &self.config.data_dir,
                &thread.id,
                self.workspace.root().ok(),
            )?;
            Ok((project, guard))
        }
        .await;
        let (project, guard) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return finish(&self.store, audit, Err(error)),
        };
        let (store, workspace, explorer) = (
            self.store.clone(),
            self.workspace.clone(),
            self.explorer.clone(),
        );
        let terminals = self.terminals.clone();
        let (project_id, action) = (project.id, action.clone());
        let roots = vec![guard.root().to_path_buf()];
        // Move the serialization permit into the blocking task: dropping an HTTP
        // future cannot let a second action race a still-running filesystem call.
        let permit = _writer;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let result = workspace.admit_with(|| {
                if !store.project(&project_id)?.trusted {
                    return Err(CoreError::FolderUntrustedFiles);
                }
                if let Some(repo_id) = asked_repo.as_deref()
                    && repo_id != project_id
                    && store
                        .repo(&project_id, repo_id)?
                        .is_some_and(|row| !row.trusted)
                {
                    return Err(CoreError::RepoUntrusted(
                        "Trust this repository before using it.".into(),
                    ));
                }
                refuse_active_sessions(&store, &terminals, &roots)?;
                apply(&guard, &action)
            });
            if result.is_ok() {
                explorer.changed(&project_id);
            }
            finish(&store, audit, result)
        })
        .await
        .map_err(|_| CoreError::Internal("The file action ended unexpectedly.".into()))?
    }
}

/// Refuses when a run is going or an engine console is open in a folder that overlaps
/// `roots`. No thread id exempts a run; a person's own terminal does not count.
/// Folders are compared by the name the project was registered under and by the real
/// one, so another spelling cannot slip past the fence.
pub(super) fn refuse_active_sessions(
    store: &crate::store::Store,
    terminals: &crate::host::terminal::TerminalManager,
    roots: &[PathBuf],
) -> Result<()> {
    let busy = store.list_threads(None, false)?.iter().any(|thread| {
        let cwd = plain(Path::new(&thread.cwd));
        let real = crate::util::canonicalize(&cwd).unwrap_or_else(|_| cwd.clone());
        let inside = roots.iter().any(|root| {
            [&cwd, &real]
                .iter()
                .any(|cwd| cwd.starts_with(root) || root.starts_with(cwd))
        });
        inside
            && (thread.active_run.is_some()
                || crate::agents::console::console_alive(terminals, &thread.id))
    });
    if busy {
        return Err(CoreError::PolicyDenied(
            "This worktree has an active session.".into(),
        ));
    }
    Ok(())
}

pub(super) fn finish(
    store: &crate::store::Store,
    audit: AuditRecord,
    result: Result<()>,
) -> Result<()> {
    let mut detail = audit.detail.clone();
    detail["error"] = json!(result.as_ref().err().map(CoreError::code));
    store.append_audit(&AuditRecord {
        action: "explorer.file_action_result".into(),
        decision: Some(if result.is_ok() {
            PolicyEffect::Allow
        } else {
            PolicyEffect::Deny
        }),
        detail,
        ..audit
    })?;
    result
}

fn kind(action: &ExplorerFileAction) -> &'static str {
    match action {
        ExplorerFileAction::CreateFile { .. } => "create_file",
        ExplorerFileAction::CreateDirectory { .. } => "create_directory",
        ExplorerFileAction::Move { .. } => "move",
        ExplorerFileAction::Delete { .. } => "delete",
    }
}

fn invalid(message: &str) -> CoreError {
    CoreError::Invalid(message.into())
}

/// Every component is opened without following links. Windows holds ancestors
/// without delete sharing; Unix effects use the checked parent descriptor.
struct Location {
    path: PathBuf,
    parents: Vec<(PathBuf, std::fs::File)>,
}

impl Location {
    fn new(guard: &Guard, raw: &str) -> Result<Self> {
        let resolved = guard.mutation_path(raw)?;
        let mut current = guard.root().to_path_buf();
        let mut parents = vec![(current.clone(), guard.write_dir(&current)?)];
        let parts: Vec<_> = resolved.rel.split('/').collect();
        for part in &parts[..parts.len() - 1] {
            current.push(part);
            no_link(&current)?;
            parents.push((current.clone(), guard.write_dir(&current)?));
        }
        let path = current.join(parts[parts.len() - 1]);
        match std::fs::symlink_metadata(&path) {
            Ok(_) => {
                no_link(&path)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let location = Self { path, parents };
        location.confirm(guard)?;
        Ok(location)
    }

    #[cfg(unix)]
    fn parent(&self) -> &std::fs::File {
        &self.parents.last().expect("root parent is always held").1
    }

    fn confirm(&self, guard: &Guard) -> Result<()> {
        for (path, handle) in &self.parents {
            guard.confirm_write_dir(handle, path)?;
        }
        guard.mutation_path(
            &self
                .path
                .strip_prefix(guard.root())
                .map_err(|_| invalid("That path left the worktree."))?
                .to_string_lossy()
                .replace('\\', "/"),
        )?;
        Ok(())
    }
}

fn no_link(path: &Path) -> Result<std::fs::Metadata> {
    let meta = std::fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            CoreError::FileMissing
        } else {
            error.into()
        }
    })?;
    #[cfg(windows)]
    let link = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let link = meta.is_symlink();
    if link || !(meta.is_file() || meta.is_dir()) {
        return Err(invalid("File actions refuse links and special files."));
    }
    Ok(meta)
}

/// The most entries a folder may hold, counted through every level and not counting the folder itself, for it to be moved.
pub(super) const MOVE_ENTRIES: usize = 20_000;

/// Moving a folder must not carry protected entries or links with it. Bound the
/// inspection, refuse oversized trees, and never recursively delete anything.
fn movable_tree(guard: &Guard, root: &Path) -> Result<()> {
    let mut pending = vec![root.to_path_buf()];
    let mut entries = 0usize;
    while let Some(path) = pending.pop() {
        let relative = path
            .strip_prefix(guard.root())
            .map_err(|_| invalid("Invalid folder."))?;
        guard.mutation_path(&relative.to_string_lossy().replace('\\', "/"))?;
        if no_link(&path)?.is_dir() {
            let held = guard.write_dir(&path)?;
            for entry in std::fs::read_dir(&path)? {
                entries += 1;
                if entries > MOVE_ENTRIES {
                    return Err(invalid("This folder is too large to move here."));
                }
                pending.push(entry?.path());
            }
            guard.confirm_write_dir(&held, &path)?;
        }
    }
    Ok(())
}

/// Whether `inner` is strictly under `outer` when names are compared without regard to case,
/// one path component at a time.
pub(super) fn inside_ignoring_case(inner: &Path, outer: &Path) -> bool {
    let parts = |path: &Path| -> Vec<String> {
        path.components()
            .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let (inner, outer) = (parts(inner), parts(outer));
    inner.len() > outer.len() && inner[..outer.len()] == outer[..]
}

pub(super) fn apply(guard: &Guard, action: &ExplorerFileAction) -> Result<()> {
    let raw = match action {
        ExplorerFileAction::CreateFile { path }
        | ExplorerFileAction::CreateDirectory { path }
        | ExplorerFileAction::Move { path, .. }
        | ExplorerFileAction::Delete { path } => path,
    };
    let source = Location::new(guard, raw)?;
    match action {
        ExplorerFileAction::CreateFile { .. } => platform::create_file(&source),
        ExplorerFileAction::CreateDirectory { .. } => platform::create_directory(&source),
        ExplorerFileAction::Move { destination, .. } => {
            no_link(&source.path)?;
            // Before any handle on the destination's folders is held (Windows opens them
            // without delete sharing, so one on the source itself would make the rename fail
            // with a sharing violation): a destination whose folder is the source, or is
            // under it, is the folder moving into itself, under whatever spelling. Real
            // paths are compared by component, so `Dir` into `Dir2/x` is not inside `Dir`.
            let wanted = guard.mutation_path(destination)?;
            let parent = guard.root().join(&wanted.rel);
            if let (Some(parent), Some(from)) = (
                parent
                    .parent()
                    .and_then(|parent| crate::util::canonicalize(parent).ok()),
                crate::util::canonicalize(&source.path).ok(),
            ) && parent.starts_with(&from)
            {
                return Err(invalid("A folder cannot move inside itself."));
            }
            let dest = Location::new(guard, destination)?;
            if dest.path.starts_with(&source.path) {
                return Err(invalid("A folder cannot move inside itself."));
            }
            // Where names fold case and the real path could not tell (macOS), the rename
            // itself refuses `Dir` into `dir/x`; the answer must say why. Component-wise,
            // lowercased: `Dir` into `Dir2/x` is a different folder.
            let inside_by_case = inside_ignoring_case(&dest.path, &source.path);
            movable_tree(guard, &source.path)?;
            source.confirm(guard)?;
            dest.confirm(guard)?;
            match platform::move_entry(&source, &dest) {
                Err(error) if inside_by_case && error.kind() == std::io::ErrorKind::Unsupported => {
                    return Err(invalid("A folder cannot move inside itself."));
                }
                other => other,
            }
        }
        ExplorerFileAction::Delete { .. } => {
            let directory = no_link(&source.path)?.is_dir();
            source.confirm(guard)?;
            platform::delete(&source, directory)
        }
    }
    .map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => invalid("The destination already exists."),
        std::io::ErrorKind::NotFound => CoreError::FileMissing,
        std::io::ErrorKind::DirectoryNotEmpty => invalid("Only empty folders can be deleted."),
        std::io::ErrorKind::Unsupported => {
            invalid("This folder's file system cannot move files safely.")
        }
        _ => error.into(),
    })
}

/// A save never follows links or truncates the user's file in place. Create and
/// replace relative to the same held parent as all other Explorer mutations.
pub(super) fn save(
    guard: &Guard,
    request: orbyn_contracts::WriteFile,
) -> Result<orbyn_contracts::FileContent> {
    use crate::project::files::MAX_FULL_READ_BYTES;
    use crate::util::{new_id, sha256_hex};
    use std::io::Write;
    let size = request.content.len() as u64;
    if size > MAX_FULL_READ_BYTES {
        return Err(CoreError::FileTooLarge {
            size,
            limit: MAX_FULL_READ_BYTES,
        });
    }
    if request.content.contains('\0') {
        return Err(invalid("Choose a text file to save."));
    }
    let dest = Location::new(guard, &request.path)?;
    let path = guard.mutation_path(&request.path)?.rel;
    let parent = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let tmp = format!(".orbyn-save-{}", new_id());
    let temp = Location::new(
        guard,
        &if parent.is_empty() {
            tmp
        } else {
            format!("{parent}/{tmp}")
        },
    )?;
    let mut handle = platform::create_handle(&temp)?;
    let result = (|| -> Result<()> {
        handle.write_all(request.content.as_bytes())?;
        handle.sync_all()?;
        dest.confirm(guard)?;
        temp.confirm(guard)?;
        let (current, permissions) = match guard.read(&path, MAX_FULL_READ_BYTES) {
            Ok((_, _, Some(bytes))) => {
                let permissions = no_link(&dest.path)?.permissions();
                if permissions.readonly()
                    || bytes.contains(&0)
                    || std::str::from_utf8(&bytes).is_err()
                {
                    return Err(CoreError::PolicyDenied("This file is read-only.".into()));
                }
                (Some(sha256_hex(&bytes)), Some(permissions))
            }
            Ok((_, size, None)) => {
                return Err(CoreError::FileTooLarge {
                    size,
                    limit: MAX_FULL_READ_BYTES,
                });
            }
            Err(CoreError::NotFound(_)) => (None, None),
            Err(error) => return Err(error),
        };
        if current != request.base_revision {
            return Err(CoreError::FileConflict { revision: current });
        }
        if let Some(permissions) = permissions {
            handle.set_permissions(permissions)?;
        }
        drop(handle);
        if current.is_some() {
            platform::replace(&temp, &dest)?;
        } else if let Err(error) = platform::move_entry(&temp, &dest) {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                return Err(CoreError::FileConflict { revision: None });
            }
            return Err(error.into());
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = platform::delete(&temp, false);
        return Err(error);
    }
    Ok(orbyn_contracts::FileContent {
        path,
        revision: sha256_hex(request.content.as_bytes()),
        content: request.content,
        size,
        binary: false,
        truncated: false,
        max_bytes: MAX_FULL_READ_BYTES,
        read_only: false,
    })
}
