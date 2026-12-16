//! Local Antigravity SQLite + protobuf conversation history scanner.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rusqlite::{Connection, OpenFlags};

use super::super::profile::{HistoryEnv, display_path, history_home};
use super::super::scan::{EngineProgress, ScanCache, ScanOutcome};
use super::super::{FileCosts, FileTotals, STANDARD_TIER, Tokens};
use super::history_proto::{
    ParsedMetadata, bytes_at, decode_fields, is_concrete_model, model_id_fallback, parse_metadata,
    proto_timestamp, remember_model,
};

#[derive(Clone)]
pub(crate) struct CachedAntigravityDb {
    fingerprint: (u64, Option<SystemTime>, u64, Option<SystemTime>),
    data: Option<AntigravityDbData>,
}

#[derive(Clone)]
struct AntigravityDbData {
    candidates: Vec<UsageCandidate>,
    models: HashMap<u64, Option<String>>,
}

#[derive(Clone)]
struct UsageCandidate {
    timestamp_ms: i64,
    model: String,
    tokens: Tokens,
    model_id: u64,
    model_quality: u8,
    keys: Vec<String>,
    timestamp_quality: u8,
}

fn read_database(path: &Path, fallback_ms: i64) -> Result<Option<AntigravityDbData>, ()> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| ())?;
    let _ = conn.execute_batch("PRAGMA busy_timeout = 100; BEGIN;");
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .map_err(|_| ())?;
    let tables: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| ())?
        .collect::<Result<_, _>>()
        .map_err(|_| ())?;
    if !tables.contains("gen_metadata") && !tables.contains("steps") {
        return Ok(None);
    }

    let read_table = |sql: &str, step: bool| -> Result<Vec<(i64, ParsedMetadata)>, ()> {
        let mut s = conn.prepare(sql).map_err(|_| ())?;
        let mut rows = s.query([]).map_err(|_| ())?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next().map_err(|_| ())? {
            let idx: i64 = row.get(0).map_err(|_| ())?;
            let Some(blob) = row.get::<_, Option<Vec<u8>>>(1).map_err(|_| ())? else {
                if step {
                    continue;
                } else {
                    return Err(());
                }
            };
            entries.push((idx, parse_metadata(&blob, step)?));
        }
        entries.sort_by_key(|(idx, _)| *idx);
        Ok(entries)
    };
    let generations = if tables.contains("gen_metadata") {
        read_table("SELECT idx, data FROM gen_metadata ORDER BY rowid", false)?
    } else {
        Vec::new()
    };
    let mut trajectory_ms = None;
    if tables.contains("trajectory_metadata_blob") {
        let mut s = conn
            .prepare("SELECT data FROM trajectory_metadata_blob")
            .map_err(|_| ())?;
        let mut rows = s.query([]).map_err(|_| ())?;
        while let Some(row) = rows.next().map_err(|_| ())? {
            if trajectory_ms.is_none() {
                let blob: Vec<u8> = row.get(0).map_err(|_| ())?;
                if let Some(tb) = bytes_at(&decode_fields(&blob, &[2])?, 2) {
                    trajectory_ms = proto_timestamp(&decode_fields(tb, &[1, 2])?);
                }
            }
        }
    }
    let steps = if tables.contains("steps") {
        read_table("SELECT idx, metadata FROM steps ORDER BY rowid", true)?
    } else {
        Vec::new()
    };

    let mut models = HashMap::new();
    for (_, entry) in generations.iter().chain(steps.iter()) {
        if entry.model_id > 0 && is_concrete_model(&entry.model) {
            remember_model(&mut models, entry.model_id, Some(&entry.model));
        }
    }
    let gen_map: HashMap<i64, &ParsedMetadata> =
        generations.iter().map(|(idx, e)| (*idx, e)).collect();
    let mut candidates = Vec::new();
    for (is_step, entries) in [(true, &steps), (false, &generations)] {
        for (idx, entry) in entries {
            for usage in &entry.usages {
                if usage.tokens.total() == 0 {
                    continue;
                }
                let model_id = if usage.model_id > 0 {
                    usage.model_id
                } else {
                    entry.model_id
                };
                let matches = |m: &ParsedMetadata| model_id == 0 || m.model_id == model_id;
                let model = if matches(entry) && !entry.model.is_empty() {
                    entry.model.clone()
                } else if is_step
                    && let Some(g) = gen_map.get(idx)
                    && matches(g)
                    && !g.model.is_empty()
                {
                    g.model.clone()
                } else {
                    String::new()
                };
                candidates.push(UsageCandidate {
                    timestamp_ms: entry.timestamp_ms.or(trajectory_ms).unwrap_or(fallback_ms),
                    model_quality: if is_concrete_model(&model) {
                        4
                    } else if !model.is_empty() {
                        1
                    } else {
                        0
                    },
                    model,
                    tokens: usage.tokens,
                    model_id,
                    keys: usage.keys.clone(),
                    timestamp_quality: if entry.timestamp_ms.is_some() {
                        2
                    } else if trajectory_ms.is_some() {
                        1
                    } else {
                        0
                    },
                });
            }
        }
    }
    Ok(Some(AntigravityDbData { candidates, models }))
}

struct Group {
    candidate: UsageCandidate,
    parent: usize,
    size: usize,
    owner: usize,
}

fn find(groups: &mut [Group], mut idx: usize) -> usize {
    let mut root = idx;
    while groups[root].parent != root {
        root = groups[root].parent;
    }
    while idx != root {
        let next = groups[idx].parent;
        groups[idx].parent = root;
        idx = next;
    }
    root
}

fn merge(groups: &mut [Group], left: usize, right: usize) {
    let (mut a, mut b) = (find(groups, left), find(groups, right));
    if a == b {
        return;
    }
    if groups[a].size < groups[b].size {
        std::mem::swap(&mut a, &mut b);
    }
    let (t_owner, t_mq, t_tq, t_ts, t_tok) = (
        groups[a].owner,
        groups[a].candidate.model_quality,
        groups[a].candidate.timestamp_quality,
        groups[a].candidate.timestamp_ms,
        groups[a].candidate.tokens,
    );
    let (s_owner, s_mq, s_tq, s_ts, s_model, s_tok, s_size) = (
        groups[b].owner,
        groups[b].candidate.model_quality,
        groups[b].candidate.timestamp_quality,
        groups[b].candidate.timestamp_ms,
        groups[b].candidate.model.clone(),
        groups[b].candidate.tokens,
        groups[b].size,
    );
    if s_mq > t_mq || (s_mq == t_mq && s_owner < t_owner) {
        groups[a].candidate.model = s_model;
        groups[a].candidate.model_quality = s_mq;
    }
    if s_tq > t_tq || (s_tq == t_tq && s_ts < t_ts) {
        groups[a].candidate.timestamp_ms = s_ts;
        groups[a].candidate.timestamp_quality = s_tq;
    }
    groups[a].candidate.tokens = Tokens {
        input: t_tok.input.max(s_tok.input),
        output: t_tok.output.max(s_tok.output),
        cache_read: t_tok.cache_read.max(s_tok.cache_read),
        cache_write: t_tok.cache_write.max(s_tok.cache_write),
    };
    groups[a].owner = t_owner.min(s_owner);
    groups[a].size += s_size;
    groups[b].parent = a;
}

fn resolve_candidates(pending: Vec<&AntigravityDbData>) -> FileTotals {
    let mut models = HashMap::new();
    for data in &pending {
        for (id, model) in &data.models {
            remember_model(&mut models, *id, model.as_deref());
        }
    }
    let (mut groups, mut identities) = (Vec::<Group>::new(), HashMap::<String, usize>::new());
    for data in pending {
        for cand in &data.candidates {
            let learned = models.get(&cand.model_id).and_then(|v| v.as_deref());
            let fallback = (!matches!(models.get(&cand.model_id), Some(None)))
                .then(|| model_id_fallback(cand.model_id))
                .flatten();
            let model = if cand.model_quality == 4 {
                cand.model.clone()
            } else if let Some(l) = learned {
                l.to_owned()
            } else if let Some(fb) = fallback {
                fb.to_owned()
            } else if !cand.model.is_empty() {
                cand.model.clone()
            } else if cand.model_id > 0 {
                format!("antigravity-model-{}", cand.model_id)
            } else {
                "antigravity-unknown".to_owned()
            };
            let model_quality = if cand.model_quality == 4 {
                4
            } else if learned.is_some() {
                3
            } else if fallback.is_some() {
                2
            } else {
                cand.model_quality
            };
            let idx = groups.len();
            let keys = cand.keys.clone();
            groups.push(Group {
                candidate: UsageCandidate {
                    model,
                    model_quality,
                    ..cand.clone()
                },
                parent: idx,
                size: 1,
                owner: idx,
            });
            for key in keys {
                if let Some(&existing) = identities.get(&key) {
                    merge(&mut groups, idx, existing);
                }
                identities.insert(key, idx);
            }
        }
    }
    let mut totals = BTreeMap::new();
    for (idx, group) in groups.iter().enumerate() {
        if group.parent == idx {
            let day = time::OffsetDateTime::from_unix_timestamp(
                group.candidate.timestamp_ms.div_euclid(1000),
            )
            .ok()
            .map(|dt| dt.date().to_string())
            .unwrap_or_else(|| "unknown".to_owned());
            totals
                .entry((day, group.candidate.model.clone(), STANDARD_TIER.to_owned()))
                .or_insert_with(Tokens::default)
                .add(group.candidate.tokens);
        }
    }
    totals
}

fn expand_tilde(raw: &str, home: Option<&Path>) -> PathBuf {
    if raw == "~" {
        return home.map_or_else(|| PathBuf::from(raw), Path::to_path_buf);
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(h) = home
    {
        return h.join(rest);
    }
    PathBuf::from(raw)
}

pub(crate) fn antigravity_roots(data_dir: Option<&Path>) -> Vec<PathBuf> {
    let env = HistoryEnv::from_process();
    let mut raw_roots = Vec::new();
    if let Some(configured) = env
        .antigravity_data_dir
        .as_deref()
        .filter(|v| !v.trim().is_empty())
    {
        for part in configured
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let path = expand_tilde(part, env.own_home().as_deref());
            if env.owns(&path) {
                raw_roots.push(path);
            }
        }
    } else if let Some(home) = env.own_home() {
        for name in [
            "antigravity",
            "antigravity-cli",
            "antigravity-ide",
            "antigravity-backup",
        ] {
            raw_roots.push(home.join(".gemini").join(name));
        }
        raw_roots.push(home.join(".config").join("antigravity"));
    }
    if let Some(dir) = data_dir
        && let Ok(entries) = std::fs::read_dir(dir.join("providers").join("antigravity"))
    {
        for entry in entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|ft| ft.is_dir()))
        {
            raw_roots.push(entry.path().join("antigravity-acp"));
        }
    }
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for root in raw_roots {
        let resolved = std::fs::canonicalize(&root).unwrap_or(root);
        let conv = resolved.join("conversations");
        let chosen = if conv.is_dir() {
            std::fs::canonicalize(&conv).unwrap_or(conv)
        } else {
            resolved
        };
        if seen.insert(chosen.clone()) {
            out.push(chosen);
        }
    }
    out
}

fn collect_db_files(dir: &Path, visited: &mut HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut sorted: Vec<_> = entries.flatten().collect();
    sorted.sort_by_key(|e| e.file_name());
    for entry in sorted {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            collect_db_files(&path, visited, out);
        } else if ft.is_file()
            && path.extension().is_some_and(|e| e == "db")
            && path
                .file_name()
                .is_some_and(|n| n != "conversation_summaries.db")
        {
            let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if visited.insert(canonical) {
                out.push(path);
            }
        }
    }
}

pub(crate) fn scan_antigravity(
    data_dir: Option<&Path>,
    cache: &mut ScanCache,
    stop: Option<&tokio_util::sync::CancellationToken>,
    progress: &EngineProgress,
) -> ScanOutcome {
    let existing: Vec<PathBuf> = antigravity_roots(data_dir)
        .into_iter()
        .filter(|r| r.is_dir())
        .collect();
    if existing.is_empty() {
        progress.reset();
        return ScanOutcome::no_history();
    }
    scan_antigravity_dirs(&existing, cache, stop, progress, &mut || {})
}

pub(crate) fn scan_antigravity_dirs(
    dirs: &[PathBuf],
    cache: &mut ScanCache,
    stop: Option<&tokio_util::sync::CancellationToken>,
    progress: &EngineProgress,
    on_file: &mut dyn FnMut(),
) -> ScanOutcome {
    progress.reset();
    let shown = dirs
        .first()
        .map(|first| display_path(first, history_home().as_deref()));
    let (mut visited, mut files) = (HashSet::new(), Vec::new());
    for dir in dirs.iter().filter(|d| d.is_dir()) {
        collect_db_files(dir, &mut visited, &mut files);
    }
    progress.set_total(u32::try_from(files.len()).unwrap_or(u32::MAX));
    let (mut scanned, mut skipped, mut parsed_paths) = (0u32, 0u32, Vec::new());
    for path in files {
        if stop.is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
            break;
        }
        if read_db_cached(&path, cache) {
            scanned += 1;
            parsed_paths.push(path);
        } else {
            skipped += 1;
        }
        progress.file_done();
        on_file();
    }
    let pending: Vec<&AntigravityDbData> = parsed_paths
        .iter()
        .filter_map(|p| cache.antigravity.get(p).and_then(|c| c.data.as_ref()))
        .collect();
    ScanOutcome {
        status: "scanned".to_owned(),
        scanned,
        skipped,
        totals: resolve_candidates(pending),
        reported_costs: FileCosts::new(),
        history_path: shown,
    }
}

fn read_db_cached(path: &Path, cache: &mut ScanCache) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let wal_path = PathBuf::from(format!("{}-wal", path.display()));
    let (wal_size, wal_mod) = match std::fs::metadata(&wal_path) {
        Ok(w) if w.len() > 0 => (w.len(), w.modified().ok()),
        _ => (0, None),
    };
    let fp = (meta.len(), meta.modified().ok(), wal_size, wal_mod);
    if cache
        .antigravity
        .get(path)
        .is_some_and(|c| c.fingerprint == fp)
    {
        return true;
    }
    let fallback_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0);
    let Ok(data) = read_database(path, fallback_ms) else {
        cache.antigravity.remove(path);
        return false;
    };
    cache.antigravity.insert(
        path.to_path_buf(),
        CachedAntigravityDb {
            fingerprint: fp,
            data,
        },
    );
    true
}
