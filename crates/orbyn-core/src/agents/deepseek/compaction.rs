//! DeepSeek Harness compaction counts from Orbyn's own DSH session log.
//!
//! DSH writes compaction/summary and compaction/prune as log-only events into its
//! durable JSONL session log under DSH_HOME/sessions, but its ACP bridge forwards no
//! compaction updates. Orbyn reads the counts for the session it ran, read-only, and
//! emits the existing context.compacted event for Explain:
//!   coveredItems  = shadowedSeqs.length (exact; DSH's own /compact message says
//!                   "Compacted N history items"),
//!   coveredTokens = shadowedTokenCount (DSH's heuristic shadow-price estimate, never
//!                   provider-reported tied tokens; always marked estimated),
//!   trigger       = manual when sourceCommandId is present, else auto.
//! No summary, raw output or other session content is copied out of the log, and no
//! value is invented when the log, session or row is missing, malformed or unknown.
//!
//! Layout at the pinned DSH (JSONL persistence, format v4, zstd by default): the
//! current generation is
//!   sessions/<projectKey(cwd)>/<encodeSegment(sessionId)>/session.v4.jsonl.zstd
//! (or session.v4.jsonl when compression is none): a header row followed by one
//! JSONL row per durable event, each {type, seq, time, data}. The highest canonical
//! generation is the complete current one; migrations retain older generations and
//! never rewrite the current log. The ACP session id is the DSH session id. The read
//! is bounded to one session directory and one generation file, caps decompressed
//! bytes and row size, stops at the first malformed row, and treats missing,
//! unreadable, corrupt or unsupported logs as no counts.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use orbyn_contracts::{AgUiEvent, ThreadUsage};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::agents::driver::EngineEvent;
use crate::agents::driver::host::HostAcpAgent;

use super::runtime::Bundled;

const SESSIONS_DIR: &str = "sessions";
const SUPPORTED_FORMAT_VERSION: u64 = 4;
const MAX_LOG_BYTES: u64 = 64 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
const FORWARD_BUFFER: usize = 512;

/// Counts for one committed DSH compaction event; carries no summary or other content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompactionCounts {
    pub seq: u64,
    pub compaction_id: Option<String>,
    pub trigger: &'static str,
    pub covered_items: u64,
    pub covered_tokens: Option<u64>,
    pub prune: bool,
}

impl CompactionCounts {
    /// The context.compacted payload: counts and provenance only, never content.
    pub(crate) fn payload(&self) -> Value {
        let mut payload = serde_json::Map::new();
        payload.insert("trigger".into(), json!(self.trigger));
        if let Some(id) = &self.compaction_id {
            payload.insert("compactionId".into(), json!(id));
        }
        payload.insert("coveredItems".into(), json!(self.covered_items));
        payload.insert("coveredItemsSource".into(), json!("deepseek-session-log"));
        if let Some(tokens) = self.covered_tokens {
            payload.insert("coveredTokens".into(), json!(tokens));
            payload.insert("coveredTokensEstimated".into(), json!(true));
            payload.insert("coveredTokensSource".into(), json!("dsh-shadow-price"));
        }
        if self.prune {
            payload.insert("prune".into(), json!(true));
        }
        Value::Object(payload)
    }
}

/// Per-turn billable token usage recorded in a DSH durable session log row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TurnUsage {
    pub seq: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub total_tokens: u64,
    pub model: Option<String>,
}

impl TurnUsage {
    pub(crate) fn to_thread_usage(&self) -> ThreadUsage {
        let mut raw = serde_json::Map::new();
        raw.insert("inputTokens".into(), json!(self.input_tokens));
        raw.insert("outputTokens".into(), json!(self.output_tokens));
        raw.insert("totalTokens".into(), json!(self.total_tokens));
        raw.insert("tokens".into(), json!(self.total_tokens));
        if let Some(read) = self.cache_read_tokens {
            raw.insert("cacheReadTokens".into(), json!(read));
        }
        if let Some(write) = self.cache_write_tokens {
            raw.insert("cacheWriteTokens".into(), json!(write));
        }
        if let Some(reasoning) = self.reasoning_tokens {
            raw.insert("reasoningTokens".into(), json!(reasoning));
        }
        if let Some(model) = &self.model {
            raw.insert("model".into(), json!(model));
        }
        ThreadUsage {
            total_tokens: Some(self.total_tokens),
            context_window: None,
            raw: Value::Object(raw),
        }
    }
}

/// One readable DSH session log: the highest event seq, its committed compactions,
/// and per-turn billable token usage rows.
#[derive(Debug, Default)]
pub(crate) struct SessionLog {
    pub last_seq: Option<u64>,
    pub compactions: Vec<CompactionCounts>,
    pub usages: Vec<TurnUsage>,
}

/// Reads the current generation of one DSH session log. None when the session
/// directory or log is missing, unreadable, corrupt or an unsupported format: callers
/// then report nothing rather than inventing counts.
pub(crate) fn read_session_log(
    dsh_home: &Path,
    cwd: &Path,
    session_id: &str,
) -> Option<SessionLog> {
    if session_id.is_empty() {
        return None;
    }
    let root = dsh_home.join(SESSIONS_DIR);
    for dir in session_dirs(&root, cwd, session_id) {
        let Some((path, compressed)) = current_generation(&dir) else {
            continue;
        };
        return read_generation(&path, compressed, session_id);
    }
    None
}

/// Wraps a run's event channel. Every event is forwarded unchanged; for a bundled
/// DeepSeek run the DSH session log is read when the engine names its session (to
/// record the starting seq) and again at Finished, and each compaction written during
/// this run is emitted as context.compacted before Finished reaches the run store.
/// Only compactions from this run are emitted; older rows are skipped by seq.
pub(crate) fn watch(
    events: mpsc::Sender<EngineEvent>,
    dsh_home: PathBuf,
    cwd: PathBuf,
) -> mpsc::Sender<EngineEvent> {
    let (sender, mut receiver) = mpsc::channel(FORWARD_BUFFER);
    tokio::spawn(async move {
        let mut session: Option<String> = None;
        let mut since: Option<u64> = None;
        let mut saw_billable_usage = false;
        while let Some(event) = receiver.recv().await {
            let finished = matches!(&event, EngineEvent::Finished(_));
            if let EngineEvent::Session(id) = &event
                && session.as_deref() != Some(id.as_str())
            {
                since = read_session_log(&dsh_home, &cwd, id).and_then(|log| log.last_seq);
                session = Some(id.clone());
            }
            if let EngineEvent::Usage(usage) = &event
                && !crate::agents::usage::provider_usage::is_context_reading(&usage.raw)
            {
                saw_billable_usage = true;
            }
            if finished
                && let Some(id) = &session
                && let Some(log) = read_session_log(&dsh_home, &cwd, id)
            {
                for counts in log
                    .compactions
                    .into_iter()
                    .filter(|counts| since.is_none_or(|since| counts.seq > since))
                {
                    let event = EngineEvent::Agui(AgUiEvent::Custom {
                        name: "context.compacted".into(),
                        value: counts.payload(),
                    });
                    if events.send(event).await.is_err() {
                        return;
                    }
                }
                if !saw_billable_usage {
                    for usage in log
                        .usages
                        .into_iter()
                        .filter(|usage| since.is_none_or(|since| usage.seq > since))
                    {
                        if events
                            .send(EngineEvent::Usage(usage.to_thread_usage()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            }
            if events.send(event).await.is_err() {
                return;
            }
        }
    });
    sender
}

/// Wraps a run's events only for a ready bundled DeepSeek runtime; every other
/// driver's channel passes through unchanged.
pub(crate) fn watch_bundled(
    bundled: Option<&Bundled>,
    events: mpsc::Sender<EngineEvent>,
    cwd: &Path,
) -> mpsc::Sender<EngineEvent> {
    match bundled {
        Some(Bundled::Ready(launch)) => watch(events, launch.dsh_home.clone(), cwd.to_path_buf()),
        _ => events,
    }
}

/// The hosted-path counterpart: DeepSeek's hosted ACP agent carries DSH_HOME in its
/// launch environment; every other family passes through unchanged.
pub(crate) fn watch_hosted(
    agent: Option<&HostAcpAgent>,
    events: mpsc::Sender<EngineEvent>,
    cwd: &Path,
) -> mpsc::Sender<EngineEvent> {
    let Some(home) = agent
        .filter(|agent| agent.id == "deepseek")
        .and_then(|agent| agent.env.iter().find(|(name, _)| name == "DSH_HOME"))
        .map(|(_, home)| PathBuf::from(home.as_str()))
    else {
        return events;
    };
    watch(events, home, cwd.to_path_buf())
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn session_dirs(root: &Path, cwd: &Path, session_id: &str) -> Vec<PathBuf> {
    let encoded = encode_segment(session_id);
    let exact = root.join(project_key(cwd)).join(&encoded);
    if is_real_dir(&exact) {
        return vec![exact];
    }
    // The project key is lossy and bounded; fall back to the session id alone under
    // the sessions root, which still selects one session directory.
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return found;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let candidate = entry.path().join(&encoded);
        if is_real_dir(&candidate) {
            found.push(candidate);
        }
    }
    found.sort();
    found
}

fn current_generation(dir: &Path) -> Option<(PathBuf, bool)> {
    let mut best: Option<(u64, bool, PathBuf)> = None;
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let (stem, compressed) = match name.strip_suffix(".zstd") {
            Some(stem) => (stem.to_owned(), true),
            None => (name.into_owned(), false),
        };
        let version = match stem.as_str() {
            "session.jsonl" => Some(0),
            _ => stem
                .strip_prefix("session.v")
                .and_then(|rest| rest.strip_suffix(".jsonl"))
                .and_then(parse_generation),
        };
        let Some(version) = version else {
            continue;
        };
        let better = best
            .as_ref()
            .is_none_or(|(best_version, best_compressed, _)| {
                (version, compressed) > (*best_version, *best_compressed)
            });
        if better {
            best = Some((version, compressed, entry.path()));
        }
    }
    best.map(|(_, compressed, path)| (path, compressed))
}

fn parse_generation(text: &str) -> Option<u64> {
    if text.is_empty() || text.starts_with('0') || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn open_reader(path: &Path, compressed: bool) -> Option<Box<dyn BufRead>> {
    let file = File::open(path).ok()?;
    if compressed {
        let decoder = zstd::stream::read::Decoder::new(file).ok()?;
        Some(Box::new(BufReader::new(decoder)))
    } else {
        Some(Box::new(BufReader::new(file)))
    }
}

fn read_line_bounded<R: BufRead + ?Sized>(reader: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok((!line.is_empty()).then_some(line));
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.map_or(available.len(), |position| position + 1);
        if line.len() + take > MAX_LINE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "session log row is too long",
            ));
        }
        line.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            return Ok(Some(line));
        }
    }
}

fn read_generation(path: &Path, compressed: bool, session_id: &str) -> Option<SessionLog> {
    let mut reader = open_reader(path, compressed)?;
    let first = read_line_bounded(reader.as_mut()).ok()??;
    let mut total = first.len() as u64;
    if total > MAX_LOG_BYTES {
        return None;
    }
    let header: Value = serde_json::from_str(
        std::str::from_utf8(&first)
            .ok()?
            .trim_end_matches(['\r', '\n']),
    )
    .ok()?;
    if header.get("type").and_then(Value::as_str) != Some("session") {
        return None;
    }
    let version = header.get("version").and_then(Value::as_u64)?;
    if version > SUPPORTED_FORMAT_VERSION {
        return None;
    }
    if header.get("id").and_then(Value::as_str) != Some(session_id) {
        return None;
    }
    let mut log = SessionLog::default();
    loop {
        let line = match read_line_bounded(reader.as_mut()) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(_) => return None,
        };
        total += line.len() as u64;
        if total > MAX_LOG_BYTES {
            return None;
        }
        let Ok(text) = std::str::from_utf8(&line) else {
            break;
        };
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            continue;
        }
        // A malformed row ends the read: complete rows before it stay authoritative,
        // a torn or corrupt tail never produces a value.
        let Ok(row) = serde_json::from_str::<Value>(text) else {
            break;
        };
        let Some(kind) = row.get("type").and_then(Value::as_str) else {
            break;
        };
        let seq = row.get("seq").and_then(Value::as_u64);
        if let Some(seq) = seq {
            log.last_seq = Some(log.last_seq.map_or(seq, |last| last.max(seq)));
        }
        match kind {
            "compaction/summary" => {
                if let Some(counts) = compaction_counts(&row, seq, false) {
                    log.compactions.push(counts);
                }
            }
            "compaction/prune" => {
                if let Some(counts) = compaction_counts(&row, seq, true) {
                    log.compactions.push(counts);
                }
            }
            _ => {}
        }
        if let Some(usage) = turn_usage(&row, seq) {
            log.usages.push(usage);
        }
    }
    Some(log)
}

fn usage_count(usage: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|key| usage.get(*key).and_then(Value::as_u64))
}

fn turn_usage(row: &Value, seq: Option<u64>) -> Option<TurnUsage> {
    let seq = seq?;
    let data = row.get("data")?.as_object()?;
    let usage = data
        .get("usage")
        .or_else(|| data.get("message").and_then(|msg| msg.get("usage")))
        .filter(|value| value.is_object())?;
    let input = usage_count(
        usage,
        &[
            "inputTokens",
            "input_tokens",
            "promptTokens",
            "prompt_tokens",
        ],
    );
    let output = usage_count(
        usage,
        &[
            "outputTokens",
            "output_tokens",
            "completionTokens",
            "completion_tokens",
        ],
    );
    if input.is_none() && output.is_none() {
        return None;
    }
    let input_tokens = input.unwrap_or(0);
    let output_tokens = output.unwrap_or(0);
    let cache_read_tokens = usage_count(
        usage,
        &[
            "cacheReadTokens",
            "cachedInputTokens",
            "cachedReadTokens",
            "cache_read_tokens",
            "prompt_cache_hit_tokens",
        ],
    );
    let cache_write_tokens = usage_count(
        usage,
        &[
            "cacheWriteTokens",
            "cacheCreationTokens",
            "cachedWriteTokens",
            "cache_write_tokens",
        ],
    );
    let reasoning_tokens = usage_count(
        usage,
        &["reasoningTokens", "thoughtTokens", "reasoning_tokens"],
    );
    let total_tokens = usage_count(usage, &["totalTokens", "total_tokens"])
        .unwrap_or_else(|| input_tokens.saturating_add(output_tokens));
    if total_tokens == 0 && input_tokens == 0 && output_tokens == 0 {
        return None;
    }
    let model = data
        .get("model")
        .or_else(|| usage.get("model"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    Some(TurnUsage {
        seq,
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_write_tokens,
        reasoning_tokens,
        total_tokens,
        model,
    })
}

fn compaction_counts(row: &Value, seq: Option<u64>, prune: bool) -> Option<CompactionCounts> {
    let seq = seq?;
    let data = row.get("data")?.as_object()?;
    let shadowed = data.get("shadowedSeqs")?.as_array()?;
    if shadowed.iter().any(|value| value.as_u64().is_none()) {
        return None;
    }
    let covered_items = shadowed.len() as u64;
    let covered_tokens = data.get("shadowedTokenCount").and_then(Value::as_u64);
    let compaction_id = data
        .get("compactionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let manual = data
        .get("sourceCommandId")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    Some(CompactionCounts {
        seq,
        compaction_id: if prune { None } else { compaction_id },
        trigger: if manual && !prune { "manual" } else { "auto" },
        covered_items,
        covered_tokens,
        prune,
    })
}

/// DSH's project directory key: separators become "-", unsafe UTF-16 units become
/// ~XXXX, the slug is bounded to 251 units and wrapped in double hyphens.
fn project_key(cwd: &Path) -> String {
    let cwd = cwd.to_string_lossy();
    let mut readable = String::new();
    let mut separator_run = false;
    for unit in cwd.encode_utf16() {
        let ch = char::from_u32(unit as u32);
        if matches!(ch, Some('/' | '\\' | ':')) {
            if !separator_run {
                readable.push('-');
            }
            separator_run = true;
        } else if let Some(ch) = ch.filter(|ch| {
            *ch != '~' && (ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        }) {
            readable.push(ch);
            separator_run = false;
        } else {
            readable.push('~');
            readable.push_str(&format!("{unit:04X}"));
            separator_run = false;
        }
    }
    let slug = readable.trim_start_matches('-');
    let slug = if slug.is_empty() { "root" } else { slug };
    let bounded: String = slug.chars().take(251).collect();
    format!("--{bounded}--")
}

/// DSH's session path segment: safe code units stay literal, every other UTF-16 unit
/// becomes ~XXXX, and the whole segment "." or ".." is escaped.
fn encode_segment(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    if raw == "." {
        return "~002E".to_owned();
    }
    if raw == ".." {
        return "~002E~002E".to_owned();
    }
    let mut out = String::new();
    for unit in raw.encode_utf16() {
        match char::from_u32(unit as u32) {
            Some(ch)
                if ch != '~' && (ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-')) =>
            {
                out.push(ch);
            }
            _ => {
                out.push('~');
                out.push_str(&format!("{unit:04X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod usage_tests;
