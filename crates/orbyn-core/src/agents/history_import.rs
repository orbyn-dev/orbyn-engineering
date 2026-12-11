//! Claude, Codex and Pi conversations saved in the engines' own history folders, found
//! and imported as threads that resume them. Only the head of each Claude and Codex file
//! is read, for its session id, folder and first prompt; a Pi file is also counted, within
//! a byte budget, for its message count and last time. Nothing is written there, and a
//! client names a session only by engine and id, never by path.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use orbyn_contracts::{
    HistoryScan, HistorySession, HistorySessionImported, ImportHistorySession, NativeSessionCount,
};
use serde_json::Value;

use crate::agents::usage::{Engine, history_root, pi_history_root};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::NewThread;

/// Files listed per engine, newest first.
const MAX_FILES: usize = 400;
/// Bytes and lines read from the head of one file.
const HEAD_BYTES: u64 = 64 * 1024;
const HEAD_LINES: usize = 200;
/// Folders visited under a history root, so a deep tree cannot stall the scan.
const MAX_DIRS: usize = 4000;
const MAX_TITLE: usize = 120;
/// Pi's file is read whole to count its messages. A file larger than this is skipped and
/// the scan says it was cut, as for more files than `MAX_FILES`.
const PI_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Lines counted in one Pi file.
const PI_FILE_LINES: usize = 200_000;
/// Bytes of Pi files counted in one scan; a file past it is skipped and the scan says it was cut.
const PI_SCAN_BYTES: u64 = 256 * 1024 * 1024;

/// The histories this module reads. Muse keeps a log of its own and none is imported.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Claude,
    Codex,
    Pi,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Pi => "pi",
        }
    }
}

struct Found {
    kind: Kind,
    path: PathBuf,
    modified: SystemTime,
}

/// `.jsonl` files under `root`, newest first, at most `MAX_FILES`; true when cut.
fn history_files(which: Kind, root: &Path) -> (Vec<Found>, bool) {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    let mut visited = 0;
    while let Some(dir) = pending.pop() {
        visited += 1;
        if visited > MAX_DIRS {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            // Symlinks are not followed, so the scan stays inside the history folder.
            // Claude keeps a session's subagent transcripts under `<session>/subagents`,
            // with the parent's id; they are not conversations of their own.
            if kind.is_dir() && entry.file_name() != "subagents" {
                pending.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
                let modified = entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                found.push(Found {
                    kind: which,
                    path,
                    modified,
                });
            }
        }
    }
    // Pi names a file by its start time, so the name orders files of one second.
    found.sort_by(|a, b| (b.modified, &b.path).cmp(&(a.modified, &a.path)));
    let truncated = found.len() > MAX_FILES || visited > MAX_DIRS;
    found.truncate(MAX_FILES);
    (found, truncated)
}

/// `.jsonl` conversations under `root`, by the same rules as `history_files` but
/// without reading any file or its time, so counting stays cheap. True when the
/// folder count cut it short.
fn count_history_files(root: &Path) -> (u64, bool) {
    let mut count = 0;
    let mut pending = vec![root.to_path_buf()];
    let mut visited = 0;
    while let Some(dir) = pending.pop() {
        visited += 1;
        if visited > MAX_DIRS {
            return (count, true);
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && entry.file_name() != "subagents" {
                pending.push(entry.path());
            } else if kind.is_file() && entry.path().extension().is_some_and(|ext| ext == "jsonl") {
                count += 1;
            }
        }
    }
    (count, false)
}

struct Head {
    session_id: String,
    cwd: String,
    title: Option<String>,
}

fn clip(text: &str) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() || line.starts_with('<') {
        return None;
    }
    Some(line.chars().take(MAX_TITLE).collect())
}

fn claude_text(message: &Value) -> Option<String> {
    let content = message.get("content")?;
    if let Some(text) = content.as_str() {
        return clip(text);
    }
    content
        .as_array()?
        .iter()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
        .find_map(|part| part.get("text").and_then(Value::as_str).and_then(clip))
}

/// The session id, folder and first prompt from the first lines of a history file.
fn read_head(kind: Kind, path: &Path) -> Option<Head> {
    let file = std::fs::File::open(path).ok()?;
    let reader = BufReader::new(file.take(HEAD_BYTES));
    let mut session_id = None;
    let mut cwd = None;
    let mut title = None;
    for line in reader.lines().take(HEAD_LINES) {
        let Ok(line) = line else { break };
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        match kind {
            Kind::Claude => {
                session_id = session_id.or_else(|| text("sessionId"));
                cwd = cwd.or_else(|| text("cwd"));
                if title.is_none() && value.get("type").and_then(Value::as_str) == Some("user") {
                    title = value.get("message").and_then(claude_text);
                }
            }
            Kind::Codex => {
                let payload = value.get("payload");
                let field = |key: &str| {
                    payload
                        .and_then(|payload| payload.get(key))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                };
                match value.get("type").and_then(Value::as_str) {
                    Some("session_meta") => {
                        session_id = session_id.or_else(|| field("id"));
                        cwd = cwd.or_else(|| field("cwd"));
                    }
                    Some("event_msg") if field("type").as_deref() == Some("user_message") => {
                        title = title.or_else(|| field("message").as_deref().and_then(clip));
                    }
                    _ => {}
                }
            }
            // Pi writes `{"type":"session","id","cwd"}` first, then entries; a user
            // message carries its text in `message.content`.
            Kind::Pi => match value.get("type").and_then(Value::as_str) {
                Some("session") => {
                    session_id = session_id.or_else(|| text("id"));
                    cwd = cwd.or_else(|| text("cwd"));
                }
                Some("message") => {
                    let message = value.get("message");
                    if title.is_none()
                        && message
                            .and_then(|message| message.get("role"))
                            .and_then(Value::as_str)
                            == Some("user")
                    {
                        title = message.and_then(claude_text);
                    }
                }
                _ => {}
            },
        }
        if session_id.is_some() && cwd.is_some() && title.is_some() {
            break;
        }
    }
    let session_id = session_id.filter(|id| valid_id(id))?;
    Some(Head {
        session_id,
        cwd: cwd.filter(|cwd| Path::new(cwd).is_absolute())?,
        title,
    })
}

/// The history file that holds a session. Claude and Codex name a session by its id and the
/// newest file naming it is taken; Pi resumes by its session file, so `session` is that path and
/// is accepted only when the scan under `root` lists that very file (no link followed).
pub(crate) fn find_session_file(kind: Kind, root: &Path, session: &str) -> Option<PathBuf> {
    let (files, _) = history_files(kind, root);
    files.into_iter().find_map(|found| {
        if kind == Kind::Pi {
            // Pi resumes by its session file, and the recorded name keeps whichever separator the
            // host wrote: compare the path (whose components read `/` and `\` alike on Windows),
            // never the text, or a listing's `\` fails to match a recorded `/`.
            return (found.path.as_path() == Path::new(session)).then_some(found.path);
        }
        let head = read_head(kind, &found.path)?;
        (head.session_id.as_str() == session).then_some(found.path)
    })
}

/// Where an engine's own history lives, resolved for this process.
pub(crate) fn kind_root(kind: Kind) -> Option<PathBuf> {
    match kind {
        Kind::Claude => history_root(Engine::Claude),
        Kind::Codex => history_root(Engine::Codex),
        Kind::Pi => pi_history_root(),
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn rfc3339(time: SystemTime) -> String {
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    time::OffsetDateTime::from_unix_timestamp(i64::try_from(seconds).unwrap_or(0))
        .ok()
        .and_then(|time| {
            time.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned())
}

fn same_folder(a: &str, b: &str) -> bool {
    let canonical = |path: &str| crate::util::canonicalize(Path::new(path)).ok();
    match (canonical(a), canonical(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

impl Core {
    /// How many conversation files Claude, Codex or Pi keeps in its own history folder. It
    /// counts files and opens none, so a forked Pi session counts once per file.
    pub fn native_session_count(&self, engine: &str) -> Result<NativeSessionCount> {
        let kind = match engine {
            "claude" => Kind::Claude,
            "codex" => Kind::Codex,
            "pi" => Kind::Pi,
            _ => {
                return Err(CoreError::Unsupported(
                    "Orbyn reads no history folder for this engine.".into(),
                ));
            }
        };
        let (count, truncated) = kind_root(kind)
            .filter(|root| root.is_dir())
            .map_or((0, false), |root| count_history_files(&root));
        Ok(NativeSessionCount {
            engine: engine.to_owned(),
            count,
            truncated,
        })
    }

    /// Saved Claude, Codex and Pi conversations, newest first within each engine, matched
    /// to projects.
    pub fn scan_history(&self) -> Result<HistoryScan> {
        let (entries, truncated) = self.scan_entries(&[
            (Kind::Claude, history_root(Engine::Claude)),
            (Kind::Codex, history_root(Engine::Codex)),
            (Kind::Pi, pi_history_root()),
        ])?;
        Ok(HistoryScan {
            sessions: entries.into_iter().map(|entry| entry.session).collect(),
            truncated,
        })
    }

    fn scan_entries(&self, roots: &[(Kind, Option<PathBuf>)]) -> Result<(Vec<Entry>, bool)> {
        let projects = self.store.list_projects()?;
        let mut entries: Vec<Entry> = Vec::new();
        let mut truncated = false;
        let mut folders: HashMap<String, Option<&orbyn_contracts::Project>> = HashMap::new();
        // Files are newest first, so the first of a session's files is the one kept.
        let mut seen: HashMap<(&'static str, String), usize> = HashMap::new();
        for (kind, root) in roots {
            let Some(root) = root.as_ref().filter(|root| root.is_dir()) else {
                continue;
            };
            let (files, cut) = history_files(*kind, root);
            truncated |= cut;
            let mut pi_bytes = 0;
            for found in files {
                let Some(head) = read_head(found.kind, &found.path) else {
                    continue;
                };
                let name = found.kind.name();
                // Pi resumes by its session file; the others by the session id.
                let resume = if found.kind == Kind::Pi {
                    let Some(path) = found.path.to_str() else {
                        continue;
                    };
                    path.to_owned()
                } else {
                    head.session_id.clone()
                };
                if let Some(first) = seen.get(&(name, head.session_id.clone())) {
                    // A Pi fork leaves a second file with the same session id; the newest
                    // file is listed, and a thread that holds the other one still counts.
                    entries[*first].siblings.push(resume);
                    continue;
                }
                let mut message_count = None;
                let mut updated = rfc3339(found.modified);
                if found.kind == Kind::Pi {
                    let Some(stats) = pi_stats(&found.path, &mut pi_bytes) else {
                        truncated = true;
                        continue;
                    };
                    message_count = Some(stats.messages);
                    if let Some(last) = stats.last {
                        updated = last;
                    }
                }
                seen.insert((name, head.session_id.clone()), entries.len());
                let project = *folders.entry(head.cwd.clone()).or_insert_with(|| {
                    projects
                        .iter()
                        .find(|project| !project.scratch && same_folder(&project.path, &head.cwd))
                });
                entries.push(Entry {
                    session: HistorySession {
                        engine: name.to_owned(),
                        title: head.title.unwrap_or_else(|| head.session_id.clone()),
                        session_id: head.session_id,
                        cwd: head.cwd,
                        updated_at: updated,
                        project_id: project.map(|project| project.id.clone()),
                        importable: project.is_some_and(|project| project.trusted),
                        thread_id: None,
                        message_count,
                    },
                    resume,
                    siblings: Vec::new(),
                });
            }
        }
        for entry in &mut entries {
            let Some(project_id) = entry.session.project_id.as_deref() else {
                continue;
            };
            let name = entry.session.engine.as_str();
            let held = std::iter::once(&entry.resume).chain(&entry.siblings);
            for resume in held {
                if let Some(thread) = self
                    .store
                    .thread_for_native_session(name, project_id, resume)?
                {
                    entry.session.thread_id = Some(thread);
                    break;
                }
            }
        }
        Ok((entries, truncated))
    }

    /// Imports one scanned session as a thread in its trusted project. The thread
    /// starts with no copied messages and resumes the engine's own session.
    pub fn import_history(&self, request: &ImportHistorySession) -> Result<HistorySessionImported> {
        let (entries, _) = self.scan_entries(&[
            (Kind::Claude, history_root(Engine::Claude)),
            (Kind::Codex, history_root(Engine::Codex)),
            (Kind::Pi, pi_history_root()),
        ])?;
        self.import_from(entries, request)
    }

    fn import_from(
        &self,
        entries: Vec<Entry>,
        request: &ImportHistorySession,
    ) -> Result<HistorySessionImported> {
        let Entry {
            session, resume, ..
        } = entries
            .into_iter()
            .find(|entry| {
                entry.session.engine == request.engine
                    && entry.session.session_id == request.session_id
            })
            .ok_or_else(|| CoreError::NotFound("history session".into()))?;
        let Some(project_id) = session.project_id.as_deref() else {
            return Err(CoreError::Invalid(
                "Add the session's folder as a project first.".into(),
            ));
        };
        if !session.importable {
            return Err(CoreError::Invalid(
                "Trust the session's project before importing it.".into(),
            ));
        }
        self.check_engine_enabled(&session.engine, project_id)?;
        // A Pi fork's other file may already hold a thread.
        if let Some(thread_id) = session.thread_id {
            return Ok(HistorySessionImported {
                thread_id,
                imported: false,
            });
        }
        let project = self.store.project(project_id)?;
        let (thread, imported) = self.store.import_native_thread(
            NewThread {
                project_id: project.id.clone(),
                title: session.title,
                engine: session.engine.clone(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            },
            &resume,
            &[],
        )?;
        Ok(HistorySessionImported {
            thread_id: thread.id,
            imported,
        })
    }
}

/// One listed session and what resumes it: the session id, or for Pi its session file.
struct Entry {
    session: HistorySession,
    resume: String,
    /// Other files of the same Pi session, older than the listed one.
    siblings: Vec<String>,
}

struct PiStats {
    messages: u32,
    last: Option<String>,
}

/// What a Pi file holds: its user and assistant messages and the latest entry time. A line
/// that is not JSON is skipped. `None` when the file cannot be read, is larger than
/// `PI_FILE_BYTES` or would take the scan past `PI_SCAN_BYTES`.
fn pi_stats(path: &Path, spent: &mut u64) -> Option<PiStats> {
    let file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok().filter(|meta| meta.is_file())?.len();
    if size > PI_FILE_BYTES || spent.saturating_add(size) > PI_SCAN_BYTES {
        return None;
    }
    *spent += size;
    let mut messages: u32 = 0;
    let mut last: Option<time::OffsetDateTime> = None;
    for line in BufReader::new(file.take(PI_FILE_BYTES))
        .lines()
        .take(PI_FILE_LINES)
    {
        let Ok(line) = line else { break };
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("type").and_then(Value::as_str) == Some("message") {
            let role = value
                .get("message")
                .and_then(|message| message.get("role"))
                .and_then(Value::as_str);
            if matches!(role, Some("user" | "assistant")) {
                messages = messages.saturating_add(1);
            }
        }
        let stamp = value
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(|text| {
                time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
                    .ok()
            });
        if let Some(stamp) = stamp
            && last.is_none_or(|latest| stamp > latest)
        {
            last = Some(stamp);
        }
    }
    let last = last.and_then(|stamp| {
        stamp
            .to_offset(time::UtcOffset::UTC)
            .format(&time::format_description::well_known::Rfc3339)
            .ok()
    });
    Some(PiStats { messages, last })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CoreConfig, store::NewProject, testing::TempDir};

    #[test]
    fn the_count_takes_every_conversation_file_and_no_subagent_transcript() {
        let dir = TempDir::new();
        let root = dir.path();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::create_dir_all(root.join("a/s1/subagents")).unwrap();
        std::fs::write(root.join("a/one.jsonl"), "").unwrap();
        std::fs::write(root.join("a/b/two.jsonl"), "").unwrap();
        std::fs::write(root.join("a/notes.txt"), "").unwrap();
        std::fs::write(root.join("a/s1/subagents/side.jsonl"), "").unwrap();
        assert_eq!(count_history_files(root), (2, false));
    }

    fn core(dir: &TempDir) -> Core {
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        Core::open(config).unwrap()
    }

    fn write(path: &Path, lines: &[Value]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        std::fs::write(path, text.join("\n")).unwrap();
    }

    #[test]
    fn reads_only_ids_folders_and_first_prompts_and_imports_into_trusted_projects() {
        use serde_json::json;
        let dir = TempDir::new();
        let core = core(&dir);
        let folder = dir.path().join("work");
        std::fs::create_dir_all(&folder).unwrap();
        let cwd = folder.to_str().unwrap().to_owned();
        // Absolute on every platform; a bare `/x` has no drive on Windows.
        let elsewhere = dir.path().join("elsewhere").to_str().unwrap().to_owned();
        let claude = dir.path().join("claude");
        let codex = dir.path().join("codex");
        write(
            &claude.join("-work").join("c1.jsonl"),
            &[
                json!({"type": "summary", "summary": "ignored"}),
                json!({"type": "user", "sessionId": "c1", "cwd": cwd,
                    "message": {"role": "user", "content": [{"type": "text", "text": "Fix   the\nlogin bug"}]}}),
                json!({"type": "assistant", "message": {"content": "PRIVATE_SENTINEL"}}),
            ],
        );
        write(
            &codex.join("2026/11/06").join("rollout-x.jsonl"),
            &[
                json!({"type": "session_meta", "payload": {"id": "k1", "cwd": elsewhere}}),
                json!({"type": "event_msg", "payload": {"type": "user_message", "message": "<environment>"}}),
                json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Add tests"}}),
            ],
        );
        write(
            &claude.join("bad").join("b.jsonl"),
            &[json!({"sessionId": "../x", "cwd": cwd})],
        );
        let subagent = json!({"type": "user", "sessionId": "c1", "cwd": cwd, "isSidechain": true,
            "message": {"role": "user", "content": "Subagent brief"}});
        write(
            &claude
                .join("-work")
                .join("c1")
                .join("subagents")
                .join("agent-1.jsonl"),
            std::slice::from_ref(&subagent),
        );
        write(&claude.join("-work").join("side.jsonl"), &[subagent]);
        // A second file of the same session lists once.
        write(
            &claude.join("-copy").join("c1.jsonl"),
            &[
                json!({"type": "user", "sessionId": "c1", "cwd": cwd, "message": {"content": "Fix the login bug"}}),
            ],
        );
        let roots = [(Kind::Claude, Some(claude)), (Kind::Codex, Some(codex))];
        let scan = scan_of(&core, &roots);
        assert_eq!(
            scan.sessions.len(),
            2,
            "unsafe ids, subagents and repeats are skipped"
        );
        assert!(!format!("{scan:?}").contains("Subagent brief"));
        let by_id = |id: &str| {
            scan.sessions
                .iter()
                .find(|s| s.session_id == id)
                .unwrap()
                .clone()
        };
        assert_eq!(by_id("c1").title, "Fix the login bug");
        assert_eq!(by_id("k1").title, "Add tests");
        assert!(by_id("c1").project_id.is_none());
        assert!(!format!("{scan:?}").contains("PRIVATE_SENTINEL"));

        let project = core
            .store
            .add_project(NewProject {
                path: &cwd,
                name: "work",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let request = ImportHistorySession {
            engine: "claude".into(),
            session_id: "c1".into(),
        };
        let untrusted = core
            .import_from(core.scan_entries(&roots).unwrap().0, &request)
            .unwrap_err();
        assert!(untrusted.to_string().contains("Trust"), "{untrusted}");
        core.store.trust_project(&project.id, "test").unwrap();
        let first = core
            .import_from(core.scan_entries(&roots).unwrap().0, &request)
            .unwrap();
        assert!(first.imported);
        let again = core
            .import_from(core.scan_entries(&roots).unwrap().0, &request)
            .unwrap();
        assert_eq!(
            (again.thread_id.as_str(), again.imported),
            (first.thread_id.as_str(), false)
        );
        let thread = core.store.thread(&first.thread_id).unwrap();
        assert_eq!(thread.title, "Fix the login bug");
        assert_eq!(thread.engine, "claude");
        let scan = scan_of(&core, &roots);
        assert_eq!(
            by_id_in(&scan, "c1").thread_id.as_deref(),
            Some(first.thread_id.as_str())
        );
        let missing = ImportHistorySession {
            engine: "codex".into(),
            session_id: "nope".into(),
        };
        assert!(matches!(
            core.import_from(core.scan_entries(&roots).unwrap().0, &missing),
            Err(CoreError::NotFound(_))
        ));
    }

    fn scan_of(core: &Core, roots: &[(Kind, Option<PathBuf>)]) -> HistoryScan {
        let (entries, truncated) = core.scan_entries(roots).unwrap();
        HistoryScan {
            sessions: entries.into_iter().map(|entry| entry.session).collect(),
            truncated,
        }
    }

    fn by_id_in(scan: &HistoryScan, id: &str) -> HistorySession {
        scan.sessions
            .iter()
            .find(|s| s.session_id == id)
            .unwrap()
            .clone()
    }

    /// Pi's own layout: `sessions/--<cwd with its separators as "-">--/<time with ":" as
    /// "-">_<uuid>.jsonl`, a `session` line, then entries that form a tree through `parentId`.
    /// On Windows the drive colon is replaced as well, since a folder name cannot hold one:
    /// `C:\Users\ana\proj` is `--C--Users-ana-proj--`. The scan below never reads this name.
    fn pi_file(agent: &Path, cwd: &str, stamp: &str, id: &str) -> PathBuf {
        let folder = format!(
            "--{}--",
            cwd.trim_start_matches('/').replace(['/', '\\', ':'], "-")
        );
        agent
            .join("sessions")
            .join(folder)
            .join(format!("{stamp}_{id}.jsonl"))
    }

    fn pi_lines(id: &str, cwd: &str, prompt: &str, turns: usize) -> Vec<Value> {
        use serde_json::json;
        let mut lines = vec![
            json!({"type": "session", "version": 3, "id": id, "timestamp": "2026-12-05T10:00:00.000Z", "cwd": cwd}),
            json!({"type": "model_change", "id": "m0", "parentId": null, "timestamp": "2026-12-05T10:00:00.100Z",
                "provider": "ollama", "modelId": "qwen3:0.6b"}),
            json!({"type": "thinking_level_change", "id": "t0", "parentId": "m0",
                "timestamp": "2026-12-05T10:00:00.200Z", "thinkingLevel": "off"}),
        ];
        let mut parent = "t0".to_owned();
        for turn in 0..turns {
            let user = format!("u{turn}");
            let reply = format!("a{turn}");
            let minute = 1 + turn;
            lines.push(json!({"type": "message", "id": user, "parentId": parent,
                "timestamp": format!("2026-12-05T10:{minute:02}:00.000Z"),
                "message": {"role": "user", "content": [{"type": "text", "text": if turn == 0 { prompt } else { "and more" }}],
                    "timestamp": 1_764_928_800_000_u64}}));
            lines.push(json!({"type": "message", "id": reply, "parentId": user,
                "timestamp": format!("2026-12-05T10:{minute:02}:30.000Z"),
                "message": {"role": "assistant", "content": [{"type": "text", "text": "PRIVATE_PI_REPLY"}]}}));
            parent = reply;
        }
        lines
    }

    fn pi_scan(core: &Core, agent: &Path) -> (HistoryScan, Vec<Entry>) {
        let roots = [(Kind::Pi, Some(agent.join("sessions")))];
        let (entries, truncated) = core.scan_entries(&roots).unwrap();
        let scan = HistoryScan {
            sessions: entries.iter().map(|entry| entry.session.clone()).collect(),
            truncated,
        };
        (scan, entries)
    }

    fn pi_project(core: &Core, cwd: &str) -> orbyn_contracts::Project {
        core.store
            .add_project(NewProject {
                path: cwd,
                name: "pi-work",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap()
    }

    #[test]
    fn a_pi_session_lists_with_its_counts_and_imports_by_its_session_file() {
        let dir = TempDir::new();
        let core = core(&dir);
        let folder = dir.path().join("pi-work");
        std::fs::create_dir_all(&folder).unwrap();
        let cwd = folder.to_str().unwrap().to_owned();
        let agent = dir.path().join("pi-agent");
        let id = "019b0000-0000-7000-8000-000000000001";
        let file = pi_file(&agent, &cwd, "2026-12-05T10-00-00-000Z", id);
        let mut lines = pi_lines(id, &cwd, "Explain   the\nbuild", 2);
        // A corrupt line and a tool result: neither is a message of the conversation.
        lines.insert(4, Value::String("not an entry".into()));
        write(&file, &lines);
        let mut text = std::fs::read_to_string(&file).unwrap();
        text = text.replace("\"not an entry\"", "{\"type\": \"message\", broken");
        std::fs::write(&file, text).unwrap();

        let (scan, _) = pi_scan(&core, &agent);
        assert_eq!(scan.sessions.len(), 1, "{scan:?}");
        assert!(!scan.truncated);
        let listed = &scan.sessions[0];
        assert_eq!(listed.engine, "pi");
        assert_eq!(listed.session_id, id);
        assert_eq!(listed.cwd, cwd);
        assert_eq!(listed.title, "Explain the build");
        assert_eq!(listed.message_count, Some(4));
        assert_eq!(listed.updated_at, "2026-12-05T10:02:30Z");
        assert!(listed.project_id.is_none() && !listed.importable);
        assert!(!format!("{scan:?}").contains("PRIVATE_PI_REPLY"));

        let project = pi_project(&core, &cwd);
        let request = ImportHistorySession {
            engine: "pi".into(),
            session_id: id.into(),
        };
        let untrusted = core.import_from(pi_scan(&core, &agent).1, &request);
        assert!(untrusted.unwrap_err().to_string().contains("Trust"));
        core.store.trust_project(&project.id, "test").unwrap();
        assert!(pi_scan(&core, &agent).0.sessions[0].importable);
        let first = core
            .import_from(pi_scan(&core, &agent).1, &request)
            .unwrap();
        assert!(first.imported);
        let again = core
            .import_from(pi_scan(&core, &agent).1, &request)
            .unwrap();
        assert_eq!(
            (again.thread_id.as_str(), again.imported),
            (first.thread_id.as_str(), false)
        );
        let thread = core.store.thread(&first.thread_id).unwrap();
        assert_eq!(
            (thread.engine.as_str(), thread.title.as_str()),
            ("pi", "Explain the build")
        );
        assert_eq!(thread.cwd, project.path);
        // The thread resumes Pi's own session file, by the path Pi names it with, and copies no message.
        assert_eq!(
            core.store.engine_session(&thread.id).unwrap().as_deref(),
            file.to_str()
        );
        let (scan, _) = pi_scan(&core, &agent);
        assert_eq!(
            scan.sessions[0].thread_id.as_deref(),
            Some(thread.id.as_str())
        );
    }

    #[test]
    fn a_pi_fork_lists_once_by_session_id_with_the_newest_file_and_finds_a_thread_on_either() {
        let dir = TempDir::new();
        let core = core(&dir);
        let folder = dir.path().join("pi-work");
        std::fs::create_dir_all(&folder).unwrap();
        let cwd = folder.to_str().unwrap().to_owned();
        let agent = dir.path().join("pi-agent");
        let id = "019b0000-0000-7000-8000-000000000002";
        // The fork's cut file is a prefix of its longer sibling; the newest file is listed.
        let cut = pi_file(&agent, &cwd, "2026-12-05T10-00-00-000Z", id);
        let full = pi_file(&agent, &cwd, "2026-12-05T11-00-00-000Z", id);
        write(&cut, &pi_lines(id, &cwd, "Plan the release", 1));
        write(&full, &pi_lines(id, &cwd, "Plan the release", 3));
        let old = SystemTime::now() - std::time::Duration::from_secs(600);
        std::fs::File::options()
            .write(true)
            .open(&cut)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let project = pi_project(&core, &cwd);
        core.store.trust_project(&project.id, "test").unwrap();

        let (scan, entries) = pi_scan(&core, &agent);
        assert_eq!(scan.sessions.len(), 1, "{scan:?}");
        assert_eq!(scan.sessions[0].message_count, Some(6));
        assert_eq!(entries[0].resume, full.to_str().unwrap());
        assert_eq!(entries[0].siblings, [cut.to_str().unwrap()]);

        // A thread made from the older file is the thread of the session.
        let (held, _) = core
            .store
            .import_native_thread(
                NewThread {
                    project_id: project.id.clone(),
                    title: "Plan the release".into(),
                    engine: "pi".into(),
                    model: None,
                    cwd: cwd.clone(),
                    worktree: None,
                    skill_profile: None,
                    parent_thread_id: None,
                    relation: None,
                    scratch: false,
                },
                cut.to_str().unwrap(),
                &[],
            )
            .unwrap();
        let (scan, entries) = pi_scan(&core, &agent);
        assert_eq!(
            scan.sessions[0].thread_id.as_deref(),
            Some(held.id.as_str())
        );
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn a_pi_scan_skips_unreadable_oversized_unsafe_and_linked_files() {
        let dir = TempDir::new();
        let core = core(&dir);
        let folder = dir.path().join("pi-work");
        std::fs::create_dir_all(&folder).unwrap();
        let cwd = folder.to_str().unwrap().to_owned();
        let agent = dir.path().join("pi-agent");
        let good = "019b0000-0000-7000-8000-000000000003";
        write(
            &pi_file(&agent, &cwd, "2026-12-05T10-00-00-000Z", good),
            &pi_lines(good, &cwd, "kept", 1),
        );
        // Larger than a file the scan reads whole: skipped, and the scan says it was cut.
        let big = pi_file(&agent, &cwd, "2026-12-05T10-01-00-000Z", "big");
        write(&big, &pi_lines("big", &cwd, "too big", 1));
        std::fs::OpenOptions::new()
            .write(true)
            .open(&big)
            .unwrap()
            .set_len(PI_FILE_BYTES + 1)
            .unwrap();
        // A session id that is not safe, a relative folder, no session line, and a file that is not UTF-8.
        write(
            &pi_file(&agent, &cwd, "2026-12-05T10-02-00-000Z", "x"),
            &pi_lines("../x", &cwd, "unsafe id", 1),
        );
        write(
            &pi_file(&agent, &cwd, "2026-12-05T10-03-00-000Z", "rel"),
            &pi_lines("rel", "work", "relative", 1),
        );
        write(
            &pi_file(&agent, &cwd, "2026-12-05T10-04-00-000Z", "nosession"),
            &pi_lines("nosession", &cwd, "headless", 1)[1..],
        );
        let binary = pi_file(&agent, &cwd, "2026-12-05T10-05-00-000Z", "binary");
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        std::fs::write(&binary, [0xff, 0xfe, 0x00, b'\n']).unwrap();
        #[cfg(unix)]
        {
            // Nothing outside the agent folder is followed, file or folder.
            let outside = dir.path().join("outside");
            let leaked = pi_file(&outside, &cwd, "2026-12-05T10-06-00-000Z", "leak");
            write(&leaked, &pi_lines("leak", &cwd, "outside", 1));
            std::os::unix::fs::symlink(&leaked, agent.join("sessions/leak.jsonl")).unwrap();
            std::os::unix::fs::symlink(outside.join("sessions"), agent.join("sessions/linked"))
                .unwrap();
        }

        let (scan, _) = pi_scan(&core, &agent);
        let ids: Vec<&str> = scan
            .sessions
            .iter()
            .map(|s| s.session_id.as_str())
            .collect();
        // `nosession` has no session line, so it has no id; `rel` has no usable folder.
        assert_eq!(ids, [good], "{scan:?}");
        assert!(scan.truncated, "the oversized file is reported as cut");
        assert!(!format!("{scan:?}").contains("outside"));
    }

    #[test]
    fn a_pi_scan_stops_counting_past_its_byte_budget() {
        let dir = TempDir::new();
        let cwd = dir.path().join("w");
        let file = dir.path().join("s.jsonl");
        write(&file, &pi_lines("s", cwd.to_str().unwrap(), "hi", 1));
        let size = std::fs::metadata(&file).unwrap().len();
        let mut spent = PI_SCAN_BYTES - size + 1;
        assert!(pi_stats(&file, &mut spent).is_none());
        let mut spent = 0;
        assert_eq!(pi_stats(&file, &mut spent).map(|s| s.messages), Some(2));
        assert_eq!(spent, size);
        assert!(pi_stats(&dir.path().join("missing.jsonl"), &mut spent).is_none());
    }

    #[test]
    fn a_pi_file_is_found_under_any_folder_name_because_the_scan_never_reads_it() {
        let dir = TempDir::new();
        let core = core(&dir);
        let folder = dir.path().join("pi-work");
        std::fs::create_dir_all(&folder).unwrap();
        let cwd = folder.to_str().unwrap().to_owned();
        let agent = dir.path().join("pi-agent");
        let id = "019b0000-0000-7000-8000-000000000004";
        // A name Pi never writes, two folders down: the scan goes by the `.jsonl` file and
        // the `cwd` in the `session` line, so Pi's `--<folder>--` spelling decides nothing.
        let file = agent
            .join("sessions")
            .join("not-pis-name")
            .join("nested")
            .join("one.jsonl");
        write(&file, &pi_lines(id, &cwd, "Explain the build", 1));
        let (scan, _) = pi_scan(&core, &agent);
        assert_eq!(scan.sessions.len(), 1, "{scan:?}");
        assert_eq!(scan.sessions[0].cwd, cwd);
        assert_eq!(scan.sessions[0].title, "Explain the build");
    }

    /// A Pi folder recorded with the drive letter and backslashes, in other case than the
    /// project is registered with: Windows paths are case-insensitive, so it is the same
    /// folder and the same project.
    #[cfg(windows)]
    #[test]
    fn a_windows_drive_folder_lists_and_matches_its_project_whatever_the_case() {
        let dir = TempDir::new();
        let core = core(&dir);
        let folder = dir.path().join("pi-work");
        std::fs::create_dir_all(&folder).unwrap();
        // The real folder, as it is written: a drive letter and backslashes on Windows.
        let cwd = folder.to_str().unwrap().to_owned();
        assert!(Path::new(&cwd).is_absolute(), "{cwd}");
        // The same folder in other case, spelled through the prefix that already resolves.
        let shouted = dir.path().join("PI-WORK").to_str().unwrap().to_owned();
        assert_ne!(shouted, cwd, "the test needs a second spelling");
        let agent = dir.path().join("pi-agent");
        let id = "019b0000-0000-7000-8000-000000000010";
        write(
            &pi_file(&agent, &shouted, "2026-12-05T10-00-00-000Z", id),
            &pi_lines(id, &shouted, "Fix   the\nbuild", 2),
        );

        let (scan, _) = pi_scan(&core, &agent);
        assert_eq!(scan.sessions.len(), 1, "{scan:?}");
        assert_eq!(scan.sessions[0].cwd, shouted);
        assert_eq!(scan.sessions[0].title, "Fix the build");
        assert!(scan.sessions[0].project_id.is_none(), "{scan:?}");

        // The folder registered as it is written is the project of the other spelling.
        let project = pi_project(&core, &cwd);
        let (scan, _) = pi_scan(&core, &agent);
        assert_eq!(
            scan.sessions[0].project_id.as_deref(),
            Some(project.id.as_str()),
            "{scan:?}"
        );
        assert!(!scan.sessions[0].importable);
        core.store.trust_project(&project.id, "test").unwrap();
        let request = ImportHistorySession {
            engine: "pi".into(),
            session_id: id.into(),
        };
        let imported = core
            .import_from(pi_scan(&core, &agent).1, &request)
            .unwrap();
        assert!(imported.imported);
        let thread = core.store.thread(&imported.thread_id).unwrap();
        assert_eq!(thread.cwd, project.path);
    }

    /// A UNC folder is absolute on Windows, so the session is listed and left for a project
    /// to claim; a folder with no drive (`C:proj`, `\Users\ana`) names none on its own.
    #[cfg(windows)]
    #[test]
    fn a_windows_scan_takes_a_unc_folder_and_refuses_a_folder_with_no_drive() {
        let dir = TempDir::new();
        let core = core(&dir);
        let agent = dir.path().join("pi-agent");
        let unc = r"\\server\share\proj";
        let unc_id = "019b0000-0000-7000-8000-000000000011";
        write(
            &pi_file(&agent, unc, "2026-12-05T10-00-00-000Z", unc_id),
            &pi_lines(unc_id, unc, "List the share", 1),
        );
        for (index, cwd) in [r"C:proj", r"\Users\ana\proj"].into_iter().enumerate() {
            let id = format!("019b0000-0000-7000-8000-00000000002{index}");
            let stamp = format!("2026-12-05T10-0{index}-00-000Z");
            write(
                &pi_file(&agent, cwd, &stamp, &id),
                &pi_lines(&id, cwd, "No drive", 1),
            );
        }

        let (scan, _) = pi_scan(&core, &agent);
        assert_eq!(scan.sessions.len(), 1, "{scan:?}");
        assert_eq!(scan.sessions[0].cwd, unc);
        assert_eq!(scan.sessions[0].title, "List the share");
        assert!(scan.sessions[0].project_id.is_none(), "{scan:?}");
    }

    /// Pi's folder name on Windows: the separators and the drive colon become `-`, because
    /// a Windows folder name cannot hold a colon (`--C:-Users-ana-proj--` is refused by the
    /// system). The name is the test's layout only; the scan never reads it.
    #[cfg(windows)]
    #[test]
    fn a_windows_pi_folder_name_replaces_the_drive_colon_and_both_separators() {
        let file = pi_file(
            Path::new(r"C:\agent"),
            r"C:\Users\ana\proj",
            "2026-12-05T10-00-00-000Z",
            "019b0000-0000-7000-8000-000000000012",
        );
        let name = file
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(name, "--C--Users-ana-proj--");
        assert!(
            !name.contains(':'),
            "a Windows folder name cannot hold a colon"
        );
        assert_eq!(
            file.file_name().unwrap().to_str().unwrap(),
            "2026-12-05T10-00-00-000Z_019b0000-0000-7000-8000-000000000012.jsonl"
        );
    }

    /// Windows links are reparse points, which `file_type` reports as neither a file nor a
    /// folder, so the scan leaves them alone as it does on Unix. A machine without the
    /// privilege to make a link cannot run this case.
    #[cfg(windows)]
    #[test]
    fn a_windows_pi_scan_follows_no_link_out_of_the_agent_folder() {
        let dir = TempDir::new();
        let core = core(&dir);
        let folder = dir.path().join("pi-work");
        std::fs::create_dir_all(&folder).unwrap();
        let cwd = folder.to_str().unwrap().to_owned();
        let agent = dir.path().join("pi-agent");
        let kept = "019b0000-0000-7000-8000-000000000013";
        write(
            &pi_file(&agent, &cwd, "2026-12-05T10-00-00-000Z", kept),
            &pi_lines(kept, &cwd, "kept", 1),
        );
        let outside = dir.path().join("outside");
        let leak = "019b0000-0000-7000-8000-000000000014";
        let leaked = pi_file(&outside, &cwd, "2026-12-05T10-01-00-000Z", leak);
        write(&leaked, &pi_lines(leak, &cwd, "outside", 1));
        let sessions = agent.join("sessions");
        let file_link = std::os::windows::fs::symlink_file(&leaked, sessions.join("leak.jsonl"));
        let dir_link =
            std::os::windows::fs::symlink_dir(outside.join("sessions"), sessions.join("linked"));
        if file_link.is_err() || dir_link.is_err() {
            return;
        }

        let (scan, _) = pi_scan(&core, &agent);
        let ids: Vec<&str> = scan
            .sessions
            .iter()
            .map(|s| s.session_id.as_str())
            .collect();
        assert_eq!(ids, [kept], "{scan:?}");
        assert!(!format!("{scan:?}").contains("outside"));
    }
}
