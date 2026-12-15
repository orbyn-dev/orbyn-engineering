//! Child processes as owned resources. Each engine runs in its own process tree
//! and the tree dies with its owner on every exit path. Unix uses a process
//! group plus a walk of the descendants, which also reaches a child that left the
//! group with `setsid`; Linux also makes the leader a subreaper, so a double fork
//! whose middle process exits is adopted back under the leader instead of `init`
//! and the same walk finds it. Windows uses a job object, which holds every
//! descendant (no breakaway is allowed), with `taskkill /T` as the fallback.

use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use tokio::process::{Child, Command};

use orbyn_util::error::{CoreError, Result};

mod cmd_shim;
mod resolve;
#[cfg(test)]
mod tests;
mod tree;
#[cfg(all(test, unix))]
mod unix_tests;
#[cfg(unix)]
mod unix_tree;
#[cfg(all(test, windows))]
mod windows_tests;

pub use cmd_shim::parse_cmd_shim;
pub use resolve::{ResolvedCommand, resolve, resolve_in};
pub use tree::ProcessTree;

/// Builds a piped command in its own process tree.
pub fn engine_command(command: &ResolvedCommand, args: &[OsString], cwd: &Path) -> Command {
    let mut builder = Command::new(&command.program);
    builder
        .args(&command.prefix)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::child_env::for_engine(builder.as_std_mut());
    builder
}

/// Its own process group, which the group kill addresses. Linux additionally makes the leader the subreaper of its own descendants: a
/// double fork whose middle process exits orphans the grandchild before any walk can see the parent link, and the kernel reparents it to
/// the nearest subreaper. The leader is that subreaper, so the link survives and the walk below finds it. macOS has no equivalent flag;
/// there the orphan is out of reach, and Windows holds it in the job object.
#[cfg(target_os = "linux")]
fn isolate(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    command.process_group(0);
    // SAFETY: `pre_exec` runs in the child between `fork` and `exec`, where the closure calls one syscall and allocates nothing.
    unsafe {
        command.as_std_mut().pre_exec(subreaper);
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn isolate(command: &mut Command) {
    command.process_group(0);
}

/// `PR_SET_CHILD_SUBREAPER` for the leader. Best effort: a kernel without the flag keeps the process-group behaviour rather than
/// refusing to start the program. Runs between `fork` and `exec`, so it stays async-signal-safe.
#[cfg(target_os = "linux")]
fn subreaper() -> std::io::Result<()> {
    // SAFETY: `prctl` takes plain integers and touches no memory of the caller.
    unsafe {
        libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0);
    }
    Ok(())
}

#[cfg(windows)]
fn isolate(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// Owns a spawned child. Dropping it kills the whole tree.
pub struct ManagedChild {
    child: Child,
    tree: Arc<ProcessTree>,
}

// Counts the children this thread spawned, so a test can prove a read no longer starts one
// process per file.
#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static SPAWNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(any(test, feature = "test-support"))]
pub fn spawned_on_this_thread() -> usize {
    SPAWNED.with(std::cell::Cell::get)
}

#[cfg(any(test, feature = "test-support"))]
pub fn reset_spawned_on_this_thread() {
    SPAWNED.with(|count| count.set(0));
}

impl ManagedChild {
    pub fn spawn(mut command: Command) -> Result<Self> {
        #[cfg(any(test, feature = "test-support"))]
        SPAWNED.with(|count| count.set(count.get() + 1));
        isolate(&mut command);
        let child = command.spawn()?;
        let pid = child
            .id()
            .ok_or_else(|| CoreError::Internal("child exited before it had a pid".into()))?;
        let tree = Arc::new(ProcessTree::attach(&child, pid));
        Ok(Self { child, tree })
    }

    pub fn child_mut(&mut self) -> &mut Child {
        &mut self.child
    }

    /// The process tree this owner is responsible for: its own process group on Unix, its own job object on Windows.
    /// A caller that must end the tree at a moment of its own — a Crew worker's turn end, before the checks run — holds
    /// this alongside the owner; dropping the owner still kills the tree, and a tree whose owner is gone is not killed
    /// again because its pid may no longer be its own.
    pub fn tree(&self) -> Arc<ProcessTree> {
        Arc::clone(&self.tree)
    }

    /// Asks the tree to stop. Windows has no such signal, so callers use the
    /// engine's own protocol first and this is a forced stop there.
    pub fn terminate(&self) {
        self.tree.terminate_owned(self.child.id().is_some());
    }

    pub async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.child.wait().await
    }

    /// [`Self::wait`], and every `every` while it runs the descendants are recorded, so one that outlives a leader which exits
    /// (a `setsid` child left running) is still reaped when this owner is dropped. A leader that exits between two records, or before
    /// the first, leaves its descendants out of reach.
    pub async fn wait_tracking(
        &mut self,
        every: std::time::Duration,
    ) -> std::io::Result<std::process::ExitStatus> {
        loop {
            tokio::select! {
                status = self.child.wait() => return status,
                () = tokio::time::sleep(every) => self.tree.track_owned(self.child.id().is_some()),
            }
        }
    }

    /// [`Self::output`] with a bound on each stream. A stream over its bound ends
    /// the whole tree and returns [`CappedOutputError::TooLarge`], so a tool cannot
    /// make the service buffer without limit. Cancellation drops this owner too.
    pub async fn output_capped(
        mut self,
        stdout_limit: usize,
        stderr_limit: usize,
    ) -> std::result::Result<CappedOutput, CappedOutputError> {
        let stdout = self.child.stdout.take();
        let stderr = self.child.stderr.take();
        drop(self.child.stdin.take());
        let wait = async {
            let status = self.child.wait().await.map_err(CappedOutputError::Io)?;
            // A descendant may retain an output pipe after the leader exits. End
            // the owned tree now so collecting that pipe cannot wait forever.
            self.tree.kill_owned(self.child.id().is_some());
            Ok::<_, CappedOutputError>(status)
        };
        let (status, stdout, stderr) = tokio::try_join!(
            wait,
            read_capped(stdout, stdout_limit),
            read_capped(stderr, stderr_limit)
        )?;
        Ok(CappedOutput {
            status,
            stdout,
            stderr,
        })
    }

    /// Captures a helper's output without surrendering its process-tree owner.
    /// Cancellation drops this owner and stops descendants as well as the leader.
    pub async fn output(mut self) -> Result<std::process::Output> {
        use tokio::io::AsyncReadExt;

        async fn read(
            stream: Option<impl tokio::io::AsyncRead + Unpin>,
        ) -> std::io::Result<Vec<u8>> {
            let mut bytes = Vec::new();
            if let Some(mut stream) = stream {
                stream.read_to_end(&mut bytes).await?;
            }
            Ok(bytes)
        }

        let stdout = self.child.stdout.take();
        let stderr = self.child.stderr.take();
        drop(self.child.stdin.take());
        let wait = async {
            let status = self.child.wait().await?;
            // A descendant may retain an output pipe after the leader exits. End
            // the owned tree now so collecting that pipe cannot wait on it forever.
            self.tree.kill_owned(self.child.id().is_some());
            Ok::<_, std::io::Error>(status)
        };
        let (status, stdout, stderr) = tokio::try_join!(wait, read(stdout), read(stderr))?;
        Ok(std::process::Output {
            status,
            stdout,
            stderr,
        })
    }
}

/// What one capped collection produced.
pub struct CappedOutput {
    pub status: std::process::ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Why a capped collection ended before the tool did.
#[derive(Debug)]
pub enum CappedOutputError {
    /// One stream passed its limit. The tree was ended.
    TooLarge,
    Io(std::io::Error),
}

/// Reads at most `limit` bytes, then stops the child by returning an error: the
/// owner drops every future here, and [`ManagedChild`]'s `Drop` ends the tree.
async fn read_capped<R: tokio::io::AsyncRead + Unpin>(
    stream: Option<R>,
    limit: usize,
) -> std::result::Result<Vec<u8>, CappedOutputError> {
    use tokio::io::AsyncReadExt;

    let mut bytes = Vec::new();
    let Some(mut stream) = stream else {
        return Ok(bytes);
    };
    let mut buffer = [0u8; 8192];
    loop {
        let read = stream
            .read(&mut buffer)
            .await
            .map_err(CappedOutputError::Io)?;
        if read == 0 {
            return Ok(bytes);
        }
        if bytes.len().saturating_add(read) > limit {
            return Err(CappedOutputError::TooLarge);
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        // `id()` is `None` once the leader was waited for: its pid may be reused, so then nothing is walked.
        self.tree.kill_owned(self.child.id().is_some());
    }
}
