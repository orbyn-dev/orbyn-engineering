//! A child must have an exit owner before readiness can fail.

use std::io::ErrorKind;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const STOP_GRACE: Duration = Duration::from_secs(5);
const EXIT_STOP_GRACE: Duration = Duration::from_millis(750);
const REAP_POLL: Duration = Duration::from_millis(50);
const EXIT_REAP_POLL: Duration = Duration::from_millis(15);

pub(super) struct StartupGuard {
    child: Arc<Mutex<Child>>,
    stopping: Arc<AtomicBool>,
    armed: bool,
    #[cfg(test)]
    grace: Duration,
    #[cfg(test)]
    poll: Duration,
    #[cfg(test)]
    on_exit: Option<std::sync::mpsc::Sender<()>>,
}

impl StartupGuard {
    pub(super) fn new(child: Arc<Mutex<Child>>, stopping: Arc<AtomicBool>) -> Self {
        Self {
            child,
            stopping,
            armed: true,
            #[cfg(test)]
            grace: STOP_GRACE,
            #[cfg(test)]
            poll: REAP_POLL,
            #[cfg(test)]
            on_exit: None,
        }
    }

    #[cfg(test)]
    fn with_reap(
        child: Arc<Mutex<Child>>,
        stopping: Arc<AtomicBool>,
        grace: Duration,
        poll: Duration,
        on_exit: std::sync::mpsc::Sender<()>,
    ) -> Self {
        Self {
            child,
            stopping,
            armed: true,
            grace,
            poll,
            on_exit: Some(on_exit),
        }
    }

    pub(super) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for StartupGuard {
    fn drop(&mut self) {
        if self.armed {
            self.stopping.store(true, Ordering::SeqCst);
            #[cfg(not(test))]
            reap_after_grace(self.child.clone());
            #[cfg(test)]
            {
                let done = self.on_exit.take();
                reap_after_grace_with(self.child.clone(), self.grace, self.poll, move || {
                    if let Some(done) = done {
                        let _ = done.send(());
                    }
                });
            }
        }
    }
}

/// The caller closes the parent pipe first. Poll without holding the child lock
/// across the grace period, then kill and reap if the service has not exited.
pub(super) fn reap_after_grace(child: Arc<Mutex<Child>>) {
    reap_after_grace_with(child, STOP_GRACE, REAP_POLL, || {});
}

/// Synchronously waits up to `grace` for `child` to exit on its own, then kills
/// and reaps it before returning. Never holds the child lock across sleeps.
fn reap_sync_with(child: &Mutex<Child>, grace: Duration, poll: Duration) {
    let deadline = Instant::now() + grace;
    loop {
        let mut guard = child
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match guard.try_wait() {
            Ok(Some(_)) => return,
            Err(err) if err.kind() == ErrorKind::InvalidInput => return,
            Ok(None) | Err(_) => {
                let now = Instant::now();
                if now >= deadline {
                    kill_and_reap(&mut guard);
                    return;
                }
                drop(guard);
                std::thread::sleep(poll.min(deadline.saturating_duration_since(now)));
            }
        }
    }
}

fn kill_and_reap(child: &mut Child) {
    match child.kill() {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::InvalidInput => {}
        Err(_) => {}
    }
    match child.wait() {
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::InvalidInput => {}
        Err(_) => {}
    }
}

fn reap_after_grace_with(
    child: Arc<Mutex<Child>>,
    grace: Duration,
    poll: Duration,
    on_exit: impl FnOnce() + Send + 'static,
) {
    std::thread::spawn(move || {
        reap_sync_with(&child, grace, poll);
        on_exit();
    });
}

impl super::CoreProcess {
    /// Synchronously closes stdin and waits up to `grace` for the service to exit
    /// cleanly, then kills and reaps it before returning.
    pub fn stop_sync(self, grace: Duration) {
        self.stopping.store(true, Ordering::SeqCst);
        drop(self.stdin);
        reap_sync_with(&self.child, grace, EXIT_REAP_POLL);
    }

    /// Bounded synchronous shutdown used on `RunEvent::Exit` so `orbynd` cannot
    /// be orphaned when the desktop host terminates immediately afterwards.
    pub fn stop_on_exit(self) {
        self.stop_sync(EXIT_STOP_GRACE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    #[test]
    #[ignore = "subprocess fixture"]
    fn fixture() {
        if std::env::var_os("ORBYN_STARTUP_CHILD_FIXTURE").is_some() {
            println!("fixture ready");
            loop {
                std::thread::park();
            }
        }
    }

    /// A child that exits when its stdin closes, as the service does once the shell drops the parent pipe.
    #[test]
    #[ignore = "subprocess fixture"]
    fn fixture_exits_on_eof() {
        if std::env::var_os("ORBYN_STARTUP_CHILD_EOF_FIXTURE").is_some() {
            println!("fixture ready");
            let mut sink = String::new();
            while std::io::stdin().read_line(&mut sink).unwrap_or(0) > 0 {
                sink.clear();
            }
            // Out before the harness prints its result into a pipe the parent has already let go of.
            std::process::exit(0);
        }
    }

    fn child() -> Arc<Mutex<Child>> {
        spawn("fixture", "ORBYN_STARTUP_CHILD_FIXTURE")
    }

    fn spawn(name: &str, variable: &str) -> Arc<Mutex<Child>> {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("{}::{name}", module_path!().split_once("::").unwrap().1),
                "--ignored",
                "--nocapture",
            ])
            .env(variable, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("fixture ready") {
            assert!(output.read_line(&mut line).unwrap() > 0);
        }
        Arc::new(Mutex::new(child))
    }

    #[test]
    fn failed_startup_marks_stopping_and_reaps_a_child_that_ignores_eof() {
        let child = child();
        let stopping = Arc::new(AtomicBool::new(false));
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let guard = StartupGuard::with_reap(
            child.clone(),
            stopping.clone(),
            Duration::from_millis(20),
            Duration::from_millis(2),
            done_tx,
        );
        let stdin = child.lock().unwrap().stdin.take();
        drop(stdin);
        drop(guard);
        assert!(stopping.load(Ordering::SeqCst));
        if done_rx.recv_timeout(Duration::from_secs(8)).is_err() {
            let _ = child.lock().unwrap().kill();
            panic!("startup failure left its child alive");
        }
        assert!(
            child.lock().unwrap().try_wait().unwrap().is_some(),
            "startup failure left its child alive"
        );
    }

    #[test]
    fn successful_startup_transfers_ownership_without_stopping_the_child() {
        let child = child();
        let stopping = Arc::new(AtomicBool::new(false));
        let mut guard = StartupGuard::new(child.clone(), stopping.clone());
        guard.disarm();
        drop(guard);
        assert!(!stopping.load(Ordering::SeqCst));
        let mut child = child.lock().unwrap();
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    /// A stop is a closed pipe and a reaper: a service that exits on the closed pipe is reaped at once, not after the grace,
    /// and is never killed (its exit status is its own, not a kill signal).
    #[test]
    fn a_child_that_exits_on_eof_is_reaped_well_before_the_grace_ends() {
        let child = spawn("fixture_exits_on_eof", "ORBYN_STARTUP_CHILD_EOF_FIXTURE");
        let stdin = child.lock().unwrap().stdin.take();
        drop(stdin);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let started = Instant::now();
        reap_after_grace_with(
            child.clone(),
            STOP_GRACE,
            Duration::from_millis(2),
            move || {
                let _ = done_tx.send(());
            },
        );
        done_rx
            .recv_timeout(STOP_GRACE / 2)
            .expect("the child that closed on EOF was still alive halfway through the grace");
        assert!(
            started.elapsed() < STOP_GRACE / 2,
            "the child that closed on EOF was still alive halfway through the grace"
        );
        let status = child
            .lock()
            .unwrap()
            .try_wait()
            .unwrap()
            .expect("reaper exited after reaping child");
        assert!(status.success(), "it exited by itself: {status}");
    }

    #[test]
    fn sync_reap_reaps_child_that_exits_on_eof_before_grace() {
        let child = spawn("fixture_exits_on_eof", "ORBYN_STARTUP_CHILD_EOF_FIXTURE");
        let stdin = child.lock().unwrap().stdin.take();
        drop(stdin);
        let started = Instant::now();
        reap_sync_with(&child, STOP_GRACE, Duration::from_millis(5));
        assert!(
            started.elapsed() < STOP_GRACE / 2,
            "sync reap waited too long for a child that exited on EOF: {:?}",
            started.elapsed()
        );
        let status = child
            .lock()
            .unwrap()
            .try_wait()
            .unwrap()
            .expect("child must already be reaped when reap_sync_with returns");
        assert!(status.success(), "expected clean exit, got {status}");
    }

    #[test]
    fn sync_reap_kills_and_reaps_stubborn_child_within_grace() {
        let child = child();
        let stdin = child.lock().unwrap().stdin.take();
        drop(stdin);
        let grace = Duration::from_millis(80);
        let started = Instant::now();
        reap_sync_with(&child, grace, Duration::from_millis(5));
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "sync reap exceeded bounded grace window: {elapsed:?}"
        );
        let status = child
            .lock()
            .unwrap()
            .try_wait()
            .unwrap()
            .expect("stubborn child must be killed and reaped before returning");
        assert!(
            !status.success(),
            "stubborn child should have been terminated by kill, got {status}"
        );
    }

    #[test]
    fn sync_reap_on_already_exited_child_returns_immediately() {
        let child = spawn("fixture_exits_on_eof", "ORBYN_STARTUP_CHILD_EOF_FIXTURE");
        let stdin = child.lock().unwrap().stdin.take();
        drop(stdin);
        let _ = child.lock().unwrap().wait();
        let started = Instant::now();
        reap_sync_with(&child, STOP_GRACE, Duration::from_millis(5));
        assert!(started.elapsed() < Duration::from_millis(200));
    }
}
