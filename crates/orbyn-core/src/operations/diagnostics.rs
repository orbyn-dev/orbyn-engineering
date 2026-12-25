//! What the service can say about itself: the processes it started, how much memory
//! they hold over time, and the recent warnings. All of it stays in memory and goes
//! when the service stops.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use orbyn_contracts::{
    HostResources, ProcessResourceHistory, ProcessResourceSample, ProcessResourceSeries,
    RecentRequests, ResourceSample, ServiceEvent, ServiceProcess, TraceDiagnostics,
    TraceSpanSummary,
};
#[cfg(unix)]
use sysinfo::Signal;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::error::{CoreError, Result};
use crate::util::now;

const HISTORY_SAMPLES: usize = 60;
const SAMPLE_EVERY: Duration = Duration::from_secs(60);
const EVENTS_KEPT: usize = 50;

static HISTORY: Mutex<VecDeque<ResourceSample>> = Mutex::new(VecDeque::new());
static PROCESS_HISTORY: Mutex<BTreeMap<u32, ProcessResourceSeries>> = Mutex::new(BTreeMap::new());
static EVENTS: Mutex<VecDeque<ServiceEvent>> = Mutex::new(VecDeque::new());
static PAUSED: Mutex<BTreeMap<(u32, u64), Instant>> = Mutex::new(BTreeMap::new());

impl crate::app::Core {
    /// Local environment display name; no remote lookup or persistent identity.
    pub fn environment_label(&self) -> String {
        System::host_name()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Orbyn environment".to_owned())
    }
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `root` and every process below it, from `(pid, parent)` rows in any order.
fn descendants(rows: &[(u32, Option<u32>)], root: u32) -> HashSet<u32> {
    let mut found = HashSet::from([root]);
    loop {
        let before = found.len();
        for (pid, parent) in rows {
            if parent.is_some_and(|parent| found.contains(&parent)) {
                found.insert(*pid);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

fn snapshot() -> System {
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_memory()
            .with_cmd(UpdateKind::Never),
    );
    system
}

/// Pause records, keyed by process identity. This one lock orders every pause, resume and
/// process listing: take it first, then the process snapshot.
type PausedMap = BTreeMap<(u32, u64), Instant>;

fn tree(system: &System, paused: &mut PausedMap) -> Vec<ServiceProcess> {
    let root = std::process::id();
    let rows: Vec<_> = system
        .processes()
        .iter()
        .map(|(pid, process)| (pid.as_u32(), process.parent().map(Pid::as_u32)))
        .collect();
    let family = descendants(&rows, root);
    let mut processes: Vec<_> = system
        .processes()
        .iter()
        .filter(|(pid, _)| family.contains(&pid.as_u32()))
        .map(|(pid, process)| ServiceProcess {
            pid: pid.as_u32(),
            parent: process.parent().map(Pid::as_u32),
            name: process.name().to_string_lossy().into_owned(),
            memory_bytes: process.memory(),
            running_seconds: process.run_time(),
            started: process.start_time(),
            paused_seconds: None,
        })
        .collect();
    processes.sort_by_key(|process| process.pid);
    // A pause is kept only while the same process, with the same start time, is still here.
    paused.retain(|(pid, started), _| {
        processes
            .iter()
            .any(|process| process.pid == *pid && process.started == *started)
    });
    for process in &mut processes {
        process.paused_seconds = paused
            .get(&(process.pid, process.started))
            .map(|at| at.elapsed().as_secs());
    }
    processes
}

/// This service and everything it started.
pub fn service_processes() -> Vec<ServiceProcess> {
    let mut paused = lock(&PAUSED);
    tree(&snapshot(), &mut paused)
}

/// Stops one process this service started. The service itself is not on offer.
pub fn stop_process(pid: u32) -> Result<()> {
    if pid == std::process::id() {
        return Err(CoreError::Invalid("The service can't stop itself.".into()));
    }
    let mut paused = lock(&PAUSED);
    let system = snapshot();
    if !tree(&system, &mut paused)
        .iter()
        .any(|process| process.pid == pid)
    {
        return Err(CoreError::NotFound("process".into()));
    }
    let process = system
        .process(Pid::from_u32(pid))
        .ok_or_else(|| CoreError::NotFound("process".into()))?;
    if process.kill() {
        Ok(())
    } else {
        Err(CoreError::Internal("The process did not stop.".into()))
    }
}

#[cfg(windows)]
pub fn pause_process(_pid: u32, _started: u64) -> Result<()> {
    Err(CoreError::Invalid(
        "Pausing a process isn’t supported on Windows.".into(),
    ))
}

#[cfg(unix)]
pub fn pause_process(pid: u32, started: u64) -> Result<()> {
    if pid == std::process::id() {
        return Err(CoreError::Invalid("The service can't pause itself.".into()));
    }
    let mut paused = lock(&PAUSED);
    signal_process(
        pid,
        started,
        Signal::Stop,
        "The process did not pause.",
        &mut paused,
    )?;
    paused.insert((pid, started), Instant::now());
    Ok(())
}

#[cfg(windows)]
pub fn resume_process(_pid: u32, _started: u64) -> Result<()> {
    Err(CoreError::Invalid(
        "Resuming a process isn’t supported on Windows.".into(),
    ))
}

#[cfg(unix)]
pub fn resume_process(pid: u32, started: u64) -> Result<()> {
    if pid == std::process::id() {
        return Err(CoreError::Invalid(
            "The service can't resume itself.".into(),
        ));
    }
    let mut paused = lock(&PAUSED);
    signal_process(
        pid,
        started,
        Signal::Continue,
        "The process did not resume.",
        &mut paused,
    )?;
    paused.remove(&(pid, started));
    Ok(())
}

#[cfg(unix)]
fn signal_process(
    pid: u32,
    started: u64,
    signal: Signal,
    refusal: &str,
    paused: &mut PausedMap,
) -> Result<()> {
    let system = snapshot();
    let process = tree(&system, paused)
        .into_iter()
        .find(|process| process.pid == pid)
        .ok_or_else(|| CoreError::NotFound("process".into()))?;
    if process.started != started {
        return Err(CoreError::Stale(
            "That isn’t the same process any more.".into(),
        ));
    }
    let process = system
        .process(Pid::from_u32(pid))
        .ok_or_else(|| CoreError::NotFound("process".into()))?;
    match process.kill_with(signal) {
        Some(true) => Ok(()),
        _ => Err(CoreError::Internal(refusal.to_owned())),
    }
}

fn keep<T>(ring: &mut VecDeque<T>, entry: T, limit: usize) {
    if ring.len() == limit {
        ring.pop_front();
    }
    ring.push_back(entry);
}

pub(crate) fn sample() {
    let processes = service_processes();
    let entry = ResourceSample {
        at: now(),
        memory_bytes: processes.iter().map(|process| process.memory_bytes).sum(),
        processes: processes.len(),
    };
    keep(&mut lock(&HISTORY), entry, HISTORY_SAMPLES);
    record_processes(&processes);
}

/// Adds one sample per live process and forgets the ones that ended.
fn record_processes(processes: &[ServiceProcess]) {
    let at = now();
    let mut series = lock(&PROCESS_HISTORY);
    series.retain(|pid, _| processes.iter().any(|process| process.pid == *pid));
    for process in processes {
        let entry = series
            .entry(process.pid)
            .or_insert_with(|| ProcessResourceSeries {
                pid: process.pid,
                name: process.name.clone(),
                samples: Vec::new(),
            });
        // A reused pid is a new process.
        if entry.name != process.name {
            entry.name.clone_from(&process.name);
            entry.samples.clear();
        }
        if entry.samples.len() == HISTORY_SAMPLES {
            entry.samples.remove(0);
        }
        entry.samples.push(ProcessResourceSample {
            at: at.clone(),
            memory_bytes: process.memory_bytes,
        });
    }
}

/// Per-process memory for this service's own tree, oldest sample first.
pub fn process_history() -> ProcessResourceHistory {
    ProcessResourceHistory {
        processes: lock(&PROCESS_HISTORY).values().cloned().collect(),
    }
}

/// This machine's memory, swap, cores, load and uptime, read now.
pub fn host_resources() -> HostResources {
    let mut system = System::new();
    system.refresh_memory();
    system.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
    #[cfg(windows)]
    let load: Option<sysinfo::LoadAvg> = None;
    #[cfg(not(windows))]
    let load = Some(System::load_average());
    HostResources {
        total_memory_bytes: system.total_memory(),
        used_memory_bytes: system.used_memory(),
        available_memory_bytes: system.available_memory(),
        total_swap_bytes: system.total_swap(),
        used_swap_bytes: system.used_swap(),
        cpu_count: system.cpus().len(),
        load_one: load.as_ref().map(|load| load.one),
        load_five: load.as_ref().map(|load| load.five),
        load_fifteen: load.as_ref().map(|load| load.fifteen),
        uptime_seconds: System::uptime(),
    }
}

impl crate::app::Core {
    /// Summarises the local operation timings already on disk; `since` bounds the window.
    pub fn trace_diagnostics(&self, since: Option<Duration>) -> Result<TraceDiagnostics> {
        let report = super::local_trace::summarize(&self.config.data_dir, since)
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        Ok(TraceDiagnostics {
            span_count: report.span_count,
            skipped_lines: report.skipped_lines,
            first_end_ms: report.first_end_ms,
            last_end_ms: report.last_end_ms,
            spans: report
                .spans
                .into_iter()
                .map(|span| TraceSpanSummary {
                    name: span.name,
                    count: span.count,
                    per_minute: span.per_minute,
                    p50_ms: span.p50_ms,
                    p90_ms: span.p90_ms,
                    max_ms: span.max_ms,
                    interrupted: span.interrupted,
                    failed: span.failed,
                })
                .collect(),
        })
    }

    /// The newest local operation timings already on disk, newest first.
    pub fn recent_requests(&self, limit: usize) -> Result<RecentRequests> {
        let requests = super::local_trace::recent(&self.config.data_dir, limit)
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        Ok(RecentRequests { requests })
    }
}

async fn run_sample_once(work: impl FnOnce() + Send + 'static) {
    let _ = tokio::task::spawn_blocking(work).await;
}

/// Takes a sample now and one a minute after that, for the life of the runtime.
pub fn start_sampling() {
    tokio::spawn(async {
        let mut tick = tokio::time::interval(SAMPLE_EVERY);
        loop {
            tick.tick().await;
            run_sample_once(sample).await;
        }
    });
}

pub fn resource_history() -> Vec<ResourceSample> {
    lock(&HISTORY).iter().cloned().collect()
}

/// Keeps a warning or error for the Maintenance page.
pub fn note_event(level: &str, target: &str, message: String) {
    let at = now();
    crate::operations::telemetry_export::offer_log(&at, level, target, &message);
    let entry = ServiceEvent {
        at,
        level: level.to_owned(),
        target: target.to_owned(),
        message,
    };
    keep(&mut lock(&EVENTS), entry, EVENTS_KEPT);
}

pub fn recent_events() -> Vec<ServiceEvent> {
    lock(&EVENTS).iter().rev().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_is_found_in_any_order_and_strangers_stay_out() {
        let rows = [
            (30, Some(20)),
            (20, Some(10)),
            (10, Some(1)),
            (40, Some(1)),
            (50, None),
        ];
        assert_eq!(descendants(&rows, 10), HashSet::from([10, 20, 30]));
    }

    #[test]
    fn the_service_is_listed_and_cannot_stop_itself() {
        let own = std::process::id();
        assert!(service_processes().iter().any(|process| process.pid == own));
        assert!(matches!(stop_process(own), Err(CoreError::Invalid(_))));
    }

    #[test]
    fn a_stranger_cannot_be_stopped() {
        // The test runner's parent is not below this process.
        let parent = snapshot()
            .process(Pid::from_u32(std::process::id()))
            .and_then(|process| process.parent())
            .map(Pid::as_u32)
            .expect("a parent");
        assert!(matches!(stop_process(parent), Err(CoreError::NotFound(_))));
    }

    #[cfg(windows)]
    #[test]
    fn windows_refuses_pausing_and_resuming() {
        assert_eq!(
            pause_process(1, 0).unwrap_err().to_string(),
            "Pausing a process isn’t supported on Windows."
        );
        assert_eq!(
            resume_process(1, 0).unwrap_err().to_string(),
            "Resuming a process isn’t supported on Windows."
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_service_cannot_pause_or_resume_itself() {
        let own = std::process::id();
        assert!(matches!(pause_process(own, 0), Err(CoreError::Invalid(_))));
        assert!(matches!(resume_process(own, 0), Err(CoreError::Invalid(_))));
    }

    #[cfg(unix)]
    #[test]
    fn a_stranger_cannot_be_paused_or_resumed() {
        // The test runner's parent is not below this process.
        let parent = snapshot()
            .process(Pid::from_u32(std::process::id()))
            .and_then(|process| process.parent())
            .map(Pid::as_u32)
            .expect("a parent");
        assert!(matches!(
            pause_process(parent, 0),
            Err(CoreError::NotFound(_))
        ));
        assert!(matches!(
            resume_process(parent, 0),
            Err(CoreError::NotFound(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_child_pauses_and_resumes_only_with_its_own_start_time() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let started = wait_for_process(pid);

        let wrong = started.saturating_add(1);
        match pause_process(pid, wrong) {
            Err(CoreError::Stale(message)) => {
                assert_eq!(message, "That isn’t the same process any more.");
            }
            other => panic!("expected the identity error, got {other:?}"),
        }
        assert!(
            !is_stopped(pid),
            "a wrong start time must not signal the process"
        );

        pause_process(pid, started).unwrap();
        let listed = service_processes()
            .into_iter()
            .find(|process| process.pid == pid)
            .expect("the child is in the service tree");
        assert!(listed.paused_seconds.is_some());
        wait_for_status(pid, true);

        resume_process(pid, started).unwrap();
        let listed = service_processes()
            .into_iter()
            .find(|process| process.pid == pid)
            .expect("the child is still in the service tree");
        assert_eq!(listed.paused_seconds, None);
        wait_for_status(pid, false);

        let _ = child.kill();
        let _ = child.wait();
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_pause_and_resume_keep_the_record_consistent() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let started = wait_for_process(pid);
        let paused_for = |pid: u32| {
            service_processes()
                .into_iter()
                .find(|process| process.pid == pid)
                .expect("the child is in the service tree")
                .paused_seconds
        };

        pause_process(pid, started).unwrap();
        let worker = std::thread::spawn(move || {
            for _ in 0..10 {
                pause_process(pid, started).unwrap();
                resume_process(pid, started).unwrap();
            }
        });
        for _ in 0..20 {
            let _ = paused_for(pid);
        }
        worker.join().expect("pause and resume thread");

        // The last operation was a resume.
        assert_eq!(paused_for(pid), None);
        pause_process(pid, started).unwrap();
        assert!(paused_for(pid).is_some());

        resume_process(pid, started).unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }

    #[cfg(unix)]
    fn wait_for_process(pid: u32) -> u64 {
        for _ in 0..100 {
            if let Some(process) = snapshot().process(Pid::from_u32(pid)) {
                return process.start_time();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("process {pid} did not appear");
    }

    #[cfg(unix)]
    fn is_stopped(pid: u32) -> bool {
        snapshot()
            .process(Pid::from_u32(pid))
            .is_some_and(|process| process.status() == sysinfo::ProcessStatus::Stop)
    }

    #[cfg(unix)]
    fn wait_for_status(pid: u32, stopped: bool) {
        for _ in 0..100 {
            if is_stopped(pid) == stopped {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("process {pid} did not reach stopped={stopped}");
    }

    #[test]
    fn a_ring_drops_its_oldest() {
        let mut ring = VecDeque::new();
        for entry in 0..4 {
            keep(&mut ring, entry, 3);
        }
        assert_eq!(ring, [1, 2, 3]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn run_sample_once_offloads_off_tokio_worker_thread() {
        let worker_thread = std::thread::current().id();
        let (tx, rx) = tokio::sync::oneshot::channel();
        run_sample_once(move || {
            let _ = tx.send(std::thread::current().id());
        })
        .await;
        let sample_thread = rx.await.unwrap();
        assert_ne!(
            sample_thread, worker_thread,
            "sampling must execute on Tokio's blocking pool, not the async worker thread"
        );
    }
}
