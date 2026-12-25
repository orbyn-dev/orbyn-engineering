use std::io::{Read, Write};
use std::path::Path;

use orbyn_contracts::{
    FileContent, FileEntry, FileMetadata, OpenInEditor, ResolveThreadPath, ResolvedThreadPath,
    SearchHit, Thread, ThreadPathBasis, WriteFile,
};
use serde_json::json;

use super::editors::{resolve_editor_launch, spawn_external};
use super::scope_guard::{
    describe, inside, names_git, navigation_file, open_inside, repeated_workspace_path,
    revision_of, scope_of, task_folder_repository,
};
use super::{MAX_FULL_READ_BYTES, MAX_HITS, MAX_READ_BYTES};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::governance::approvals::WriteScope;
use crate::source_control::git::{git, git_raw};
use crate::store::AuditRecord;
use crate::util::new_id;

const MAX_LIST: usize = 5_000;

/// Atomically writes `bytes` to `path` via a unique sibling temp file, fsyncing
/// before rename and always removing the temp file if any step fails.
pub(crate) fn atomic_write(
    path: &Path,
    temp_prefix: &str,
    bytes: &[u8],
    preserve_permissions: bool,
) -> std::io::Result<()> {
    let partial = path.with_file_name(format!("{temp_prefix}{}", new_id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&partial)?;
    let saved = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if preserve_permissions && let Ok(meta) = std::fs::metadata(path) {
            std::fs::set_permissions(&partial, meta.permissions())?;
        }
        std::fs::rename(&partial, path)
    })();
    if let Err(error) = saved {
        let _ = std::fs::remove_file(&partial);
        return Err(error);
    }
    Ok(())
}

impl Core {
    /// Resolve navigation coordinates without granting a new filesystem root. A multi-repository
    /// thread resolves them in the repository asked for (its primary one when none is named), and in
    /// the repository a task-folder reference names by its first segment, never in the task folder: its
    /// worktrees are the checkouts. `cwd` stays the folder the caller knows, so a thread that moved
    /// meanwhile is `StaleOwner`, and the answer names the repository its coordinates are in.
    pub async fn resolve_thread_path(
        &self,
        id: &str,
        request: &ResolveThreadPath,
    ) -> Result<ResolvedThreadPath> {
        // The fence is the thread's own stored folder, which is what the caller names. Which checkout
        // the path is resolved in is the repository scope's question.
        let stored = self.store.thread(id)?;
        if stored.cwd != request.cwd {
            return Err(CoreError::StaleOwner);
        }
        let (thread, scope) = self.file_scope(id)?;
        if request.path.len() > 4096 || request.path.is_empty() {
            return Err(CoreError::Invalid(
                "That path is outside this checkout.".into(),
            ));
        }
        let input = Path::new(&request.path);
        // A thread-basis reference is written relative to the task folder, whose children are the
        // repositories' worktrees, so its first segment can name one of them: that repository's worktree
        // is the checkout then, and the answer says which repository it is (docs/multi-repo.md,
        // "Navigation coordinates are one repository's too").
        let repos = if self.config.multi_repo {
            self.store.thread_repos(id)?
        } else {
            Vec::new()
        };
        // The repository this call's checkout is: the one the route named, else the thread's primary one.
        let asked = repos
            .iter()
            .find(|repo| Path::new(&repo.worktree_path) == Path::new(&thread.cwd))
            .or_else(|| repos.first());
        let owner = match request.basis {
            ThreadPathBasis::Thread if !input.is_absolute() => {
                task_folder_repository(&repos, input)
            }
            _ => None,
        };
        // A matched repository prefix already leaves the path relative to that repository's worktree, so its first
        // segment is a real folder there (`planner/planner/note.txt` is the `planner` folder inside the `planner`
        // checkout); only a reference under no repository's folder gets the repeated-workspace strip.
        let task_folder_matched = owner.is_some();
        let (scope, input, repo_id) = match owner {
            Some((repository, inside))
                if asked.is_some_and(|repo| repo.repo_id == repository.repo_id) =>
            {
                (scope, inside, Some(repository.repo_id.clone()))
            }
            Some((repository, inside)) => {
                // Another repository of the thread: its worktree is the checkout, and it is refused here
                // when untrusted, as every other call on it is.
                if repository.repo_id != thread.project_id
                    && self
                        .store
                        .repo(&thread.project_id, &repository.repo_id)?
                        .is_some_and(|row| !row.trusted)
                {
                    return Err(CoreError::RepoUntrusted(
                        "Trust this repository before using it.".into(),
                    ));
                }
                let mut scoped = thread.clone();
                scoped.cwd.clone_from(&repository.worktree_path);
                let scope = scope_of(&self.config.data_dir, &self.workspace.root()?, &scoped);
                (scope, inside, Some(repository.repo_id.clone()))
            }
            None => (
                scope,
                input.to_path_buf(),
                asked.map(|repo| repo.repo_id.clone()),
            ),
        };
        let project = self.store.project(&thread.project_id)?;
        let repository = match crate::source_control::git::checkout_root(&scope.checkout).await {
            Ok(root) => Some(root),
            Err(error) if project.is_git => return Err(error),
            Err(_) => None,
        };
        let target = if input.is_absolute() {
            input
        } else {
            match request.basis {
                ThreadPathBasis::Repository => repository
                    .as_ref()
                    .ok_or_else(|| CoreError::Git("This folder is not a Git checkout.".into()))?
                    .join(&input),
                ThreadPathBasis::Thread => {
                    let stripped = if task_folder_matched {
                        None
                    } else {
                        repeated_workspace_path(&scope.checkout, &input)
                            .map(|path| scope.checkout.join(path))
                    };
                    stripped
                        .filter(|path| {
                            !crate::project::outside_files::reaches_remote(path)
                                && navigation_file(&scope, path).is_some()
                        })
                        .unwrap_or_else(|| scope.checkout.join(&input))
                }
            }
        };
        // A path on another machine, or a link to one, is never touched, not even to
        // resolve it.
        if crate::project::outside_files::reaches_remote(&target) {
            return Ok(ResolvedThreadPath {
                cwd: stored.cwd,
                checkout_path: None,
                repository_path: None,
                repo_id,
            });
        }
        let target = crate::governance::approvals::resolve_existing(&target);
        let excluded = target.as_ref().is_none_or(|path| {
            names_git(path)
                || scope.excluded.iter().any(|excluded| {
                    crate::util::canonicalize(excluded)
                        .is_ok_and(|excluded| path.starts_with(excluded))
                })
        });
        let checkout_path = if excluded {
            None
        } else {
            target
                .as_ref()
                .and_then(|target| navigation_file(&scope, target))
        };
        let repository_path = if excluded {
            None
        } else {
            repository
                .as_ref()
                .zip(target.as_ref())
                .and_then(|(root, path)| path.strip_prefix(root).ok())
                .filter(|path| !path.as_os_str().is_empty())
                .map(|path| path.to_string_lossy().replace('\\', "/"))
        };
        // The thread may have moved while the path was resolved; the answer is only good for the
        // folder the caller named, which stays the thread's even when the checkout is a repository's.
        let current = self.store.thread(id)?;
        if current.cwd != request.cwd {
            return Err(CoreError::StaleOwner);
        }
        Ok(ResolvedThreadPath {
            cwd: current.cwd,
            checkout_path,
            repository_path,
            repo_id,
        })
    }

    /// A thread's checkout, gated on trust like any other work in the folder.
    pub(crate) fn file_scope(&self, thread_id: &str) -> Result<(Thread, WriteScope)> {
        let thread = self.scoped_thread(thread_id)?;
        if !self.store.project(&thread.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let scope = scope_of(&self.config.data_dir, &self.workspace.root()?, &thread);
        Ok((thread, scope))
    }

    pub async fn list_files(&self, thread_id: &str, path: &str) -> Result<Vec<FileEntry>> {
        let (_, scope) = self.file_scope(thread_id)?;
        let dir = if path.is_empty() {
            scope.checkout.clone()
        } else {
            inside(&scope, path)?
        };
        let reader = std::fs::read_dir(&dir).map_err(|_| CoreError::NotFound("folder".into()))?;
        let mut names = Vec::new();
        let mut entries = Vec::new();
        for entry in reader.flatten().take(MAX_LIST) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                continue;
            }
            let relative = if path.is_empty() {
                name.clone()
            } else {
                format!("{}/{name}", path.trim_end_matches('/'))
            };
            // A symlink is listed as itself and never followed.
            let kind = entry.file_type()?;
            let size = if kind.is_file() {
                entry.metadata().ok().map_or(0, |meta| meta.len())
            } else {
                0
            };
            names.push(relative.clone());
            entries.push(FileEntry {
                name,
                path: relative,
                is_dir: kind.is_dir(),
                size,
                ignored: false,
            });
        }
        let ignored = ignored_among(&scope.checkout, &names).await;
        for entry in &mut entries {
            entry.ignored = ignored.contains(&entry.path);
        }
        entries.sort_by_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
        Ok(entries)
    }

    pub async fn ignored_files(&self, thread_id: &str) -> Result<Vec<String>> {
        let (_, scope) = self.file_scope(thread_id)?;
        let listing = git(
            &scope.checkout,
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
                "-z",
            ],
        )
        .await?;
        Ok(listing
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
            .take(MAX_LIST)
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .collect())
    }

    pub async fn read_file(&self, thread_id: &str, path: &str) -> Result<FileContent> {
        self.read_file_sized(thread_id, path, false).await
    }

    /// A file read; `full` raises the cap from `MAX_READ_BYTES` to `MAX_FULL_READ_BYTES`
    /// and nothing else: the scope, trust and link checks are the same, and a file over
    /// the hard cap is refused with `FileTooLarge` rather than cut.
    pub async fn read_file_sized(
        &self,
        thread_id: &str,
        path: &str,
        full: bool,
    ) -> Result<FileContent> {
        let (_, scope) = self.file_scope(thread_id)?;
        let full_path = inside(&scope, path)?;
        let meta = std::fs::metadata(&full_path).map_err(|_| CoreError::NotFound("file".into()))?;
        if !meta.is_file() {
            return Err(CoreError::Invalid("That path is not a file.".into()));
        }
        let cap = if full {
            MAX_FULL_READ_BYTES
        } else {
            MAX_READ_BYTES
        };
        let size = meta.len();
        let read_only = meta.permissions().readonly();
        let refuse = |size: u64| {
            if full {
                Err(CoreError::FileTooLarge {
                    size,
                    limit: MAX_FULL_READ_BYTES,
                })
            } else {
                Ok(FileContent {
                    path: path.to_owned(),
                    content: String::new(),
                    revision: String::new(),
                    size,
                    binary: false,
                    truncated: true,
                    max_bytes: MAX_READ_BYTES,
                    read_only,
                })
            }
        };
        if size > cap {
            return refuse(size);
        }
        // The size is read again from the opened file, and the read is bounded, so a file
        // that grows after the check above cannot push more than the cap into memory.
        let (file, opened) = open_inside(&scope, path, &full_path)?;
        if opened.len() > cap {
            return refuse(opened.len());
        }
        let mut bytes = Vec::with_capacity(usize::try_from(opened.len()).unwrap_or(0));
        file.take(cap + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > cap {
            return refuse(bytes.len() as u64);
        }
        let revision = revision_of(&bytes);
        let size = bytes.len() as u64;
        let text = (!bytes.contains(&0))
            .then(|| String::from_utf8(bytes).ok())
            .flatten();
        let binary = text.is_none();
        Ok(FileContent {
            path: path.to_owned(),
            content: text.unwrap_or_default(),
            revision,
            size,
            binary,
            truncated: false,
            max_bytes: MAX_READ_BYTES,
            read_only: opened.permissions().readonly(),
        })
    }

    /// One path in the checkout as the file browser shows it: kind, size, permission
    /// bits and modified time from the entry itself. Nothing is read and the last link
    /// is never followed; every folder above it passes the same rules as a file read, so
    /// `..`, Git's folder and a link out of the checkout are refused. A missing path is
    /// an answer, not an error.
    pub fn file_metadata(&self, thread_id: &str, path: &str) -> Result<FileMetadata> {
        let (_, scope) = self.file_scope(thread_id)?;
        let cleaned = crate::project::explorer::clean_relative(path)
            .map_err(|_| CoreError::Invalid("That path is outside this checkout.".into()))?;
        if !cleaned.is_empty() {
            // The folder holding the entry is resolved exactly like a file read; only the
            // last name is read as itself, so a link there is described, not followed.
            let parent = Path::new(&cleaned)
                .parent()
                .map_or_else(String::new, |parent| parent.to_string_lossy().into_owned());
            inside(&scope, &parent)?;
        }
        describe(&scope, &cleaned, &scope.checkout.join(&cleaned))
    }

    /// Saves an edit if the file is still what the editor started from. The new
    /// bytes reach the file by rename, so a reader never sees half a save.
    pub async fn write_file(
        &self,
        thread_id: &str,
        request: &WriteFile,
        actor: &str,
    ) -> Result<FileContent> {
        let size = request.content.len() as u64;
        if size > MAX_FULL_READ_BYTES {
            return Err(CoreError::FileTooLarge {
                size,
                limit: MAX_FULL_READ_BYTES,
            });
        }
        if request.content.contains('\0') {
            return Err(CoreError::Invalid("Choose a text file to save.".into()));
        }
        let (thread, scope) = self.file_scope(thread_id)?;
        let full = inside(&scope, &request.path)?;
        let mut open_options = std::fs::OpenOptions::new();
        open_options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open_options.custom_flags(libc::O_NONBLOCK);
        }
        let current = match open_options.open(&full) {
            Ok(file) => {
                let meta = file.metadata()?;
                if !meta.is_file() {
                    return Err(CoreError::Invalid("That path is not a file.".into()));
                }
                if meta.len() > MAX_FULL_READ_BYTES {
                    return Err(CoreError::FileTooLarge {
                        size: meta.len(),
                        limit: MAX_FULL_READ_BYTES,
                    });
                }
                let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
                file.take(MAX_FULL_READ_BYTES + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_FULL_READ_BYTES {
                    return Err(CoreError::FileTooLarge {
                        size: bytes.len() as u64,
                        limit: MAX_FULL_READ_BYTES,
                    });
                }
                Some(revision_of(&bytes))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if current != request.base_revision {
            return Err(CoreError::FileConflict { revision: current });
        }
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent)?;
        }
        atomic_write(&full, ".orbyn-save-", request.content.as_bytes(), true)?;
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "file.write".into(),
            target: request.path.clone(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread.id.clone()),
            run_id: None,
            detail: json!({ "bytes": request.content.len() }),
        })?;
        // The answer to a save carries the new revision whatever the file's size.
        self.read_file_sized(thread_id, &request.path, true).await
    }

    /// File names, or lines of content, matching `query`. Content search covers
    /// untracked files and skips binary and ignored ones.
    pub async fn search_files(
        &self,
        thread_id: &str,
        query: &str,
        content: bool,
    ) -> Result<Vec<SearchHit>> {
        let (_, scope) = self.file_scope(thread_id)?;
        if query.is_empty() {
            return Ok(Vec::new());
        }
        if !content {
            let needle = query.to_lowercase();
            let listing = git(
                &scope.checkout,
                &[
                    "ls-files",
                    "--cached",
                    "--others",
                    "--exclude-standard",
                    "-z",
                ],
            )
            .await?;
            return Ok(listing
                .split(|byte| *byte == 0)
                .map(|path| String::from_utf8_lossy(path).into_owned())
                .filter(|path| !path.is_empty() && path.to_lowercase().contains(&needle))
                .take(MAX_HITS)
                .map(|path| SearchHit {
                    path,
                    line: 0,
                    text: String::new(),
                })
                .collect());
        }
        // `grep` exits 1 for no matches, which is an answer and not a failure.
        let output = git_raw(
            &scope.checkout,
            &[
                "grep",
                "-n",
                "-I",
                "-z",
                "-F",
                "-i",
                "--untracked",
                "-e",
                query,
            ],
        )
        .await?;
        Ok(parse_grep(&output.stdout))
    }

    pub async fn open_in_editor(
        &self,
        thread_id: &str,
        request: &OpenInEditor,
        actor: &str,
    ) -> Result<()> {
        let (thread, scope) = self.file_scope(thread_id)?;
        let full = inside(&scope, &request.path)?;
        if request.column.is_some() && request.line.is_none()
            || request.line == Some(0)
            || request.column == Some(0)
        {
            return Err(CoreError::Invalid(
                "Lines and columns start at 1, and a column needs a line.".into(),
            ));
        }
        let (command, args) =
            resolve_editor_launch(&request.editor, &full, request.line, request.column)?;
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "file.open".into(),
            target: request.path.clone(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread.id),
            run_id: None,
            detail: json!({ "editor": request.editor, "line": request.line }),
        })?;
        spawn_external(&command, &args, &scope.checkout).await
    }
}

/// The subset of `names` the repository ignores.
async fn ignored_among(checkout: &Path, names: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    for chunk in names.chunks(200) {
        let mut args = vec!["check-ignore", "--"];
        args.extend(chunk.iter().map(String::as_str));
        if let Ok(output) = git_raw(checkout, &args).await {
            found.extend(
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(str::to_owned),
            );
        }
    }
    found
}

/// `git grep -n -z`: path NUL line NUL text, one match per line.
pub(super) fn parse_grep(output: &[u8]) -> Vec<SearchHit> {
    output
        .split(|byte| *byte == b'\n')
        .filter_map(|record| {
            let mut fields = record.splitn(3, |byte| *byte == 0);
            let path = String::from_utf8_lossy(fields.next()?).into_owned();
            let line = String::from_utf8_lossy(fields.next()?).parse().ok()?;
            let text = String::from_utf8_lossy(fields.next()?).into_owned();
            Some(SearchHit { path, line, text })
        })
        .take(MAX_HITS)
        .collect()
}
