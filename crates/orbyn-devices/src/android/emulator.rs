//! The Android emulators this service started: who owns which child, the sidecar file that lets a restarted
//! core find them again, and how an exit is read (docs/devices.md, "Android start and restart").
//!
//! Ownership rule: a process id is only ever signalled when the sidecar's recorded process start time still equals
//! the start time the OS reports for that pid now, so a reused pid is never touched. An emulator the person started
//! themselves has no sidecar and is only asked to stop through `adb emu kill`. An exit that the service did not ask
//! for is `crashed`, with the exit code (a signal is 128 plus its number; unknown after a core restart) kept in
//! memory for ten minutes. Nothing here runs a command except the fixed `ps` start-time read on a host without `/proc`.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use orbyn_contracts::{DevicePlatform, DeviceState};
use serde::{Deserialize, Serialize};

use crate::ListedDevice;

/// How long a crash stays on the device row.
pub(crate) const CRASH_TTL: Duration = Duration::from_secs(600);
/// A log past this size is emptied by the next observer tick, so the file stays bounded.
const LOG_CAP: u64 = 4 * 1024 * 1024;

/// The longest AVD name that may reach argv (`^[A-Za-z0-9_.-]{1,64}$`, and never a leading `-`).
pub(crate) fn valid_avd_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signal {
    Term,
    Kill,
}

/// What the service may ask the OS about a pid. A trait so tests can answer for a pid and watch every signal.
pub(crate) trait ProcessOps: Send + Sync {
    /// The start time the OS reports for a live pid, in one stable text form per host; `None` when it is gone.
    fn start_time(&self, pid: u32) -> Option<String>;
    /// Sends the signal and says whether the OS accepted it.
    fn signal(&self, pid: u32, signal: Signal) -> bool;
}

pub(crate) struct OsProcess;

impl ProcessOps for OsProcess {
    fn start_time(&self, pid: u32) -> Option<String> {
        if let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            // Field 22 is the start time in ticks; the fields after the closing `)` of the name begin at field 3.
            let rest = text.rsplit_once(')')?.1;
            return rest
                .split_whitespace()
                .nth(19)
                .map(|ticks| format!("proc:{ticks}"));
        }
        ps_start_time(pid)
    }

    #[cfg(unix)]
    fn signal(&self, pid: u32, signal: Signal) -> bool {
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };
        if pid <= 1 {
            return false;
        }
        let signal = match signal {
            Signal::Term => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        };
        // SAFETY: `kill` takes two integers; the pid was checked above and the caller matched its start time.
        unsafe { libc::kill(pid, signal) == 0 }
    }

    #[cfg(not(unix))]
    fn signal(&self, _pid: u32, _signal: Signal) -> bool {
        false
    }
}

/// `ps -o lstart= -p <pid>`: the fixed argv, with the pid the service itself holds.
#[cfg(unix)]
fn ps_start_time(pid: u32) -> Option<String> {
    let mut command = std::process::Command::new("ps");
    command
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    orbyn_host::child_env::for_tool(&mut command);
    let output = command.output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !text.is_empty()).then(|| format!("ps:{text}"))
}

#[cfg(not(unix))]
fn ps_start_time(_pid: u32) -> Option<String> {
    None
}

/// One emulator this service started: kept in memory and in `<avd>.json` beside its log.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Owned {
    pub(crate) avd: String,
    pub(crate) pid: u32,
    pub(crate) started_at_unix: u64,
    /// The OS start time at spawn; `None` when it could not be read, and then the pid is never signalled.
    pub(crate) start_time: Option<String>,
    pub(crate) expected_stop: bool,
}

#[derive(Clone, Copy, Debug)]
struct Crash {
    exit_code: Option<i32>,
    ended_at_unix: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Timing {
    /// How long an emulator gets to end after `adb emu kill`, and how long a signal gets.
    pub(crate) stop_wait: Duration,
    pub(crate) signal_wait: Duration,
    /// How often a restarted core looks at a pid it adopted (and trims the logs).
    pub(crate) poll_every: Duration,
    pub(crate) crash_ttl: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            stop_wait: Duration::from_secs(4),
            signal_wait: Duration::from_secs(2),
            poll_every: Duration::from_secs(3),
            crash_ttl: CRASH_TTL,
        }
    }
}

#[derive(Default)]
struct State {
    owned: HashMap<String, Owned>,
    adopted: HashSet<String>,
    crashed: HashMap<String, Crash>,
}

struct Inner {
    dir: PathBuf,
    ops: Arc<dyn ProcessOps>,
    timing: Timing,
    state: Mutex<State>,
    adopted: AtomicBool,
}

#[derive(Clone)]
pub(crate) struct Emulators {
    inner: Arc<Inner>,
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

impl Emulators {
    pub(crate) fn new(data_dir: &Path) -> Self {
        Self::with(data_dir, Arc::new(OsProcess), Timing::default())
    }

    pub(crate) fn with(data_dir: &Path, ops: Arc<dyn ProcessOps>, timing: Timing) -> Self {
        Self {
            inner: Arc::new(Inner {
                dir: data_dir.join("devices").join("emulators"),
                ops,
                timing,
                state: Mutex::new(State::default()),
                adopted: AtomicBool::new(false),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn timing(&self) -> Timing {
        self.inner.timing
    }

    pub(crate) fn start_time(&self, pid: u32) -> Option<String> {
        self.inner.ops.start_time(pid)
    }

    fn sidecar(&self, avd: &str) -> PathBuf {
        self.inner.dir.join(format!("{avd}.json"))
    }

    fn log_path(&self, avd: &str) -> PathBuf {
        self.inner.dir.join(format!("{avd}.log"))
    }

    pub(crate) fn is_running(&self, avd: &str) -> bool {
        self.lock().owned.contains_key(avd)
    }

    /// Whether an emulator other than `avd` that this service owns has not finished starting: its row in this
    /// call's list is not booted (or frozen), or it is not listed at all yet.
    pub(crate) fn another_booting(&self, avd: &str, states: &[(String, DeviceState)]) -> bool {
        self.lock().owned.keys().any(|other| {
            other != avd
                && !states.iter().any(|(name, state)| {
                    name == other && matches!(state, DeviceState::Booted | DeviceState::Frozen)
                })
        })
    }

    /// The log both output streams of a new child go to: emptied now, then appended to, so it stays bounded.
    pub(crate) fn open_log(&self, avd: &str) -> std::io::Result<File> {
        create_private_dir(&self.inner.dir)?;
        let path = self.log_path(avd);
        drop(File::create(&path)?);
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        private_mode(&mut options);
        options.open(path)
    }

    /// Records a child this call just spawned, writes its sidecar and clears an earlier crash.
    pub(crate) fn register(&self, avd: &str, pid: u32, start_time: Option<String>) -> Owned {
        let owned = Owned {
            avd: avd.to_owned(),
            pid,
            started_at_unix: now_unix(),
            start_time,
            expected_stop: false,
        };
        let mut state = self.lock();
        state.crashed.remove(avd);
        state.adopted.remove(avd);
        state.owned.insert(avd.to_owned(), owned.clone());
        self.write_sidecar(&owned);
        owned
    }

    /// Watches the child this service holds until it ends, then reads how.
    pub(crate) fn watch_child(&self, mut child: tokio::process::Child, owned: Owned) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    status = child.wait() => {
                        let code = status.ok().and_then(|status| exit_code(&status));
                        me.finish(&owned.avd, owned.pid, code);
                        return;
                    }
                    () = tokio::time::sleep(me.inner.timing.poll_every) => me.trim_log(&owned.avd),
                }
            }
        });
    }

    /// Watches an emulator a previous core started, through the start-time probe, until its pid is gone.
    fn watch_pid(&self, owned: Owned) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(me.inner.timing.poll_every).await;
                if !me.is_owned_pid(&owned.avd, owned.pid) {
                    return;
                }
                let alive = owned.start_time.is_some()
                    && me.inner.ops.start_time(owned.pid) == owned.start_time;
                if !alive {
                    me.finish(&owned.avd, owned.pid, None);
                    return;
                }
                me.trim_log(&owned.avd);
            }
        });
    }

    fn is_owned_pid(&self, avd: &str, pid: u32) -> bool {
        self.lock()
            .owned
            .get(avd)
            .is_some_and(|owned| owned.pid == pid)
    }

    /// An emulator ended. Only the record of this very pid is touched, so a restart's new child is not.
    fn finish(&self, avd: &str, pid: u32, exit_code: Option<i32>) {
        let mut state = self.lock();
        let Some(owned) = state.owned.get(avd) else {
            return;
        };
        if owned.pid != pid {
            return;
        }
        let expected = owned.expected_stop;
        state.owned.remove(avd);
        state.adopted.remove(avd);
        // A zero exit is the person closing the emulator, not a crash.
        if !expected && exit_code != Some(0) {
            state.crashed.insert(
                avd.to_owned(),
                Crash {
                    exit_code,
                    ended_at_unix: now_unix(),
                },
            );
        }
        // Under the lock, so a new start's sidecar cannot be written and then removed.
        let _ = std::fs::remove_file(self.sidecar(avd));
    }

    /// Marks the stop as asked for, before it is asked, so the exit is not read as a crash.
    pub(crate) fn mark_expected_stop(&self, avd: &str) {
        let mut state = self.lock();
        if let Some(owned) = state.owned.get_mut(avd) {
            owned.expected_stop = true;
            let owned = owned.clone();
            self.write_sidecar(&owned);
        }
    }

    /// Signals our own child, but only while the OS still reports the start time recorded at spawn.
    fn signal_owned(&self, avd: &str, signal: Signal) -> bool {
        let Some(owned) = self.lock().owned.get(avd).cloned() else {
            return false;
        };
        let Some(recorded) = owned.start_time.as_deref() else {
            return false;
        };
        if self.inner.ops.start_time(owned.pid).as_deref() != Some(recorded) {
            return false;
        }
        self.inner.ops.signal(owned.pid, signal)
    }

    /// Reaps an adopted emulator once its OS process has exited (`start_time(pid)` is `None`).
    /// When `reap_on_reuse` is true (after we already signalled the verified process), a changed
    /// `Some(other)` start time is also reaped; before signalling, a changed start time indicates
    /// PID reuse and is left un-reaped so callers fail closed as timeout without signalling.
    fn reap_adopted_if_gone(&self, avd: &str, reap_on_reuse: bool) {
        let probe = {
            let state = self.lock();
            if !state.adopted.contains(avd) {
                return;
            }
            state.owned.get(avd).cloned()
        };
        if let Some(owned) = probe {
            let current = self.inner.ops.start_time(owned.pid);
            let exited = owned.start_time.is_none() || current.is_none();
            let reused = current.is_some() && current != owned.start_time;
            if exited || (reap_on_reuse && reused) {
                self.finish(avd, owned.pid, None);
            }
        }
    }

    async fn wait_gone(
        &self,
        avd: &str,
        within: Duration,
        probe_adopted: bool,
        reap_on_reuse: bool,
    ) -> bool {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            if probe_adopted {
                self.reap_adopted_if_gone(avd, reap_on_reuse);
            }
            if !self.is_running(avd) {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// After `adb emu kill`: waits for our child to end, then asks it to (SIGTERM), then makes it (SIGKILL). Each
    /// signal only goes to a pid whose start time still matches. `true` when the child is gone.
    pub(crate) async fn end_owned(&self, avd: &str) -> bool {
        let timing = self.inner.timing;
        if self.wait_gone(avd, timing.stop_wait, true, false).await {
            return true;
        }
        let mut signalled = false;
        for signal in [Signal::Term, Signal::Kill] {
            if !self.signal_owned(avd, signal) {
                self.reap_adopted_if_gone(avd, signalled);
                return !self.is_running(avd);
            }
            signalled = true;
            if self.wait_gone(avd, timing.signal_wait, true, true).await {
                return true;
            }
        }
        false
    }

    /// Picks up the sidecars a previous core left, once. A live, matching pid becomes ours again and is watched; a
    /// sidecar that no longer matches is deleted and its pid is never touched. Needs a running tokio runtime.
    pub(crate) fn adopt(&self) {
        if self.inner.adopted.swap(true, Ordering::SeqCst) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(&self.inner.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let owned = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Owned>(&text).ok())
                .filter(|owned| {
                    valid_avd_name(&owned.avd)
                        && path.file_stem().and_then(|stem| stem.to_str())
                            == Some(owned.avd.as_str())
                });
            let Some(owned) = owned else {
                let _ = std::fs::remove_file(&path);
                continue;
            };
            let matches = owned.start_time.is_some()
                && self.inner.ops.start_time(owned.pid) == owned.start_time;
            if !matches {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            {
                let mut state = self.lock();
                if state.owned.contains_key(&owned.avd) {
                    continue;
                }
                state.owned.insert(owned.avd.clone(), owned.clone());
                state.adopted.insert(owned.avd.clone());
            }
            self.watch_pid(owned);
        }
    }

    /// Shows what the service knows on Android rows that `adb` does not list: an emulator we started that is still
    /// coming up reads `booting`, and one that ended without our asking reads `crashed` for ten minutes.
    pub(crate) fn overlay(&self, devices: &mut [ListedDevice]) {
        let mut state = self.lock();
        let now = now_unix();
        let ttl = self.inner.timing.crash_ttl.as_secs();
        state
            .crashed
            .retain(|_, crash| now.saturating_sub(crash.ended_at_unix) < ttl);
        for listed in devices {
            let device = &mut listed.device;
            if device.platform != DevicePlatform::Android || device.state != DeviceState::Shutdown {
                continue;
            }
            if state.owned.contains_key(&device.name) {
                device.state = DeviceState::Booting;
            } else if let Some(crash) = state.crashed.get(&device.name) {
                device.state = DeviceState::Crashed;
                device.exit_code = crash.exit_code;
                device.ended_secs_ago = Some(
                    u32::try_from(now.saturating_sub(crash.ended_at_unix)).unwrap_or(u32::MAX),
                );
            }
        }
    }

    fn write_sidecar(&self, owned: &Owned) {
        let Ok(text) = serde_json::to_vec(owned) else {
            return;
        };
        if create_private_dir(&self.inner.dir).is_err() {
            return;
        }
        let path = self.sidecar(&owned.avd);
        let tmp = self.inner.dir.join(format!("{}.json.tmp", owned.avd));
        let mut options = OpenOptions::new();
        options.create(true).write(true).truncate(true);
        private_mode(&mut options);
        let written = options.open(&tmp).and_then(|mut file| {
            use std::io::Write as _;
            file.write_all(&text)
        });
        if written.is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    fn trim_log(&self, avd: &str) {
        let path = self.log_path(avd);
        if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > LOG_CAP)
            && let Ok(file) = OpenOptions::new().write(true).open(&path)
        {
            let _ = file.set_len(0);
        }
    }

    #[cfg(test)]
    pub(crate) fn crash_of(&self, avd: &str) -> Option<(Option<i32>, u64)> {
        self.lock()
            .crashed
            .get(avd)
            .map(|crash| (crash.exit_code, crash.ended_at_unix))
    }

    /// Test clock: pretends the crash ended `by` earlier.
    #[cfg(test)]
    pub(crate) fn age_crash(&self, avd: &str, by: Duration) {
        if let Some(crash) = self.lock().crashed.get_mut(avd) {
            crash.ended_at_unix = crash.ended_at_unix.saturating_sub(by.as_secs());
        }
    }

    #[cfg(test)]
    pub(crate) fn sidecar_path(&self, avd: &str) -> PathBuf {
        self.sidecar(avd)
    }
}

/// The exit code, or 128 plus the signal number when a signal ended the process.
fn exit_code(status: &std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return Some(128 + signal);
        }
    }
    status.code()
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

fn private_mode(options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = options;
}
