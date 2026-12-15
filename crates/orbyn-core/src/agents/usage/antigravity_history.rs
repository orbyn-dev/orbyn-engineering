//! Local Antigravity SQLite + protobuf conversation history scanner.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rusqlite::{Connection, OpenFlags};

use super::profile::{HistoryEnv, display_path, history_home};
use super::scan::{EngineProgress, ScanCache, ScanResult};
use super::{FileTotals, STANDARD_TIER, Tokens};

#[derive(Clone)]
pub(super) struct CachedAntigravityDb {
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

#[derive(Clone, Copy)]
enum Field<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

fn decode_fields<'a>(bytes: &'a [u8], wanted: &[u32]) -> Result<HashMap<u32, Vec<Field<'a>>>, ()> {
    let mut offset = 0usize;
    let mut out: HashMap<u32, Vec<Field<'a>>> = HashMap::new();
    let varint = |off: &mut usize| -> Result<u64, ()> {
        let mut value = 0u64;
        for shift in (0..70).step_by(7) {
            let byte = *bytes.get(*off).ok_or(())?;
            *off += 1;
            if shift == 63 && byte > 1 {
                return Err(());
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(value);
            }
        }
        Err(())
    };
    while offset < bytes.len() {
        let tag = varint(&mut offset)?;
        let number = u32::try_from(tag >> 3).map_err(|_| ())?;
        if number == 0 {
            return Err(());
        }
        let field = match tag & 7 {
            0 => Field::Varint(varint(&mut offset)?),
            1 => {
                offset = offset
                    .checked_add(8)
                    .filter(|&e| e <= bytes.len())
                    .ok_or(())?;
                continue;
            }
            5 => {
                offset = offset
                    .checked_add(4)
                    .filter(|&e| e <= bytes.len())
                    .ok_or(())?;
                continue;
            }
            2 => {
                let len = usize::try_from(varint(&mut offset)?).map_err(|_| ())?;
                if len > bytes.len() - offset {
                    return Err(());
                }
                let slice = &bytes[offset..offset + len];
                offset += len;
                if !wanted.contains(&number) {
                    continue;
                }
                Field::Bytes(slice)
            }
            _ => return Err(()),
        };
        if wanted.contains(&number) {
            out.entry(number).or_default().push(field);
        }
    }
    Ok(out)
}

fn num_at(fields: &HashMap<u32, Vec<Field<'_>>>, key: u32) -> u64 {
    match fields.get(&key).and_then(|v| v.first()) {
        Some(Field::Varint(n)) => *n,
        _ => 0,
    }
}

fn bytes_at<'a>(fields: &'a HashMap<u32, Vec<Field<'a>>>, key: u32) -> Option<&'a [u8]> {
    match fields.get(&key).and_then(|v| v.first()) {
        Some(Field::Bytes(b)) => Some(*b),
        _ => None,
    }
}

fn text_at(fields: &HashMap<u32, Vec<Field<'_>>>, key: u32) -> Result<String, ()> {
    match bytes_at(fields, key) {
        None => Ok(String::new()),
        Some(bytes) => std::str::from_utf8(bytes)
            .map(|s| s.trim().to_owned())
            .map_err(|_| ()),
    }
}

fn proto_timestamp(fields: &HashMap<u32, Vec<Field<'_>>>) -> Option<i64> {
    let seconds = num_at(fields, 1);
    if seconds == 0 {
        return None;
    }
    i64::try_from(seconds)
        .ok()?
        .checked_mul(1000)?
        .checked_add(i64::try_from(num_at(fields, 2) / 1_000_000).ok()?)
}

fn model_id_fallback(id: u64) -> Option<&'static str> {
    Some(match id {
        246 => "gemini-2.5-pro",
        312 => "gemini-2.5-flash",
        313 | 329 => "gemini-2.5-flash-thinking",
        330 => "gemini-2.5-flash-lite",
        281 | 282 => "claude-sonnet-4",
        290 | 291 => "claude-opus-4",
        333 | 334 => "claude-sonnet-4-5",
        340 | 341 => "claude-haiku-4-5",
        342 => "gpt-oss-120b-medium",
        1026 => "claude-opus-4-6",
        1035 => "claude-sonnet-4-6",
        1016 | 1036 | 1037 => "gemini-3.1-pro",
        1018 | 1047 | 1084 => "gemini-3-flash-preview",
        1020 => "gemini-3.5-flash-medium",
        1021 => "gemini-3.1-flash-image",
        1050 => "gemini-3.1-flash-lite",
        1071 => "gemini-3.6-flash-high",
        1072 => "gemini-3.6-flash-medium",
        1073 => "gemini-3.6-flash-low",
        1132 | 1133 => "gemini-3.5-flash-high",
        1187 => "gemini-3.5-flash-extra-low",
        1196 | 1266 => "gemini-3.6-flash",
        1298 => "gemini-3.7-flash-high",
        1299 => "gemini-3.7-flash-medium",
        1300 => "gemini-3.7-flash-low",
        1301 => "gemini-3.7-flash-tiered",
        1318 => "gemini-3.8-flash-high",
        1319 => "gemini-3.8-flash-medium",
        1320 => "gemini-3.8-flash-low",
        1322 => "gemini-3.8-flash-tiered",
        1402 => "claude-opus-5-5",
        1417..=1419 => "gemini-4-argon",
        1427 | 1437 => "gemini-4-carbon",
        1525..=1527 => "gemini-4-hydrogen",
        1532 | 1533 => "gemini-4-neon",
        1537 => "gemini-pro-orchestrator-neon",
        1667 => "gemini-pro-orchestrator",
        1669 => "gemini-4-hydrogen-orchestrator",
        1681 => "gemini-pro-orchestrator-argon",
        _ => return None,
    })
}

/// Normalizes Antigravity effort and routing variant model IDs to their base pricing model.
pub(crate) fn antigravity_rate_model(model: &str) -> String {
    let base = if model.starts_with("gemini-") && model.ends_with("-h") {
        &model[..model.len() - 2]
    } else {
        [
            "-extra-low",
            "-low",
            "-medium",
            "-high",
            "-tiered",
            "-control",
            "-thinking",
            "-agent",
            "-orchestrator",
            "-trial",
            "-n",
            "-r",
        ]
        .into_iter()
        .find_map(|s| model.strip_suffix(s))
        .unwrap_or(model)
    };
    if is_gemini3_flash_agent(model) {
        return "gemini-3.5-flash".to_owned();
    }
    match model {
        "gemini-3.7-flash-safety-le" => "gemini-3.7-flash".to_owned(),
        "gemini-pro-orchestrator-neon" => "gemini-4-neon".to_owned(),
        "gemini-pro-orchestrator-argon" | "gemini-pro-orchestrator-g1-pro" => {
            "gemini-4-argon".to_owned()
        }
        "gemini-pro-orchestrator" => "gemini-4-carbon".to_owned(),
        _ if base == "gemini-3-flash" => "gemini-3-flash-preview".to_owned(),
        _ => base.to_owned(),
    }
}

fn is_gemini3_flash_agent(model: &str) -> bool {
    matches!(
        model,
        "gemini-3-flash-agent"
            | "gemini-3-flash-agent-a"
            | "gemini-3-flash-agent-b"
            | "gemini-3-flash-a"
            | "gemini-3-flash-b"
    )
}

fn normalize_model_name(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let lower = raw.trim().to_ascii_lowercase();
    let collapsed = match lower.rfind('(') {
        Some(open) if lower.ends_with(')') => format!(
            "{}-{}",
            lower[..open].trim_end(),
            &lower[open + 1..lower.len() - 1]
        ),
        _ => lower,
    };
    let dashed = collapsed.split_whitespace().collect::<Vec<_>>().join("-");
    if let Some(rest) = dashed.strip_prefix("claude-") {
        let parts: Vec<&str> = rest.splitn(3, '-').collect();
        if parts.len() >= 2
            && parts[0].bytes().next().is_some_and(|b| b.is_ascii_digit())
            && matches!(parts[1], "sonnet" | "opus" | "haiku")
        {
            let tail = parts.get(2).map(|t| format!("-{t}")).unwrap_or_default();
            return format!("claude-{}-{}{tail}", parts[1], parts[0]).replace('.', "-");
        }
    }
    dashed
}

fn is_concrete_model(model: &str) -> bool {
    if is_gemini3_flash_agent(model) {
        return false;
    }
    if let Some(rest) = model.strip_prefix("gemini-") {
        return rest.bytes().next().is_some_and(|b| b.is_ascii_digit());
    }
    ["claude-sonnet-", "claude-opus-", "claude-haiku-"]
        .into_iter()
        .any(|p| {
            model
                .strip_prefix(p)
                .is_some_and(|r| r.bytes().next().is_some_and(|b| b.is_ascii_digit()))
        })
        || model.starts_with("gpt-")
}

fn remember_model(models: &mut HashMap<u64, Option<String>>, id: u64, model: Option<&str>) {
    match models.get(&id).cloned() {
        None => {
            models.insert(id, model.map(str::to_owned));
        }
        Some(prev) if prev.as_deref() != model => {
            let ok = matches!((prev.as_deref(), model), (Some(a), Some(b)) if antigravity_rate_model(a) == antigravity_rate_model(b));
            if !ok {
                models.insert(id, None);
            }
        }
        _ => {}
    }
}

struct ParsedUsage {
    model_id: u64,
    tokens: Tokens,
    keys: Vec<String>,
}
struct ParsedMetadata {
    model: String,
    model_id: u64,
    timestamp_ms: Option<i64>,
    usages: Vec<ParsedUsage>,
}

fn parse_usage_fields(bytes: &[u8]) -> Result<ParsedUsage, ()> {
    let f = decode_fields(bytes, &[1, 2, 3, 4, 5, 7, 9, 10, 11, 12])?;
    let tokens = Tokens {
        input: num_at(&f, 2),
        output: num_at(&f, 3).max(num_at(&f, 9).saturating_add(num_at(&f, 10))),
        cache_read: num_at(&f, 5),
        cache_write: num_at(&f, 4),
    };
    let mut keys = Vec::new();
    for key in [11u32, 12, 7] {
        let id = text_at(&f, key)?;
        if !id.is_empty() {
            keys.push(format!("antigravity:{key}:{id}"));
        }
    }
    Ok(ParsedUsage {
        model_id: num_at(&f, 1),
        tokens,
        keys,
    })
}

fn parse_metadata(bytes: &[u8], step: bool) -> Result<ParsedMetadata, ()> {
    let root = decode_fields(bytes, if step { &[1, 8, 9, 24, 28] } else { &[1] })?;
    let data_owned;
    let data = if step {
        &root
    } else {
        data_owned = decode_fields(bytes_at(&root, 1).ok_or(())?, &[3, 4, 9, 17, 19, 21])?;
        &data_owned
    };
    let model_owned;
    let model_fields = if step {
        model_owned = bytes_at(data, 24)
            .map(|b| decode_fields(b, &[1, 8, 12]))
            .transpose()?
            .unwrap_or_default();
        &model_owned
    } else {
        data
    };

    let mut usages = Vec::new();
    let mut primary_model_id = 0u64;
    if let Some(usage_bytes) = bytes_at(data, if step { 9 } else { 4 }) {
        let parsed = parse_usage_fields(usage_bytes)?;
        primary_model_id = parsed.model_id;
        usages.push(parsed);
    }
    for retry in data
        .get(&(if step { 28 } else { 17 }))
        .into_iter()
        .flatten()
    {
        let Field::Bytes(rb) = retry else {
            return Err(());
        };
        if let Some(ub) = bytes_at(&decode_fields(rb, &[2])?, 2) {
            usages.push(parse_usage_fields(ub)?);
        }
    }
    let names = [
        normalize_model_name(&text_at(model_fields, if step { 12 } else { 19 })?),
        normalize_model_name(&text_at(model_fields, if step { 8 } else { 21 })?),
    ];
    let model = names
        .iter()
        .find(|n| is_concrete_model(n))
        .or_else(|| {
            names
                .iter()
                .find(|n| !n.is_empty() && !n.starts_with("model_") && !n.starts_with("model-"))
        })
        .cloned()
        .unwrap_or_default();
    let mut model_id = num_at(model_fields, if step { 1 } else { 3 });
    if model_id == 0 {
        model_id = primary_model_id;
    }
    let ts = |b: Option<&[u8]>| {
        b.and_then(|s| decode_fields(s, &[1, 2]).ok())
            .and_then(|f| proto_timestamp(&f))
    };
    let timestamp_ms = if step {
        ts(bytes_at(data, 8)).or_else(|| ts(bytes_at(data, 1)))
    } else {
        bytes_at(data, 9)
            .and_then(|w| decode_fields(w, &[4]).ok())
            .and_then(|w| ts(bytes_at(&w, 4)))
    };
    Ok(ParsedMetadata {
        model,
        model_id,
        timestamp_ms,
        usages,
    })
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

pub(super) fn antigravity_roots(data_dir: Option<&Path>) -> Vec<PathBuf> {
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

pub(super) fn scan_antigravity(
    data_dir: Option<&Path>,
    cache: &mut ScanCache,
    stop: Option<&tokio_util::sync::CancellationToken>,
    progress: &EngineProgress,
) -> ScanResult {
    let existing: Vec<PathBuf> = antigravity_roots(data_dir)
        .into_iter()
        .filter(|r| r.is_dir())
        .collect();
    if existing.is_empty() {
        progress.reset();
        return ("no_history".to_owned(), 0, 0, FileTotals::new(), None);
    }
    scan_antigravity_dirs(&existing, cache, stop, progress, &mut || {})
}

pub(super) fn scan_antigravity_dirs(
    dirs: &[PathBuf],
    cache: &mut ScanCache,
    stop: Option<&tokio_util::sync::CancellationToken>,
    progress: &EngineProgress,
    on_file: &mut dyn FnMut(),
) -> ScanResult {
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
    (
        "scanned".to_owned(),
        scanned,
        skipped,
        resolve_candidates(pending),
        shown,
    )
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
