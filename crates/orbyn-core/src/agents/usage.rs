//! Usage from each engine's own local session history. Only timestamps, models
//! and token counts leave a file, and only history files are opened: no credential
//! file is ever read. Files are large, so they are streamed and unchanged ones
//! are served from memory. Claude and Codex write one log per conversation; Muse
//! writes a `session.jsonl` per session, including its subagents.

mod agents;
mod antigravity;
pub mod billing;
mod compaction;
pub(crate) mod fingerprint;
mod limits;
#[cfg(test)]
#[path = "usage/limits_tests.rs"]
pub(crate) mod limits_tests;
#[cfg(test)]
#[path = "usage/limits_unified_tests.rs"]
mod limits_unified_tests;
mod opencode_usage;
mod pricing;
mod profile;
pub mod provider_usage;
mod report;
pub mod requests;
mod scan;
mod scanners;
mod sessions;
mod summarize;

#[cfg(test)]
#[path = "usage/center_scan_tests.rs"]
mod center_scan_tests;
#[cfg(test)]
#[path = "usage/report_tests.rs"]
mod report_tests;
#[cfg(test)]
#[path = "usage/scanner_tests.rs"]
mod scanner_tests;
#[cfg(test)]
#[path = "usage/summarize_window_tests.rs"]
mod summarize_window_tests;

pub(crate) use compaction::record_compaction_usage;
pub(crate) use profile::{history_root, pi_history_root};
pub use scanners::{scan_claude, scan_codex, scan_muse, scan_pi};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::{Stream, stream};
use orbyn_contracts::{EngineScanProgress, UsageScanProgress};
#[cfg(test)]
use serde_json::Value;

use scan::{EngineProgress, SCANNED, ScanCache, ScanFlight, Scans, scan_engine};

use crate::error::{CoreError, Result};
use crate::util::{new_id, write_private};

/// Engines whose local session history is the authoritative local usage source: a live request
/// row for the same default account is attribution evidence while the history scan covers that
/// day, so the report counts the call once.
pub(crate) fn is_history_engine(family: &str) -> bool {
    SCANNED.iter().any(|(name, _)| *name == family)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    fn add(&mut self, other: Tokens) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
    }

    fn total(self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

/// `(day, model, tier) -> tokens` for one file.
type FileTotals = BTreeMap<(String, String, String), Tokens>;
/// Provider-reported spend in one `(day, model, tier)` bucket: the tokens covered by
/// `usage.cost.total` and the summed USD cost, kept separate from uncosted tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct ReportedBucket {
    pub(super) tokens: Tokens,
    pub(super) cost: f64,
}
/// `(day, model, tier) -> provider-reported tokens + USD cost` for entries with `usage.cost.total`.
type FileCosts = BTreeMap<(String, String, String), ReportedBucket>;

pub const STANDARD_TIER: &str = "standard";

/// The engine whose spend is billed to its account instead of written to a local history.
pub(crate) const CURSOR: &str = "cursor";

/// First-class provider IDs in canonical display order. Custom ACP engines sort alphabetically after these.
pub const FIRST_CLASS_PROVIDERS: [&str; 12] = [
    "claude",
    "codex",
    "muse",
    "pi",
    "opencode",
    "cursor",
    "kiro",
    "fx",
    "acp",
    "antigravity",
    "grok",
    "gemini",
];

/// The tiers history names. Anything else is counted as `other`, never dropped.
fn tier_of(name: Option<&str>) -> String {
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        None => STANDARD_TIER.to_owned(),
        Some(name @ ("standard" | "fast" | "priority" | "batch" | "flex")) => name.to_owned(),
        Some("default" | "auto") => STANDARD_TIER.to_owned(),
        Some(_) => "other".to_owned(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Engine {
    Claude,
    Codex,
    Muse,
    Pi,
    Opencode,
    Antigravity,
}

pub struct UsageCenter {
    host_id: String,
    data_dir: PathBuf,
    cache: Arc<Mutex<ScanCache>>,
    /// The scan in flight, if any. A read that finds one waits for it instead of starting a
    /// second; this lock is never held while scanning, so the progress read can take it.
    inflight: Arc<Mutex<Option<ScanFlight>>>,
    progress: Arc<[EngineProgress; 6]>,
    /// Bumped whenever any progress counter changes or a scan starts or ends.
    progress_changes: Arc<tokio::sync::watch::Sender<u64>>,
    #[cfg(test)]
    scans_started: std::sync::atomic::AtomicU32,
    #[cfg(test)]
    skip_local_files: std::sync::atomic::AtomicBool,
    /// Runs inside a scan, after it holds the cache, so a test can park it there.
    #[cfg(test)]
    scan_hold: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Signalled when a read finds a scan in flight and joins it, so a test knows it has.
    #[cfg(test)]
    joined: tokio::sync::Notify,
    limits: limits::LimitsReads,
    /// Replaces Cursor's own endpoint for a test with a fake server; `None` everywhere else.
    cursor_endpoint: Option<String>,
}

impl UsageCenter {
    /// Keeps a stable id for this machine in app data.
    pub fn new(data_dir: &Path) -> Result<Self> {
        let path = data_dir.join("host-id");
        let host_id = match std::fs::read_to_string(&path) {
            Ok(text) if !text.trim().is_empty() => text.trim().to_owned(),
            _ => {
                let id = new_id();
                write_private(&path, id.as_bytes())?;
                id
            }
        };
        let progress_changes = Arc::new(tokio::sync::watch::channel(0u64).0);
        let progress: Arc<[EngineProgress; 6]> = Arc::new(std::array::from_fn(|_| {
            EngineProgress::notifying(progress_changes.clone())
        }));
        Ok(Self {
            host_id,
            data_dir: data_dir.to_path_buf(),
            cache: Arc::default(),
            inflight: Arc::default(),
            progress,
            progress_changes,
            #[cfg(test)]
            scans_started: AtomicU32::new(0),
            #[cfg(test)]
            skip_local_files: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            scan_hold: None,
            #[cfg(test)]
            joined: tokio::sync::Notify::new(),
            limits: limits::LimitsReads::default(),
            cursor_endpoint: None,
        })
    }

    /// The Cursor endpoint a test points at a fake server.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_cursor_endpoint(mut self, base: &str) -> Self {
        self.cursor_endpoint = Some(base.to_owned());
        self
    }

    #[cfg(test)]
    fn with_scan_hold(mut self, hold: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.scan_hold = Some(hold);
        self
    }

    #[cfg(test)]
    fn scans_started(&self) -> u32 {
        self.scans_started.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn set_skip_local_files(&self, skip: bool) {
        self.skip_local_files.store(skip, Ordering::Relaxed);
    }

    /// How far the scan has got. It reads atomics and the in-flight marker only, never the
    /// scan cache, so it answers while a scan holds the cache for gigabytes of history.
    pub fn scan_progress(&self) -> UsageScanProgress {
        // The marker stays held while the counters are read: a new scan installs its marker and clears
        // the counters under this same lock, and a finished one clears its marker only after its
        // counters are final, so `running` and the counts always describe the same scan.
        let flight = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        UsageScanProgress {
            running: flight.is_some(),
            engines: SCANNED
                .iter()
                .zip(self.progress.iter())
                .map(|((name, _), progress)| {
                    let (done, total) = progress.snapshot();
                    EngineScanProgress {
                        engine: (*name).to_owned(),
                        files_done: done,
                        files_total: total,
                    }
                })
                .collect(),
        }
    }

    /// The scan progress now, then a fresh value whenever it changes. Equal answers are skipped, so a
    /// stream frame is one a viewer can act on, and a scan start or end is always announced.
    pub fn scan_progress_stream(self: &Arc<Self>) -> impl Stream<Item = UsageScanProgress> + use<> {
        stream::unfold(
            (
                Arc::clone(self),
                self.progress_changes.subscribe(),
                None::<UsageScanProgress>,
            ),
            |(center, mut changes, last)| async move {
                loop {
                    let next = center.scan_progress();
                    if last.as_ref() != Some(&next) {
                        return Some((next.clone(), (center, changes, Some(next))));
                    }
                    if changes.changed().await.is_err() {
                        return None;
                    }
                }
            },
        )
    }

    /// The scan a read waits for: the one already running, or a new one. A scan runs on its own
    /// task, so a read that gives up does not stop the others waiting on it.
    async fn scans(&self) -> Result<Scans> {
        #[cfg(test)]
        if self.skip_local_files.load(Ordering::Relaxed) {
            return Ok(Arc::new(
                SCANNED
                    .iter()
                    .map(|(name, _)| (*name, scan::ScanOutcome::no_history()))
                    .collect(),
            ));
        }
        let mut flight = {
            let mut slot = self
                .inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(flight) = slot.as_ref() {
                #[cfg(test)]
                self.joined.notify_one();
                flight.clone()
            } else {
                let (sender, flight) = tokio::sync::watch::channel(None);
                *slot = Some(flight.clone());
                // Every engine starts the new scan from nothing, so one the scan has not listed yet does not show the last scan's
                // finished count while an earlier engine is still being read.
                for progress in self.progress.iter() {
                    progress.reset();
                }
                #[cfg(test)]
                self.scans_started.fetch_add(1, Ordering::Relaxed);
                let cache = self.cache.clone();
                let data_dir = self.data_dir.clone();
                let progress = self.progress.clone();
                let inflight = self.inflight.clone();
                let progress_changes = self.progress_changes.clone();
                #[cfg(test)]
                let hold = self.scan_hold.clone();
                tokio::spawn(async move {
                    let scanned = tokio::task::spawn_blocking(move || {
                        let mut cache = cache
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        #[cfg(test)]
                        if let Some(hold) = hold {
                            hold();
                        }
                        Arc::new(
                            SCANNED
                                .iter()
                                .zip(progress.iter())
                                .map(|((name, engine), progress)| {
                                    (
                                        *name,
                                        scan_engine(
                                            *engine,
                                            Some(&data_dir),
                                            &mut cache,
                                            None,
                                            progress,
                                        ),
                                    )
                                })
                                .collect::<Vec<_>>(),
                        )
                    })
                    .await
                    .map_err(|error| error.to_string());
                    // Cleared before the answer goes out, so a read that comes after it starts
                    // a new scan and one that was waiting still gets this one.
                    *inflight
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                    progress_changes.send_modify(|version| *version = version.wrapping_add(1));
                    let _ = sender.send(Some(scanned));
                });
                flight
            }
        };
        let answer = flight
            .wait_for(Option::is_some)
            .await
            .map_err(|_| CoreError::Internal("the usage scan ended without an answer".into()))?
            .clone();
        answer
            .unwrap_or_else(|| Err("no answer".to_owned()))
            .map_err(CoreError::Internal)
    }

    pub(crate) fn cursor_endpoint(&self) -> Option<&str> {
        self.cursor_endpoint.as_deref()
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    /// Reads history into memory ahead of the first request, which otherwise waits
    /// for gigabytes of files. It works on a copy of what is known and merges the
    /// result in at the end, so a request never waits on the cache lock for the scan.
    /// `stop` ends it between files when the service quits; what it read is kept.
    pub async fn warm(&self, stop: tokio_util::sync::CancellationToken) {
        let cache = self.cache.clone();
        let data_dir = self.data_dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let mut local = cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            // A warm-up is not a read anyone waits on, so it keeps its own count.
            let progress = EngineProgress::default();
            for (_, engine) in SCANNED {
                scan_engine(engine, Some(&data_dir), &mut local, Some(&stop), &progress);
            }
            let mut shared = cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (path, entry) in local.files {
                shared.files.entry(path).or_insert(entry);
            }
            for (path, entry) in local.antigravity {
                shared.antigravity.entry(path).or_insert(entry);
            }
        })
        .await;
    }

    /// Forgets every scan and limit, so the next read goes back to the sources. While a scan
    /// holds the cache it is already reading them, and a read that comes now joins it, so the
    /// scans are left alone rather than waited for.
    pub fn forget(&self) {
        match self.cache.try_lock() {
            Ok(mut cache) => *cache = ScanCache::default(),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                *poisoned.into_inner() = ScanCache::default();
            }
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        self.limits.forget();
    }

    pub fn set_notify(&self, notify: &crate::util::swr::Notify) {
        self.limits.set_notify(notify.clone());
    }
}

/// A Harness turn can bill repeated prompts over several model requests.
/// Only its final step measures occupancy. Legacy Harness totals are not a substitute.
pub(crate) fn context_tokens(usage: &orbyn_contracts::ThreadUsage) -> Option<u64> {
    context_reading(&usage.raw, usage.total_tokens)
}

pub(crate) fn context_reading(raw: &serde_json::Value, total: Option<u64>) -> Option<u64> {
    if raw["schema"] == "orbyn-harness-usage-v1" {
        raw["context_used_tokens"].as_u64()
    } else {
        total
    }
}
