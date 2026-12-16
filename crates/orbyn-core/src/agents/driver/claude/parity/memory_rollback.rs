//! Pure Rust port of Claude auto-memory rollback: streams a Claude JSONL transcript,
//! walks the active branch from `headUuid` to `cursorUuid` (exclusive), reconstructs
//! Write/Edit diffs under `<projects_dir>/<project>/memory/`, ignores frontmatter
//! `modified:` stamps, stops on interleaved external writes, and restores/deletes
//! only when the file on disk still matches the expected post-write content.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::agents::claude_history::project_folder_name;

const MAX_TRANSCRIPT_BYTES: u64 = 256 * 1024 * 1024;
const MAX_FOLDERS: usize = 4000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AutoMemoryRestore {
    pub file_path: String,
    /// What the newest removed write left on disk; anything else means another session wrote since.
    pub expected: String,
    /// The content before the oldest removed write, or `None` when that write created the file.
    pub restore: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileWrite {
    file_path: String,
    before: Option<String>,
    after: String,
}

struct TranscriptEntrySummary {
    parent_uuid: Option<String>,
    write: Option<FileWrite>,
}

fn file_write(result: &Value) -> Option<FileWrite> {
    let file_path = result.get("filePath")?.as_str()?.to_owned();
    let original_file = result.get("originalFile")?;
    let before = match original_file {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        _ => return None,
    };
    if let Some(written) = result.get("content").and_then(Value::as_str) {
        return Some(FileWrite {
            file_path,
            before,
            after: written.to_owned(),
        });
    }
    let before_str = before.as_deref()?;
    let old_str = result.get("oldString")?.as_str()?;
    let new_str = result.get("newString")?.as_str()?;
    let after = if result.get("replaceAll").and_then(Value::as_bool) == Some(true) {
        before_str.replace(old_str, new_str)
    } else {
        before_str.replacen(old_str, new_str, 1)
    };
    Some(FileWrite {
        file_path,
        before,
        after,
    })
}

/// Claude Code stamps a note's frontmatter `modified:` line on every write,
/// after the content the transcript records.
pub(crate) fn without_modified_stamp(content: &str) -> String {
    if !content.starts_with("---\n") {
        return content.to_owned();
    }
    let Some(rel_end) = content[3..].find("\n---") else {
        return content.to_owned();
    };
    let end = 3 + rel_end;
    let front: String = content[..end]
        .split('\n')
        .map(|line| {
            if line
                .trim_start_matches([' ', '\t'])
                .starts_with("modified:")
            {
                ""
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("{front}{}", &content[end..])
}

pub(crate) fn is_unchanged_since_removed_write(
    current: Option<&str>,
    restore: &AutoMemoryRestore,
) -> bool {
    current
        .is_some_and(|cur| without_modified_stamp(cur) == without_modified_stamp(&restore.expected))
}

#[derive(Default)]
pub(crate) struct AutoMemoryRestoreCollector {
    entries: HashMap<String, TranscriptEntrySummary>,
    last_uuid: Option<String>,
}

impl AutoMemoryRestoreCollector {
    pub(crate) fn push(&mut self, line: &str, is_memory_path: &impl Fn(&str) -> bool) {
        if line.is_empty() {
            return;
        }
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let Some(uuid) = entry.get("uuid").and_then(Value::as_str) else {
            return;
        };
        if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let parent_uuid = entry
            .get("parentUuid")
            .and_then(Value::as_str)
            .or_else(|| entry.get("logicalParentUuid").and_then(Value::as_str))
            .map(str::to_owned);
        let write = entry.get("toolUseResult").and_then(|result| {
            let fp = result.get("filePath")?.as_str()?;
            is_memory_path(fp).then(|| file_write(result)).flatten()
        });
        self.entries.insert(
            uuid.to_owned(),
            TranscriptEntrySummary { parent_uuid, write },
        );
        self.last_uuid = Some(uuid.to_owned());
    }

    pub(crate) fn resolve(
        &self,
        head_uuid: Option<&str>,
        cursor_uuid: Option<&str>,
    ) -> Vec<AutoMemoryRestore> {
        let mut removed: Vec<FileWrite> = Vec::new();
        let mut visited: HashSet<&str> = HashSet::new();
        let mut current = head_uuid.or(self.last_uuid.as_deref());
        while let Some(uuid) = current {
            if Some(uuid) == cursor_uuid || !visited.insert(uuid) {
                break;
            }
            let Some(entry) = self.entries.get(uuid) else {
                break;
            };
            if let Some(write) = &entry.write {
                removed.push(write.clone());
            }
            current = entry.parent_uuid.as_deref();
        }
        // Without reaching the cursor the walk cannot tell removed turns from kept ones.
        if cursor_uuid.is_some() && current != cursor_uuid {
            return Vec::new();
        }
        finalize_restores(&removed)
    }
}

fn finalize_restores(removed: &[FileWrite]) -> Vec<AutoMemoryRestore> {
    let mut order: Vec<String> = Vec::new();
    let mut restores: HashMap<String, AutoMemoryRestore> = HashMap::new();
    // Another session wrote between two removed writes; undo only the removed writes after it.
    let mut interleaved: HashSet<String> = HashSet::new();
    for write in removed {
        if interleaved.contains(&write.file_path) {
            continue;
        }
        if let Some(newer) = restores.get(&write.file_path) {
            let matches_chain = newer
                .restore
                .as_deref()
                .is_some_and(|r| without_modified_stamp(r) == without_modified_stamp(&write.after));
            if !matches_chain {
                interleaved.insert(write.file_path.clone());
                continue;
            }
            let expected = newer.expected.clone();
            restores.insert(
                write.file_path.clone(),
                AutoMemoryRestore {
                    file_path: write.file_path.clone(),
                    expected,
                    restore: write.before.clone(),
                },
            );
        } else {
            order.push(write.file_path.clone());
            restores.insert(
                write.file_path.clone(),
                AutoMemoryRestore {
                    file_path: write.file_path.clone(),
                    expected: write.after.clone(),
                    restore: write.before.clone(),
                },
            );
        }
    }
    order
        .into_iter()
        .filter_map(|key| restores.remove(&key))
        .collect()
}

fn find_transcript(projects_root: &Path, session: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let file = format!("{session}.jsonl");
    if let Some(cwd) = cwd {
        let candidate = projects_root
            .join(project_folder_name(&cwd.to_string_lossy()))
            .join(&file);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    std::fs::read_dir(projects_root)
        .ok()?
        .flatten()
        .take(MAX_FOLDERS)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path().join(&file))
        .find(|path| path.is_file())
}

fn is_path_within_memory_dir(memory_dir: &Path, canonical_memory_dir: &Path, raw: &str) -> bool {
    let path = Path::new(raw);
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    path.starts_with(memory_dir) || path.starts_with(canonical_memory_dir)
}

/// Resolves `raw` to an on-disk path strictly inside `canonical_memory_dir`,
/// rejecting `..`, symlinked intermediate subdirectories, leaf symlinks, and
/// any target whose canonical parent escapes `canonical_memory_dir`.
fn resolve_safe_memory_target(
    memory_dir: &Path,
    canonical_memory_dir: &Path,
    raw: &str,
) -> Option<PathBuf> {
    let path = Path::new(raw);
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let rel = path
        .strip_prefix(canonical_memory_dir)
        .or_else(|_| path.strip_prefix(memory_dir))
        .ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    let mut cur = canonical_memory_dir.to_path_buf();
    for component in rel.components() {
        match component {
            Component::Normal(part) => {
                cur.push(part);
                let meta = std::fs::symlink_metadata(&cur).ok()?;
                if meta.file_type().is_symlink() {
                    return None;
                }
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    let parent = cur.parent()?;
    let canonical_parent = std::fs::canonicalize(parent).ok()?;
    if !canonical_parent.starts_with(canonical_memory_dir) {
        return None;
    }
    Some(cur)
}

/// Best-effort rollback of Claude Code auto-memory files written after `cursor_uuid`
/// on the active transcript branch. Returns the number of memory files restored or deleted.
pub(crate) fn rollback_auto_memory(
    projects_root: &Path,
    session: &str,
    cwd: Option<&Path>,
    cursor_uuid: &str,
) -> std::io::Result<usize> {
    let Some(transcript_path) = find_transcript(projects_root, session, cwd) else {
        return Ok(0);
    };
    let Some(project_dir) = transcript_path.parent() else {
        return Ok(0);
    };
    let memory_dir = project_dir.join("memory");
    let Ok(mem_meta) = std::fs::symlink_metadata(&memory_dir) else {
        return Ok(0);
    };
    if mem_meta.file_type().is_symlink() || !mem_meta.is_dir() {
        return Ok(0);
    }
    let Ok(canonical_memory_dir) = std::fs::canonicalize(&memory_dir) else {
        return Ok(0);
    };

    let file = std::fs::File::open(&transcript_path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_TRANSCRIPT_BYTES {
        return Ok(0);
    }

    let mut collector = AutoMemoryRestoreCollector::default();
    let mut reader = BufReader::new(file.take(MAX_TRANSCRIPT_BYTES));
    let mut line = String::new();
    loop {
        line.clear();
        let bytes = reader.read_line(&mut line)?;
        if bytes == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        collector.push(trimmed, &|candidate| {
            is_path_within_memory_dir(&memory_dir, &canonical_memory_dir, candidate)
        });
    }

    let restores = collector.resolve(None, Some(cursor_uuid));
    let mut applied = 0usize;
    for restore in restores {
        let Some(target) =
            resolve_safe_memory_target(&memory_dir, &canonical_memory_dir, &restore.file_path)
        else {
            continue;
        };
        let current = std::fs::read_to_string(&target).ok();
        if !is_unchanged_since_removed_write(current.as_deref(), &restore) {
            continue;
        }
        match &restore.restore {
            Some(previous) => {
                if std::fs::write(&target, previous).is_ok() {
                    applied += 1;
                }
            }
            None => {
                if std::fs::remove_file(&target).is_ok() {
                    applied += 1;
                }
            }
        }
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn restores_created_and_edited_memory_files_and_ignores_modified_stamp() {
        let dir = crate::testing::TempDir::new();
        let projects = dir.path().join("projects");
        let cwd = Path::new("/work/app");
        let project_dir = projects.join(project_folder_name("/work/app"));
        let memory_dir = project_dir.join("memory");
        std::fs::create_dir_all(&memory_dir).unwrap();

        let created = memory_dir.join("new_note.md");
        let edited = memory_dir.join("existing.md");
        let outside = dir.path().join("outside.md");

        std::fs::write(
            &created,
            "---\nname: new\nmodified: 2026-12-15T12:00:00Z\n---\nhello",
        )
        .unwrap();
        std::fs::write(
            &edited,
            "---\nname: existing\nmodified: 2026-12-15T12:01:00Z\n---\nline 1\nupdated",
        )
        .unwrap();
        std::fs::write(&outside, "keep me").unwrap();

        let lines = [
            json!({
                "uuid": "u0",
                "type": "assistant",
                "message": {"role": "assistant", "content": []}
            }),
            json!({
                "uuid": "u1",
                "parentUuid": "u0",
                "type": "user",
                "toolUseResult": {
                    "filePath": created.to_string_lossy(),
                    "originalFile": Value::Null,
                    "content": "---\nname: new\nmodified: 2026-12-15T10:00:00Z\n---\nhello"
                }
            }),
            json!({
                "uuid": "u2",
                "parentUuid": "u1",
                "type": "user",
                "toolUseResult": {
                    "filePath": edited.to_string_lossy(),
                    "originalFile": "---\nname: existing\nmodified: 2026-12-15T09:00:00Z\n---\nline 1\noriginal",
                    "oldString": "original",
                    "newString": "updated"
                }
            }),
            json!({
                "uuid": "u3",
                "parentUuid": "u2",
                "type": "user",
                "toolUseResult": {
                    "filePath": outside.to_string_lossy(),
                    "originalFile": Value::Null,
                    "content": "keep me"
                }
            }),
        ];
        let transcript = project_dir.join("sess-1.jsonl");
        let body: String = lines.iter().map(|v| format!("{v}\n")).collect();
        std::fs::write(&transcript, body).unwrap();

        let count = rollback_auto_memory(&projects, "sess-1", Some(cwd), "u0").unwrap();
        assert_eq!(count, 2);
        assert!(!created.exists(), "created memory file should be deleted");
        assert_eq!(
            std::fs::read_to_string(&edited).unwrap(),
            "---\nname: existing\nmodified: 2026-12-15T09:00:00Z\n---\nline 1\noriginal"
        );
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep me");
    }

    #[test]
    fn stops_on_interleaved_external_write_and_skips_modified_disk_file() {
        let mut collector = AutoMemoryRestoreCollector::default();
        let mem_path = "/p/memory/a.md";
        let lines = [
            json!({"uuid": "c0"}),
            // Older removed write: v0 -> v1
            json!({
                "uuid": "c1",
                "parentUuid": "c0",
                "toolUseResult": {
                    "filePath": mem_path,
                    "originalFile": "v0",
                    "content": "v1"
                }
            }),
            // Newer removed write saw "v1-external" instead of "v1" -> interleaved!
            json!({
                "uuid": "c2",
                "parentUuid": "c1",
                "toolUseResult": {
                    "filePath": mem_path,
                    "originalFile": "v1-external",
                    "content": "v2"
                }
            }),
        ];
        for line in &lines {
            collector.push(&line.to_string(), &|p| p == mem_path);
        }
        let restores = collector.resolve(Some("c2"), Some("c0"));
        assert_eq!(restores.len(), 1);
        assert_eq!(restores[0].expected, "v2");
        assert_eq!(
            restores[0].restore.as_deref(),
            Some("v1-external"),
            "must undo only writes after the interleaved external write"
        );
        assert!(!is_unchanged_since_removed_write(
            Some("changed-again"),
            &restores[0]
        ));
        assert!(is_unchanged_since_removed_write(Some("v2"), &restores[0]));
    }

    #[test]
    fn returns_empty_when_cursor_is_not_reached() {
        let mut collector = AutoMemoryRestoreCollector::default();
        collector.push(
            &json!({
                "uuid": "a1",
                "parentUuid": "missing",
                "toolUseResult": {
                    "filePath": "/p/memory/note.md",
                    "originalFile": Value::Null,
                    "content": "hi"
                }
            })
            .to_string(),
            &|_| true,
        );
        assert!(collector.resolve(Some("a1"), Some("cursor")).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_subdirectory_inside_memory_dir() {
        let dir = crate::testing::TempDir::new();
        let projects = dir.path().join("projects");
        let cwd = Path::new("/work/app");
        let project_dir = projects.join(project_folder_name("/work/app"));
        let memory_dir = project_dir.join("memory");
        let outside_dir = dir.path().join("outside");
        std::fs::create_dir_all(&memory_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();

        let outside_file = outside_dir.join("secret.md");
        std::fs::write(&outside_file, "new content").unwrap();
        let linked_sub = memory_dir.join("sub");
        std::os::unix::fs::symlink(&outside_dir, &linked_sub).unwrap();
        let escaped_path = linked_sub.join("secret.md");

        let lines = [
            json!({
                "uuid": "u0",
                "type": "assistant",
                "message": {"role": "assistant", "content": []}
            }),
            json!({
                "uuid": "u1",
                "parentUuid": "u0",
                "type": "user",
                "toolUseResult": {
                    "filePath": escaped_path.to_string_lossy(),
                    "originalFile": Value::Null,
                    "content": "new content"
                }
            }),
        ];
        let transcript = project_dir.join("sess-sym.jsonl");
        let body: String = lines.iter().map(|v| format!("{v}\n")).collect();
        std::fs::write(&transcript, body).unwrap();

        let count = rollback_auto_memory(&projects, "sess-sym", Some(cwd), "u0").unwrap();
        assert_eq!(count, 0, "symlinked subdirectory must be rejected");
        assert_eq!(
            std::fs::read_to_string(&outside_file).unwrap(),
            "new content",
            "outside file behind symlinked subdirectory must stay untouched"
        );
    }
}
