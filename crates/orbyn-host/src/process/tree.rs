use tokio::process::Child;

#[cfg(unix)]
use super::unix_tree;

/// One process group. [`ProcessTree::terminate`] and [`ProcessTree::kill`] signal that group only, which is what a person's terminal
/// tab needs (a `nohup make &` or a disowned job outlives the tab, as it always did). A [`ManagedChild`](super::ManagedChild) also reaps descendants that
/// left the group (`unix_tree`), through the owned variants below.
#[cfg(unix)]
pub struct ProcessTree {
    leader: i32,
    pub(super) seen: std::sync::Mutex<std::collections::HashSet<unix_tree::Member>>,
}

#[cfg(unix)]
impl ProcessTree {
    pub(super) fn attach(_child: &Child, pid: u32) -> Self {
        Self::from_group(pid as i32)
    }

    /// `leader` must lead its own process group.
    pub fn from_group(leader: i32) -> Self {
        Self {
            leader,
            seen: std::sync::Mutex::new(std::collections::HashSet::new()),
        }
    }

    /// SIGTERM to the group only.
    pub fn terminate(&self) {
        self.signal(libc::SIGTERM);
    }

    /// SIGKILL to the group only.
    pub fn kill(&self) {
        self.signal(libc::SIGKILL);
    }

    /// SIGTERM to the group and to the descendants found now, which are recorded so a later [`Self::kill_owned`] still finishes them
    /// after the leader is gone. `leader_unreaped` is whether the leader has not been waited for: only then is the pid certainly its own.
    pub(super) fn terminate_owned(&self, leader_unreaped: bool) {
        if self.leader <= 1 {
            return;
        }
        if leader_unreaped {
            let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
            unix_tree::terminate(self.leader, &mut seen);
        }
        self.signal(libc::SIGTERM);
    }

    /// Ends the tree at the end of a turn, from a holder that is not its owner and so cannot read whether the leader was waited
    /// for: the tree asks the kernel. A leader that is still a child of this process (running, or exited and not yet waited for)
    /// is certainly the process that started the tree, so the group and every descendant go, `setsid` ones included. A leader that
    /// was waited for may have given its pid to another process, so nothing is signalled as a group: only the descendants recorded
    /// earlier go, each only if it still has the start time recorded. The owner's drop still makes the last, owner-aware kill.
    pub fn end_turn(&self) {
        if self.leader <= 1 {
            return;
        }
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if unix_tree::leader_unreaped(self.leader) {
            unix_tree::kill(self.leader, true, &mut seen);
        } else {
            unix_tree::kill_recorded(&mut seen);
        }
    }

    /// Records the descendants found now (no signal), for a kill that comes after the leader has exited.
    pub(super) fn track_owned(&self, leader_unreaped: bool) {
        if leader_unreaped && self.leader > 1 {
            let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
            unix_tree::track(self.leader, &mut seen);
        }
    }

    /// Kills the group, and every descendant ever recorded or found now (while the leader is unreaped), `setsid` children included.
    pub(super) fn kill_owned(&self, leader_unreaped: bool) {
        if self.leader <= 1 {
            return;
        }
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        unix_tree::kill(self.leader, leader_unreaped, &mut seen);
    }

    fn signal(&self, signal: i32) {
        if self.leader <= 1 {
            return;
        }
        // SAFETY: `kill` takes plain integers and touches no memory. A negative
        // pid addresses the group this type owns; ESRCH after exit is harmless.
        unsafe {
            libc::kill(-self.leader, signal);
        }
    }
}

#[cfg(windows)]
pub struct ProcessTree {
    pid: u32,
    pub(super) job: Option<windows_job::Job>,
}

#[cfg(windows)]
impl ProcessTree {
    pub(super) fn attach(child: &Child, pid: u32) -> Self {
        let job = child.raw_handle().and_then(windows_job::Job::assign);
        Self { pid, job }
    }

    pub fn from_pid(pid: u32) -> Self {
        Self { pid, job: None }
    }

    pub(super) fn terminate_owned(&self, _leader_unreaped: bool) {
        self.terminate();
    }

    pub(super) fn track_owned(&self, _leader_unreaped: bool) {}

    pub(super) fn kill_owned(&self, _leader_unreaped: bool) {
        self.kill();
    }

    /// Ends the tree at the end of a turn. The job object is owned by this tree, so it names exactly the processes the turn
    /// started whether or not the leader was waited for; without a job the pid may be another process's, so nothing is killed.
    pub fn end_turn(&self) {
        if let Some(job) = &self.job {
            job.terminate();
        }
    }

    pub fn terminate(&self) {
        self.kill();
    }

    pub fn kill(&self) {
        if let Some(job) = &self.job {
            job.terminate();
            return;
        }
        let mut command = std::process::Command::new("taskkill");
        command
            .args(["/PID", &self.pid.to_string(), "/T", "/F"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // A short-lived helper, but every spawn goes through the one gate: it never sees account secrets.
        crate::child_env::for_tool(&mut command);
        let _ = command.status();
    }
}

#[cfg(windows)]
pub(super) mod windows_job {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr::null;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    /// A kill-on-close job that contains one engine's process tree.
    pub struct Job(HANDLE);

    // SAFETY: a job handle is a process-wide kernel handle with no thread
    // affinity, and it is closed exactly once in `Drop`.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn assign(process: std::os::windows::io::RawHandle) -> Option<Self> {
            // SAFETY: all pointers are valid for the duration of each call,
            // `info` is the structure the information class names, and
            // `process` is a live handle owned by the caller's `Child`.
            unsafe {
                let job = CreateJobObjectW(null(), null());
                if job.is_null() {
                    return None;
                }
                let guard = Self(job);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let limited = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast::<c_void>(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if limited == 0 || AssignProcessToJobObject(job, process.cast()) == 0 {
                    return None;
                }
                Some(guard)
            }
        }

        pub fn terminate(&self) {
            // SAFETY: the handle stays open for the life of `self`.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: this type owns the handle and closes it once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
