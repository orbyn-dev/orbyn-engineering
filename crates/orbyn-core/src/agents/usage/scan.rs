use std::collections::{HashMap, HashSet};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use super::antigravity::{CachedAntigravityDb, scan_antigravity};
use super::opencode_usage;
use super::profile::{display_path, history_home, history_root};
use super::scanners::{Inference, scan_claude, scan_codex, scan_muse, scan_pi_with_stem};
use super::{Engine, FileTotals, STANDARD_TIER};

pub(super) fn jsonl_files(root: &Path, name: Option<&str>, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // History is plain folders; a symlink could lead anywhere.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            jsonl_files(&path, name, found);
        } else if kind.is_file()
            && path.extension().is_some_and(|ext| ext == "jsonl")
            && name.is_none_or(|name| path.file_name().is_some_and(|file| file == name))
        {
            found.push(path);
        }
    }
}

/// What a file held when last read, keyed by its size, modified time, and optional SQLite WAL state.
#[derive(Clone)]
pub(super) struct Cached {
    size: u64,
    modified: Option<SystemTime>,
    wal_size: Option<u64>,
    wal_modified: Option<SystemTime>,
    scan: Scan,
}

/// One file's scan. Muse keeps a row per inference, because the same inference can
/// appear in another session's log and must still count once over the history.
#[derive(Clone)]
pub(super) enum Scan {
    Totals(FileTotals),
    Inferences(Vec<Inference>),
}

impl Scan {
    /// Adds this file to the history being combined. `counted` holds the Muse
    /// inference ids already seen in other files.
    pub(super) fn add(self, combined: &mut FileTotals, counted: &mut HashSet<String>) {
        match self {
            Scan::Totals(totals) => {
                for (key, tokens) in totals {
                    combined.entry(key).or_default().add(tokens);
                }
            }
            Scan::Inferences(rows) => {
                for (inference, day, model, tokens) in rows {
                    if counted.insert(inference) {
                        combined
                            .entry((day, model, STANDARD_TIER.to_owned()))
                            .or_default()
                            .add(tokens);
                    }
                }
            }
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct ScanCache {
    pub(super) files: HashMap<PathBuf, Cached>,
    pub(super) antigravity: HashMap<PathBuf, CachedAntigravityDb>,
}

/// How far one engine's scan has got, readable while it runs. `total` is 0 until the engine's
/// files are listed, so a reader can tell "not counted yet" from "counted, none left".
///
/// Both counts live in one atomic (`done` in the high half, `total` in the low half), so a read
/// always sees a pair one scan wrote, never `done` from the last scan beside the `total` a new
/// scan has just cleared.
#[derive(Default)]
pub(super) struct EngineProgress {
    counts: AtomicU64,
}

impl EngineProgress {
    const DONE_UNIT: u64 = 1 << 32;

    pub(super) fn reset(&self) {
        self.counts.store(0, Ordering::Relaxed);
    }

    /// Records the listed file count. Only the scan that owns this engine calls it, right after
    /// `reset`, so `done` is still zero.
    pub(super) fn set_total(&self, total: u32) {
        self.counts.store(u64::from(total), Ordering::Relaxed);
    }

    /// Counts one more file as ended. The low half never carries into the high one.
    pub(super) fn file_done(&self) {
        self.counts.fetch_add(Self::DONE_UNIT, Ordering::Relaxed);
    }

    pub(super) fn snapshot(&self) -> (u32, u32) {
        let counts = self.counts.load(Ordering::Relaxed);
        // The halves are the point of the split, so the truncation is exact.
        ((counts >> 32) as u32, counts as u32)
    }
}

pub(super) fn scan_engine(
    engine: Engine,
    data_dir: Option<&Path>,
    cache: &mut ScanCache,
    stop: Option<&tokio_util::sync::CancellationToken>,
    progress: &EngineProgress,
) -> ScanResult {
    if engine == Engine::Antigravity {
        return scan_antigravity(data_dir, cache, stop, progress);
    }
    if engine == Engine::Opencode {
        return scan_opencode(cache, stop, progress);
    }
    let Some(root) = history_root(engine).filter(|root| root.is_dir()) else {
        progress.reset();
        return ("no_history".to_owned(), 0, 0, FileTotals::new(), None);
    };
    scan_root(engine, &root, cache, stop, progress, &mut || {})
}

fn scan_opencode(
    cache: &mut ScanCache,
    stop: Option<&tokio_util::sync::CancellationToken>,
    progress: &EngineProgress,
) -> ScanResult {
    progress.reset();
    let dirs = opencode_usage::discover_data_dirs();
    let existing_dirs: Vec<PathBuf> = dirs.into_iter().filter(|dir| dir.is_dir()).collect();
    if existing_dirs.is_empty() {
        return ("no_history".to_owned(), 0, 0, FileTotals::new(), None);
    }
    let dbs = opencode_usage::find_db_files(&existing_dirs);
    let shown = opencode_usage::display_dirs(&existing_dirs);
    if dbs.is_empty() {
        return ("no_history".to_owned(), 0, 0, FileTotals::new(), shown);
    }
    progress.set_total(u32::try_from(dbs.len()).unwrap_or(u32::MAX));
    let (mut scanned, mut skipped) = (0, 0);
    let mut combined = FileTotals::new();
    let mut counted = HashSet::new();
    for db_path in dbs {
        if stop.is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
            break;
        }
        match read_opencode_db(&db_path, cache) {
            Some(scan) => {
                scanned += 1;
                scan.add(&mut combined, &mut counted);
            }
            None => skipped += 1,
        }
        progress.file_done();
    }
    ("scanned".to_owned(), scanned, skipped, combined, shown)
}

fn read_opencode_db(path: &Path, cache: &mut ScanCache) -> Option<Scan> {
    let stamp = opencode_usage::db_stamp(path)?;
    let cached = cache
        .files
        .get(path)
        .filter(|entry| {
            entry.size == stamp.size
                && entry.modified == stamp.modified
                && entry.wal_size == stamp.wal_size
                && entry.wal_modified == stamp.wal_modified
        })
        .map(|entry| entry.scan.clone());
    if cached.is_some() {
        return cached;
    }
    let rows = opencode_usage::scan_db(path)?;
    let scan = Scan::Inferences(rows);
    cache.files.insert(
        path.to_path_buf(),
        Cached {
            size: stamp.size,
            modified: stamp.modified,
            wal_size: stamp.wal_size,
            wal_modified: stamp.wal_modified,
            scan: scan.clone(),
        },
    );
    Some(scan)
}

/// One file's scan, from memory when its size and modified time are unchanged. `None` is a file
/// that could not be read.
fn read_file(engine: Engine, path: &Path, cache: &mut ScanCache) -> Option<Scan> {
    let meta = std::fs::metadata(path).ok()?;
    let (size, modified) = (meta.len(), meta.modified().ok());
    let cached = cache
        .files
        .get(path)
        .filter(|entry| entry.size == size && entry.modified == modified)
        .map(|entry| entry.scan.clone());
    if cached.is_some() {
        return cached;
    }
    let reader = BufReader::new(std::fs::File::open(path).ok()?);
    let scan = match engine {
        Engine::Claude => Scan::Totals(scan_claude(reader)),
        Engine::Codex => Scan::Totals(scan_codex(reader)),
        Engine::Muse => Scan::Inferences(scan_muse(reader)),
        Engine::Pi => {
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("pi");
            Scan::Inferences(scan_pi_with_stem(reader, stem))
        }
        Engine::Antigravity => unreachable!("Antigravity uses SQLite scan_antigravity"),
        Engine::Opencode => return None,
    };
    cache.files.insert(
        path.to_path_buf(),
        Cached {
            size,
            modified,
            wal_size: None,
            wal_modified: None,
            scan: scan.clone(),
        },
    );
    Some(scan)
}

/// Scans one history folder. `on_file` runs after each file is counted, which a test uses to
/// look at the progress between files.
pub(super) fn scan_root(
    engine: Engine,
    root: &Path,
    cache: &mut ScanCache,
    stop: Option<&tokio_util::sync::CancellationToken>,
    progress: &EngineProgress,
    on_file: &mut dyn FnMut(),
) -> ScanResult {
    progress.reset();
    let shown = display_path(root, history_home().as_deref());
    let mut files = Vec::new();
    // Muse names every session log `session.jsonl`, and its folders hold other
    // `.jsonl` files that are not inference history.
    jsonl_files(
        root,
        (engine == Engine::Muse).then_some("session.jsonl"),
        &mut files,
    );
    progress.set_total(u32::try_from(files.len()).unwrap_or(u32::MAX));
    let (mut scanned, mut skipped) = (0, 0);
    let mut combined = FileTotals::new();
    let mut counted = HashSet::new();
    for path in files {
        // A warm-up ends between files when the service is quitting.
        if stop.is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
            break;
        }
        match read_file(engine, &path, cache) {
            Some(scan) => {
                scanned += 1;
                scan.add(&mut combined, &mut counted);
            }
            None => skipped += 1,
        }
        progress.file_done();
        on_file();
    }
    (
        "scanned".to_owned(),
        scanned,
        skipped,
        combined,
        Some(shown),
    )
}

/// One engine's read: status, files read, files skipped, tokens, and the folder it came from.
pub(super) type ScanResult = (String, u32, u32, FileTotals, Option<String>);

/// The engines a scan reads, in the order a report lists them.
pub(super) const SCANNED: [(&str, Engine); 6] = [
    ("claude", Engine::Claude),
    ("codex", Engine::Codex),
    ("muse", Engine::Muse),
    ("pi", Engine::Pi),
    ("opencode", Engine::Opencode),
    ("antigravity", Engine::Antigravity),
];

/// What one scan read, shared by every read that joined it.
pub(super) type Scans = Arc<Vec<(&'static str, ScanResult)>>;
pub(super) type ScanFlight =
    tokio::sync::watch::Receiver<Option<std::result::Result<Scans, String>>>;
