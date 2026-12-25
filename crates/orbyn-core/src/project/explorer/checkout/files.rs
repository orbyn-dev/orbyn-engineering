//! Read, search, and external-open through the same guard as the tree, including non-Git folders.
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use orbyn_contracts::{
    CheckoutSearchResults, FileContent, OpenCheckoutFileOutside, SearchHit, WriteFile,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{CodeCheckout, CoreError, Guard, Result, sha256_hex, write};
use crate::project::files::{
    FILE_MANAGER, MAX_FULL_READ_BYTES, MAX_HITS, MAX_READ_BYTES, resolve_editor_launch,
    spawn_external,
};
use crate::store::AuditRecord;

impl CodeCheckout {
    pub async fn read(self, path: String, full: bool) -> Result<FileContent> {
        tokio::task::spawn_blocking(move || {
            let limit = if full {
                MAX_FULL_READ_BYTES
            } else {
                MAX_READ_BYTES
            };
            let (resolved, size, bytes) = self.guard.read(&path, limit)?;
            if full && bytes.is_none() {
                return Err(CoreError::FileTooLarge { size, limit });
            }
            self.check()?;
            let read_only = resolved.real != self.guard.root().join(&resolved.rel)
                || resolved.real.metadata()?.permissions().readonly()
                || self.writable().is_err();
            let truncated = bytes.is_none();
            let revision = bytes.as_deref().map(sha256_hex).unwrap_or_default();
            let content = String::from_utf8(bytes.unwrap_or_default())
                .ok()
                .filter(|s| !s.contains('\0'));
            Ok(FileContent {
                path: resolved.rel,
                binary: content.is_none(),
                content: content.unwrap_or_default(),
                revision,
                size,
                truncated,
                max_bytes: limit,
                read_only,
            })
        })
        .await
        .map_err(|_| CoreError::Internal("The file read stopped.".into()))?
    }

    pub async fn save(self, request: WriteFile, actor: &str) -> Result<FileContent> {
        if request.repo_id.is_some() && request.repo_id != self.repo {
            return Err(CoreError::Invalid(
                "The edit names another repository.".into(),
            ));
        }
        self.effect(actor, "code.save", move |checkout| {
            write::save(&checkout.guard, request)
        })
        .await
    }

    /// Reveals or opens a verified checkout file or folder in an external editor or the system
    /// file manager without requiring a Chat thread.
    pub async fn open_outside(self, request: OpenCheckoutFileOutside, actor: &str) -> Result<()> {
        if request.column.is_some() && request.line.is_none()
            || request.line == Some(0)
            || request.column == Some(0)
        {
            return Err(CoreError::Invalid(
                "Lines and columns start at 1, and a column needs a line.".into(),
            ));
        }
        let editor_id = if request.reveal == Some(true) {
            FILE_MANAGER
        } else {
            match request.editor.as_deref() {
                Some(id) if !id.is_empty() => id,
                _ => {
                    return Err(CoreError::Invalid(
                        "Choose a known editor or set reveal to true.".into(),
                    ));
                }
            }
        };
        let resolved = self.guard.resolve(&request.path)?;
        let meta = std::fs::metadata(&resolved.real).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CoreError::FileMissing
            } else {
                error.into()
            }
        })?;
        if !(meta.is_file() || meta.is_dir()) {
            return Err(CoreError::Invalid(
                "Only files and folders can be opened outside Orbyn.".into(),
            ));
        }
        self.check()?;
        let (command, args) =
            resolve_editor_launch(editor_id, &resolved.real, request.line, request.column)?;
        self.core.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "code.file.open_outside".into(),
            target: self.target.project.id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: json!({
                "worktree_id": self.target.id,
                "repo_id": self.repo,
                "editor": editor_id,
                "line": request.line,
            }),
        })?;
        spawn_external(&command, &args, self.guard.root()).await
    }

    pub async fn search(self, query: String, content: bool) -> Result<CheckoutSearchResults> {
        if query.is_empty() {
            return Ok(CheckoutSearchResults {
                hits: Vec::new(),
                truncated: false,
            });
        }
        let stop = CancellationToken::new();
        // Dropping an HTTP request does not abort spawn_blocking. This guard
        // signals the worker even when the client has gone away mid-search.
        let _cancel_on_drop = stop.clone().drop_guard();
        let budget = SearchBudget::new(stop);
        let worker = tokio::task::spawn_blocking(move || {
            let results = search(&self.guard, &query, content, budget);
            self.check()?;
            Ok(results)
        });
        // A filesystem syscall or an ignore walker can block between checkpoints.
        match tokio::time::timeout(SEARCH_TIME + Duration::from_secs(1), worker).await {
            Ok(result) => result.map_err(|_| CoreError::Internal("The search stopped.".into()))?,
            Err(_) => Ok(CheckoutSearchResults {
                hits: Vec::new(),
                truncated: true,
            }),
        }
    }
}

const SEARCH_TIME: Duration = Duration::from_secs(3);
const BINARY_PROBE_BYTES: u64 = 8 * 1024;

struct SearchBudget {
    stop: CancellationToken,
    deadline: Instant,
    entries: usize,
    bytes: u64,
}

impl SearchBudget {
    fn new(stop: CancellationToken) -> Self {
        Self {
            stop,
            deadline: Instant::now() + SEARCH_TIME,
            entries: 50_000,
            bytes: 64 * 1024 * 1024,
        }
    }

    fn expired(&self) -> bool {
        self.stop.is_cancelled() || Instant::now() >= self.deadline
    }
}

fn search(
    guard: &Guard,
    query: &str,
    content: bool,
    mut budget: SearchBudget,
) -> CheckoutSearchResults {
    let needle = query.to_lowercase();
    let mut hits = Vec::new();
    let mut truncated = false;
    let scope = guard.clone();
    let walker = ignore::WalkBuilder::new(guard.root())
        .hidden(false)
        .parents(false)
        .require_git(false)
        .follow_links(false)
        .filter_entry(move |entry| {
            entry.depth() == 0
                || entry
                    .path()
                    .parent()
                    .is_some_and(|parent| scope.lists(parent, &entry.file_name().to_string_lossy()))
        })
        .build();
    'walk: for entry in walker {
        if budget.expired() || budget.entries == 0 || (content && budget.bytes == 0) {
            truncated = true;
            break;
        }
        budget.entries -= 1;
        let Ok(entry) = entry else {
            truncated = true;
            continue;
        };
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Some(path) = entry
            .path()
            .strip_prefix(guard.root())
            .ok()
            .and_then(Path::to_str)
        else {
            continue;
        };
        let path = path.replace(std::path::MAIN_SEPARATOR, "/");
        if !content {
            if path.to_lowercase().contains(&needle) && guard.resolve(&path).is_ok() {
                hits.push(SearchHit {
                    path,
                    line: 0,
                    text: String::new(),
                });
            }
        } else {
            // Skip oversized (>4 MB) assets before opening so they never poison search as truncated.
            if entry
                .metadata()
                .ok()
                .is_some_and(|meta| meta.len() > MAX_READ_BYTES)
            {
                continue;
            }
            let (_, mut file, meta) = match guard.open_file(&path) {
                Ok(opened) => opened,
                Err(CoreError::NotFound(_) | CoreError::FileMissing) => continue,
                Err(_) => {
                    truncated = true;
                    continue;
                }
            };
            let size = meta.len();
            if size > MAX_READ_BYTES {
                continue;
            }
            let probe_cap = usize::try_from(size.min(BINARY_PROBE_BYTES)).unwrap_or(0);
            let mut bytes = Vec::with_capacity(probe_cap);
            if file
                .by_ref()
                .take(BINARY_PROBE_BYTES)
                .read_to_end(&mut bytes)
                .is_err()
            {
                truncated = true;
                continue;
            }
            if bytes.contains(&0) {
                continue;
            }
            if size > budget.bytes || bytes.len() as u64 > budget.bytes {
                truncated = true;
                break;
            }
            if bytes.len() as u64 == BINARY_PROBE_BYTES {
                let cap = budget.bytes.min(MAX_READ_BYTES);
                let remaining = cap.saturating_sub(bytes.len() as u64);
                if file
                    .by_ref()
                    .take(remaining + 1)
                    .read_to_end(&mut bytes)
                    .is_err()
                {
                    truncated = true;
                    continue;
                }
                if bytes.len() as u64 > MAX_READ_BYTES {
                    continue;
                }
                if bytes.len() as u64 > cap {
                    truncated = true;
                    break;
                }
                if bytes.contains(&0) {
                    continue;
                }
            }
            budget.bytes -= bytes.len() as u64;
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            for (index, line) in text.lines().enumerate() {
                if index % 256 == 0 && budget.expired() {
                    truncated = true;
                    break 'walk;
                }
                if line.to_lowercase().contains(&needle) {
                    hits.push(SearchHit {
                        path: path.clone(),
                        line: (index + 1) as u32,
                        text: line.chars().take(512).collect(),
                    });
                    if hits.len() == MAX_HITS {
                        break;
                    }
                }
            }
        }
        if hits.len() == MAX_HITS {
            truncated = true;
            break;
        }
    }
    CheckoutSearchResults { hits, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn incomplete_search_never_claims_no_matches() {
        let dir = TempDir::new();
        let root = dir.path().join("app");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.rs"), "matching line\n".repeat(MAX_HITS + 1)).unwrap();
        let guard = Guard::new(&root, &dir.path().join("data"), None).unwrap();
        let budget = || SearchBudget::new(CancellationToken::new());
        let cancelled = budget();
        cancelled.stop.cancel();
        let expired = SearchBudget {
            deadline: Instant::now(),
            ..budget()
        };
        let capacity = SearchBudget {
            entries: 1,
            ..budget()
        };
        let bytes = SearchBudget {
            bytes: 2,
            ..budget()
        };
        for limit in [cancelled, expired, capacity, bytes] {
            let result = search(&guard, "matching", true, limit);
            assert!(result.truncated);
            assert!(result.hits.is_empty());
        }
        let stopped = budget();
        stopped.stop.cancel();
        assert!(search(&guard, "a.rs", false, stopped).truncated);
        let names = search(&guard, "a.rs", false, budget());
        assert_eq!(names.hits.len(), 1);
        assert!(!names.truncated);
        let lines = search(&guard, "matching", true, budget());
        assert_eq!(lines.hits.len(), MAX_HITS);
        assert!(lines.truncated);
        let empty = search(&guard, "not present", true, budget());
        assert!(!empty.truncated);
        assert!(empty.hits.is_empty());
    }

    #[test]
    fn binary_and_oversized_files_do_not_mark_content_search_truncated() {
        let dir = TempDir::new();
        let root = dir.path().join("app");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("code.rs"), "pub fn needle() {}\n").unwrap();
        std::fs::write(root.join("asset.bin"), b"\x89PNG\r\n\x1a\n\0\0\0needle").unwrap();
        std::fs::write(
            root.join("huge.txt"),
            vec![b'x'; (MAX_READ_BYTES + 1024) as usize],
        )
        .unwrap();
        let guard = Guard::new(&root, &dir.path().join("data"), None).unwrap();
        let found = search(
            &guard,
            "needle",
            true,
            SearchBudget::new(CancellationToken::new()),
        );
        assert!(!found.truncated);
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].path, "code.rs");

        let miss = search(
            &guard,
            "absent-token",
            true,
            SearchBudget::new(CancellationToken::new()),
        );
        assert!(!miss.truncated);
        assert!(miss.hits.is_empty());
    }
}
