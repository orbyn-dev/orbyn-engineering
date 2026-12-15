//! Read-only SQLite usage scanner for OpenCode (`opencode.db` and `opencode-*.db`).
//!
//! Opens databases strictly read-only (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`,
//! `PRAGMA query_only = ON`, `busy_timeout = 2000`) so Orbyn never creates, locks out,
//! or mutates OpenCode's live SQLite WAL files. Supports both v1 `message` and v2
//! `session_message` schemas, deduplicating forked sessions via `session_v2`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::profile::{display_path, history_home, history_root};
use super::scanners::Inference;
use super::{Engine, Tokens};

const BUSY_TIMEOUT_MS: u64 = 2_000;

/// Metadata snapshot of a SQLite DB and its optional `-wal` sidecar for cache invalidation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DbStamp {
    pub(super) size: u64,
    pub(super) modified: Option<SystemTime>,
    pub(super) wal_size: Option<u64>,
    pub(super) wal_modified: Option<SystemTime>,
}

/// Reads metadata for `db_path` and its optional `-wal` file without opening SQLite.
pub(super) fn db_stamp(db_path: &Path) -> Option<DbStamp> {
    let meta = std::fs::metadata(db_path).ok()?;
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal_meta = std::fs::metadata(Path::new(&wal_os)).ok();
    Some(DbStamp {
        size: meta.len(),
        modified: meta.modified().ok(),
        wal_size: wal_meta.as_ref().map(std::fs::Metadata::len),
        wal_modified: wal_meta.and_then(|m| m.modified().ok()),
    })
}

/// Discovers OpenCode data directories from `OPENCODE_DATA_DIR` (comma-separated) or
/// `${XDG_DATA_HOME:-~/.local/share}/opencode` (respecting the active history profile).
pub(super) fn discover_data_dirs() -> Vec<PathBuf> {
    let env_val = std::env::var("OPENCODE_DATA_DIR").ok();
    discover_data_dirs_from(env_val.as_deref(), history_root(Engine::Opencode))
}

fn discover_data_dirs_from(
    env_override: Option<&str>,
    default_root: Option<PathBuf>,
) -> Vec<PathBuf> {
    if let Some(raw) = env_override {
        let dirs: Vec<PathBuf> = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect();
        if !dirs.is_empty() {
            return dirs;
        }
    }
    default_root.into_iter().collect()
}

/// Matches `^opencode(?:-[a-zA-Z0-9_-]+)?\.db$`.
pub(crate) fn is_opencode_db_filename(name: &str) -> bool {
    if name == "opencode.db" {
        return true;
    }
    let Some(middle) = name
        .strip_prefix("opencode-")
        .and_then(|rest| rest.strip_suffix(".db"))
    else {
        return false;
    };
    !middle.is_empty()
        && middle
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Finds all matching OpenCode SQLite DB files across `dirs` (`opencode.db` first).
pub(super) fn find_db_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut dir_dbs = Vec::new();
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_file() {
                continue;
            }
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if is_opencode_db_filename(name) && seen.insert(path.clone()) {
                dir_dbs.push(path);
            }
        }
        dir_dbs.sort_by(|a, b| {
            let a_name = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let b_name = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let a_primary = a_name != "opencode.db";
            let b_primary = b_name != "opencode.db";
            (a_primary, a_name).cmp(&(b_primary, b_name))
        });
        found.extend(dir_dbs);
    }
    found
}

/// Display path for the primary OpenCode history directory.
pub(super) fn display_dirs(dirs: &[PathBuf]) -> Option<String> {
    let home = history_home();
    dirs.iter()
        .find(|dir| dir.is_dir())
        .or_else(|| dirs.first())
        .map(|dir| display_path(dir, home.as_deref()))
}

/// Maps `opencode-go` bare model IDs to `opencode_go/<model>` for pricing lookups.
pub(crate) fn normalize_model_id(model_id: &str, provider_id: Option<&str>) -> String {
    let trimmed = model_id.trim();
    if trimmed.is_empty() {
        return "unknown".to_owned();
    }
    let is_go = provider_id
        .map(|p| p.trim().to_ascii_lowercase())
        .is_some_and(|p| matches!(p.as_str(), "opencode-go" | "opencode_go"));
    if is_go && !trimmed.contains('/') {
        format!("opencode_go/{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

/// Whether a model on OpenCode is a free tier (`-free` suffix), which always keeps `$0`.
pub(crate) fn is_free_model(model: &str) -> bool {
    model.trim().to_ascii_lowercase().ends_with("-free")
}

/// Scans a single OpenCode SQLite database strictly read-only, returning deduplicated
/// `(dedup_key, day, model, tokens)` inference rows.
pub(super) fn scan_db(path: &Path) -> Option<Vec<Inference>> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS));
    let _ = conn.pragma_update(None, "query_only", "ON");

    let tables = existing_tables(&conn);
    if tables.is_empty() {
        return Some(Vec::new());
    }

    let mut rows = Vec::new();
    let mut seen = HashSet::new();

    if tables.contains("session_message") {
        let forks = if tables.contains("session_v2") {
            load_forks(&conn)
        } else {
            HashMap::new()
        };
        scan_v2_messages(&conn, &forks, &mut seen, &mut rows);
    }

    if tables.contains("message") {
        scan_v1_messages(&conn, &mut seen, &mut rows);
    }

    Some(rows)
}

fn existing_tables(conn: &Connection) -> HashSet<String> {
    let mut tables = HashSet::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('message', 'session_message', 'session_v2')",
    ) else {
        return tables;
    };
    if let Ok(iter) = stmt.query_map([], |row| row.get::<_, String>(0)) {
        for name in iter.flatten() {
            tables.insert(name);
        }
    }
    tables
}

fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info({table})");
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return cols;
    };
    if let Ok(iter) = stmt.query_map([], |row| row.get::<_, String>(1)) {
        for name in iter.flatten() {
            cols.insert(name);
        }
    }
    cols
}

#[derive(Clone)]
struct ForkEdge {
    parent_id: String,
    boundary: Option<i64>,
}

fn load_forks(conn: &Connection) -> HashMap<String, ForkEdge> {
    let cols = table_columns(conn, "session_v2");
    if !cols.contains("id") || !cols.contains("fork_session_id") {
        return HashMap::new();
    }
    let boundary_expr = if cols.contains("fork_boundary") {
        "fork_boundary"
    } else {
        "NULL"
    };
    let sql = format!(
        "SELECT id, fork_session_id, {boundary_expr} FROM session_v2 WHERE fork_session_id IS NOT NULL AND fork_session_id != ''"
    );
    let mut forks = HashMap::new();
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return forks;
    };
    if let Ok(iter) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<i64>>(2)?,
        ))
    }) {
        for (id, parent_id, boundary) in iter.flatten() {
            forks.insert(
                id,
                ForkEdge {
                    parent_id,
                    boundary,
                },
            );
        }
    }
    forks
}

/// Walks up `session_v2` fork edges while `seq <= fork_boundary`, returning the original
/// session that produced the message so forked copies share the same `${original_session}:${seq}` key.
fn resolve_original_session(
    session_id: &str,
    seq: Option<i64>,
    forks: &HashMap<String, ForkEdge>,
) -> String {
    let mut current = session_id;
    let mut visited = HashSet::new();
    while visited.insert(current) {
        let Some(edge) = forks.get(current) else {
            break;
        };
        let inherited = match (seq, edge.boundary) {
            (Some(s), Some(boundary)) => s <= boundary,
            (_, None) => false,
            (None, Some(_)) => false,
        };
        if !inherited {
            break;
        }
        current = edge.parent_id.as_str();
    }
    current.to_owned()
}

fn scan_v2_messages(
    conn: &Connection,
    forks: &HashMap<String, ForkEdge>,
    seen: &mut HashSet<String>,
    out: &mut Vec<Inference>,
) {
    let cols = table_columns(conn, "session_message");
    if !cols.contains("data") || !cols.contains("type") {
        return;
    }
    let id_expr = if cols.contains("id") { "id" } else { "''" };
    let session_expr = if cols.contains("session_id") {
        "session_id"
    } else {
        "''"
    };
    let seq_expr = if cols.contains("seq") {
        "seq"
    } else if cols.contains("sequence") {
        "sequence"
    } else {
        "NULL"
    };
    let time_expr = if cols.contains("time_created") {
        "time_created"
    } else {
        "NULL"
    };
    let sql = format!(
        "SELECT {id_expr}, {session_expr}, {seq_expr}, {time_expr}, data \
         FROM session_message WHERE type IN ('assistant', 'compaction')"
    );
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return;
    };
    let Ok(iter) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0).unwrap_or_default(),
            row.get::<_, String>(1).unwrap_or_default(),
            row.get::<_, Option<i64>>(2).ok().flatten(),
            row.get::<_, Option<i64>>(3).ok().flatten(),
            row.get::<_, String>(4).unwrap_or_default(),
        ))
    }) else {
        return;
    };
    for (id, session_id, seq, time_created, data_str) in iter.flatten() {
        let Ok(data) = serde_json::from_str::<Value>(&data_str) else {
            continue;
        };
        let Some((day, model, tokens)) = extract_message_usage(&data, time_created) else {
            continue;
        };
        let original = resolve_original_session(&session_id, seq, forks);
        let dedup_key = match seq {
            Some(s) => format!("{original}:{s}"),
            None => format!("{original}:{id}"),
        };
        if seen.insert(dedup_key.clone()) {
            out.push((dedup_key, day, model, tokens));
        }
    }
}

fn scan_v1_messages(conn: &Connection, seen: &mut HashSet<String>, out: &mut Vec<Inference>) {
    let cols = table_columns(conn, "message");
    if !cols.contains("data") {
        return;
    }
    let id_expr = if cols.contains("id") { "id" } else { "''" };
    let session_expr = if cols.contains("session_id") {
        "session_id"
    } else {
        "''"
    };
    let time_expr = if cols.contains("time_created") {
        "time_created"
    } else {
        "NULL"
    };
    let sql = format!("SELECT {id_expr}, {session_expr}, {time_expr}, data FROM message");
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return;
    };
    let Ok(iter) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0).unwrap_or_default(),
            row.get::<_, String>(1).unwrap_or_default(),
            row.get::<_, Option<i64>>(2).ok().flatten(),
            row.get::<_, String>(3).unwrap_or_default(),
        ))
    }) else {
        return;
    };
    for (id, session_id, time_created, data_str) in iter.flatten() {
        let Ok(data) = serde_json::from_str::<Value>(&data_str) else {
            continue;
        };
        let role_ok = matches!(
            (
                data.get("role").and_then(Value::as_str),
                data.get("type").and_then(Value::as_str),
            ),
            (Some("assistant"), _) | (_, Some("assistant" | "compaction")) | (None, None)
        );
        if !role_ok {
            continue;
        }
        let Some((day, model, tokens)) = extract_message_usage(&data, time_created) else {
            continue;
        };
        let dedup_key = if !id.is_empty() {
            format!("v1:{id}")
        } else {
            format!("v1:{session_id}:{}", time_created.unwrap_or_default())
        };
        if seen.insert(dedup_key.clone()) {
            out.push((dedup_key, day, model, tokens));
        }
    }
}

fn extract_message_usage(
    data: &Value,
    row_time_created: Option<i64>,
) -> Option<(String, String, Tokens)> {
    let tokens_val = data.get("tokens")?;
    let input = json_u64(tokens_val.get("input"));
    let output = json_u64(tokens_val.get("output"));
    let reasoning = json_u64(tokens_val.get("reasoning"));
    let cache = tokens_val.get("cache");
    let cache_read = cache
        .and_then(|c| c.get("read"))
        .map(Some)
        .map(json_u64)
        .unwrap_or_else(|| json_u64(tokens_val.get("cacheRead")));
    let cache_write = cache
        .and_then(|c| c.get("write"))
        .map(Some)
        .map(json_u64)
        .unwrap_or_else(|| json_u64(tokens_val.get("cacheWrite")));

    let tokens = Tokens {
        input,
        output: output.saturating_add(reasoning),
        cache_read,
        cache_write,
    };
    if tokens.total() == 0 {
        return None;
    }

    let raw_model = data
        .get("modelID")
        .and_then(Value::as_str)
        .or_else(|| data.pointer("/model/id").and_then(Value::as_str))
        .unwrap_or("unknown");
    let provider = data
        .get("providerID")
        .and_then(Value::as_str)
        .or_else(|| data.pointer("/model/providerID").and_then(Value::as_str));
    let model = normalize_model_id(raw_model, provider);

    let day = data
        .pointer("/time/created")
        .and_then(day_from_json)
        .or_else(|| row_time_created.and_then(day_from_epoch))
        .unwrap_or_else(|| "unknown".to_owned());

    Some((day, model, tokens))
}

fn json_u64(value: Option<&Value>) -> u64 {
    let Some(value) = value else {
        return 0;
    };
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|v| u64::try_from(v).ok()))
        .or_else(|| {
            value
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v as u64)
        })
        .unwrap_or(0)
}

fn day_from_json(value: &Value) -> Option<String> {
    if let Some(num) = value.as_i64() {
        return day_from_epoch(num);
    }
    if let Some(num) = value.as_u64() {
        return i64::try_from(num).ok().and_then(day_from_epoch);
    }
    value
        .as_str()
        .and_then(|s| s.get(..10))
        .filter(|s| s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-')
        .map(str::to_owned)
}

fn day_from_epoch(raw: i64) -> Option<String> {
    let secs = if raw >= 10_000_000_000 {
        raw / 1_000
    } else {
        raw
    };
    time::OffsetDateTime::from_unix_timestamp(secs)
        .ok()
        .map(|dt| dt.date().to_string())
}

#[cfg(test)]
#[path = "opencode_usage_tests.rs"]
mod tests;
