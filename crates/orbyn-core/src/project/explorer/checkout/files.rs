//! Read and search through the same guard as the tree, including non-Git folders.
use orbyn_contracts::{CheckoutSearchResults, FileContent, SearchHit, WriteFile};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

use super::{CodeCheckout, CoreError, Guard, Result, sha256_hex, write};
use crate::project::files::{MAX_FULL_READ_BYTES, MAX_HITS, MAX_READ_BYTES};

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
            let cap = budget.bytes.min(MAX_READ_BYTES);
            let Ok((_, _, Some(bytes))) = guard.read(&path, cap) else {
                truncated = true;
                continue;
            };
            budget.bytes -= bytes.len() as u64;
            if bytes.contains(&0) {
                continue;
            }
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
}
