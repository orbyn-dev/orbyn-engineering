//! Helpers shared by unit tests.

use std::path::{Path, PathBuf};

/// A folder under the system temp folder, removed when this guard drops.
///
/// A removal fails while anything still holds a file open inside the folder, and on
/// Windows that refusal leaves the whole tree behind. The retries below only cover a
/// handle that is about to let go; they cannot outlast one that is still held, so drop
/// order decides the cleanup: a fixture that keeps a `Store`, a `Core` or a child
/// process alive must declare its `TempDir` **after** that field, because struct fields
/// drop in declaration order and the handles have to close first. A `TempDir` declared
/// before them removes the folder while its files are still open and leaks it.
pub struct TempDir(PathBuf);

/// How many times a removal is retried before the guard reports the folder as left
/// behind. A scan or a process that has just exited can hold a file for a moment.
const REMOVAL_ATTEMPTS: u32 = 5;

/// The pause between removal attempts.
const REMOVAL_PAUSE: std::time::Duration = std::time::Duration::from_millis(20);

impl TempDir {
    pub fn new() -> Self {
        let path = std::env::temp_dir().join(format!("orbyn-test-{}", crate::util::new_id()));
        std::fs::create_dir_all(&path).unwrap();
        // Temp folders sit behind a symlink on macOS, and the workspace refuses those.
        Self(crate::util::canonicalize(&path).unwrap())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Default for TempDir {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let mut failure = None;
        for attempt in 0..REMOVAL_ATTEMPTS {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                // Another owner of the same path removed it.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) => {
                    failure = Some(error);
                    if attempt + 1 < REMOVAL_ATTEMPTS {
                        std::thread::sleep(REMOVAL_PAUSE);
                    }
                }
            }
        }
        // Never panic here: a panic while unwinding aborts the whole test binary. Say
        // it instead, so a folder that outlives its test is a visible leak rather than
        // silent growth in the temp folder. Reporting it can fail too, so the write's
        // result is ignored: the diagnostic must not become the thing that kills the run.
        if let Some(error) = failure {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "TempDir left {} behind: {error}",
                self.0.display()
            );
        }
    }
}

/// How long one git command a test runs may take before the harness kills it and fails the test.
/// `git status` in these fixtures takes about 0.15 s and the protect test that hung takes under
/// 2 s when it passes, so a call still running after a minute is wedged — a hung fsmonitor
/// daemon, a held lock, a question on a terminal — not slow. Without a bound the `--lib` suite
/// can wait for it for ever, and `--no-fail-fast` cannot fail a child that never returns.
const GIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The git command a test runs, with the variables that would point it at another repository
/// removed.
fn git_command(cwd: &Path, args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .args(args)
        .current_dir(cwd)
        // A hook or a parent git process may leave these set; they would send the command to another repository.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_PREFIX");
    command
}

/// The command line a failure names, as `git status --porcelain`.
fn command_line(command: &std::process::Command) -> String {
    command.get_args().fold(
        command.get_program().to_string_lossy().into_owned(),
        |line, arg| format!("{line} {}", arg.to_string_lossy()),
    )
}

/// Waits for `child`, killing it after `timeout` and returning the reason instead of waiting for
/// ever. `shown` names the command in the reason, and `tail` reads whatever the child wrote.
fn wait_within(
    child: &mut std::process::Child,
    shown: &str,
    timeout: std::time::Duration,
    tail: impl FnOnce() -> String,
) -> Result<std::process::ExitStatus, String> {
    let started = std::time::Instant::now();
    let mut pause = std::time::Duration::from_millis(1);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(error) => return Err(format!("{shown} could not be waited for: {error}")),
        }
        if started.elapsed() >= timeout {
            if let Err(error) = child.kill() {
                // Waiting after a kill that failed would block exactly as the wait did.
                return Err(format!(
                    "{shown} did not finish within {timeout:?} (waited {:?}) and could not be killed: {error}",
                    started.elapsed()
                ));
            }
            let _ = child.wait();
            let tail = tail();
            let tail = tail.trim();
            let tail = if tail.is_empty() {
                String::new()
            } else {
                format!("; stderr: {tail}")
            };
            return Err(format!(
                "{shown} did not finish within {timeout:?} (waited {:?}); killed it{tail}",
                started.elapsed()
            ));
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(std::time::Duration::from_millis(20));
    }
}

/// Runs a git command to completion, capturing its stdout and stderr, or kills it after
/// `timeout` and returns the reason instead. The output goes to temporary files rather than
/// pipes: a pipe held open by a grandchild that outlives the killed child — git's fsmonitor
/// daemon starts one — would block the read exactly as the wait blocked.
fn output_within(
    command: std::process::Command,
    timeout: std::time::Duration,
) -> Result<std::process::Output, String> {
    let shown = command_line(&command);
    let folder = TempDir::new();
    // Move `command` after `folder` so any `Stdio` file handles inside it close before `folder` drops.
    let mut command = command;
    let out = folder.path().join("orbyn-git.out");
    let err = folder.path().join("orbyn-git.err");
    let capture = |path: &Path, stream: &str| {
        std::fs::File::create(path)
            .map(std::process::Stdio::from)
            .map_err(|error| format!("{shown}: could not capture {stream}: {error}"))
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(capture(&out, "stdout")?)
        .stderr(capture(&err, "stderr")?);
    let mut child = command
        .spawn()
        .map_err(|error| format!("{shown} could not start: {error}"))?;
    let waited = wait_within(&mut child, &shown, timeout, || {
        std::fs::read_to_string(&err).unwrap_or_default()
    });
    waited.map(|status| std::process::Output {
        status,
        stdout: std::fs::read(&out).unwrap_or_default(),
        stderr: std::fs::read(&err).unwrap_or_default(),
    })
}

/// Runs a git command the caller built, with its own `-c` overrides say, and panics naming it
/// when it does not finish within [`GIT_TIMEOUT`].
pub fn git_output(command: std::process::Command) -> std::process::Output {
    match output_within(command, GIT_TIMEOUT) {
        Ok(output) => output,
        Err(reason) => panic!("{reason}"),
    }
}

/// Runs git in `cwd` and returns what it wrote, or fails the test naming the command and how long
/// it waited when it does not finish within [`GIT_TIMEOUT`].
pub fn git(cwd: &Path, args: &[&str]) -> std::process::Output {
    git_output(git_command(cwd, args))
}

/// Runs git and panics on failure, for arranging repositories in tests.
pub fn run_git(cwd: &Path, args: &[&str]) {
    let output = git(cwd, args);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
}

/// A second name for a folder: a symlink on Unix, a junction on Windows, where a
/// file symlink needs a privilege a test runner may not grant. Both paths come from
/// the caller's disposable fixture.
pub fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        // Junction creation needs no symbolic-link privilege on supported Windows.
        // cmd.exe parses its own command line: it reads a `/` inside a bare path as a switch, splits a bare path
        // on `&`, and expands `%NAME%` even inside the quotes `mklink` needs. Name the paths through environment
        // variables, which cmd substitutes in one pass without reading them again, and keep delayed expansion off
        // so a `!` in a name stays text.
        let native = |path: &Path| path.to_string_lossy().replace('/', r"\");
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/v:off", "/c", "mklink", "/J"])
            .raw_arg(r#""%ORBYN_TEST_LINK_DIR%""#)
            .raw_arg(r#""%ORBYN_TEST_TARGET_DIR%""#)
            .env("ORBYN_TEST_LINK_DIR", native(link))
            .env("ORBYN_TEST_TARGET_DIR", native(target))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "mklink /J {} {}: {}",
            link.display(),
            target.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// Removes the link itself, never the folder a [`link_dir`] link names.
pub fn unlink_dir(link: &Path) {
    #[cfg(unix)]
    std::fs::remove_file(link).unwrap();
    #[cfg(windows)]
    std::fs::remove_dir(link).unwrap();
}

/// A minimal valid skills library with one skill and its host links.
pub fn library(root: &Path) -> PathBuf {
    std::fs::create_dir_all(root.join("skills/how")).unwrap();
    std::fs::write(root.join("AGENTS.md"), "shared policy\n").unwrap();
    std::fs::write(root.join(".gitignore"), "repo/\n").unwrap();
    std::fs::write(
        root.join("skills/catalog.json"),
        r#"{"skills":[{"name":"how","category":"Engineering practice"},
            {"name":"social-content","category":"Social content and visuals"}]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("skills/how/SKILL.md"),
        "---\nname: how\ndescription: \"Trace behavior\"\n---\n\n# how\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("skills/social-content")).unwrap();
    std::fs::write(
        root.join("skills/social-content/SKILL.md"),
        "---\nname: social-content\ndescription: \"Posts\"\n---\n",
    )
    .unwrap();
    for host in [".claude", ".agents"] {
        let links = root.join(host).join("skills");
        std::fs::create_dir_all(&links).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../../skills/how", links.join("how")).unwrap();
    }
    run_git(root, &["init", "-q", "-b", "main"]);
    run_git(root, &["config", "user.email", "t@example.com"]);
    run_git(root, &["config", "user.name", "T"]);
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "library"]);
    crate::util::canonicalize(root).unwrap()
}

/// A directory junction: a Windows reparse point that redirects a folder without the
/// symbolic-link privilege a symlink needs. Both paths are the caller's disposable fixture.
#[cfg(windows)]
pub fn junction(link: &Path, target: &Path) {
    use std::os::windows::process::CommandExt;

    // cmd.exe parses its own command line, so a forward slash in a path would read as a switch.
    let path_arg = |path: &Path| path.to_string_lossy().replace('/', "\\");
    // Both paths travel in the environment: cmd.exe reads a metacharacter in a temporary
    // folder (an "&", say) as syntax in its own command line, and mklink then never runs.
    // The command is fixed and quotes each expansion; delayed expansion stays off, so a "!"
    // in a path is literal too.
    let status = std::process::Command::new("cmd.exe")
        .args(["/d", "/v:off", "/c"])
        .raw_arg(r#"mklink /J "%ORBYN_JUNCTION_LINK%" "%ORBYN_JUNCTION_TARGET%""#)
        .env("ORBYN_JUNCTION_LINK", path_arg(link))
        .env("ORBYN_JUNCTION_TARGET", path_arg(target))
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(
        status.success(),
        "could not make the junction {} -> {}",
        link.display(),
        target.display()
    );
}

#[cfg(windows)]
#[test]
fn a_junction_survives_a_temp_path_with_shell_metacharacters() {
    let dir = TempDir::new();
    // A temporary folder can hold "&" or "!", neither of which is syntax outside cmd.exe's
    // own command line.
    let target = dir.path().join("target & !dir");
    std::fs::create_dir(&target).unwrap();
    let link = dir.path().join("link & !point");
    junction(&link, &target);
    std::fs::write(link.join("seen"), b"").unwrap();
    assert!(target.join("seen").exists());
    std::fs::remove_dir(&link).unwrap();
}

/// A shell command that starts, in the background, a child which leaves its process group with `setsid`, optionally ignores SIGTERM,
/// writes its pid to `pid_file` (renamed into place once whole) and sleeps. Append what the shell does next, such as `wait`. Perl is
/// on macOS and on Linux; neither has a `setsid` program in common.
#[cfg(unix)]
pub fn setsid_sleeper(pid_file: &Path, ignore_term: bool) -> String {
    let ignore = if ignore_term {
        "$SIG{TERM}=\"IGNORE\"; "
    } else {
        ""
    };
    format!(
        "perl -e 'use POSIX; POSIX::setsid(); {ignore}open(F, \">{p}.tmp\"); print F $$; close F; rename(\"{p}.tmp\", \"{p}\"); sleep 600' &",
        p = pid_file.display()
    )
}

/// A sleeper of the same kind as [`setsid_sleeper`], but in the double-fork shape a daemon uses: `perl` forks, the middle process exits
/// at once, and the grandchild calls `setsid` and writes its pid. Its parent link is gone before any walk can read it, so only a leader
/// that adopts the orphan (`PR_SET_CHILD_SUBREAPER` on Linux) still reaches it. The shell's `wait` returns immediately here, because the
/// middle process is gone: append `sleep 600` to keep the leader alive. Linux only, because only there does a leader adopt the orphan.
#[cfg(target_os = "linux")]
pub fn double_fork_sleeper(pid_file: &Path, ignore_term: bool) -> String {
    let ignore = if ignore_term {
        "$SIG{TERM}=\"IGNORE\"; "
    } else {
        ""
    };
    format!(
        "perl -e 'use POSIX; my $middle = fork(); exit 0 if $middle; POSIX::setsid(); {ignore}open(F, \">{p}.tmp\"); print F $$; close F; rename(\"{p}.tmp\", \"{p}\"); sleep 600' &",
        p = pid_file.display()
    )
}

/// The pid the sleeper wrote, polled (no fixed delay) for up to ten seconds.
#[cfg(unix)]
pub async fn sleeper_pid(pid_file: &Path) -> i32 {
    for _ in 0..1000 {
        if let Ok(text) = std::fs::read_to_string(pid_file)
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the escaped child never started");
}

/// The pid the sleeper wrote, polled (no fixed delay) for up to ten seconds.
#[cfg(windows)]
pub async fn sleeper_pid(pid_file: &Path) -> u32 {
    for _ in 0..1000 {
        if let Ok(text) = std::fs::read_to_string(pid_file)
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the escaped child never started");
}

/// Whether `pid` is a live process. A killed one stays a zombie until its parent reaps it, which `ps` shows as state `Z`.
#[cfg(unix)]
pub fn process_alive(pid: i32) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&out.stdout);
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

/// Polls for the process to be gone (up to ten seconds) and kills it before failing, so a failed test leaves nothing behind.
#[cfg(unix)]
pub async fn assert_process_reaped(pid: i32, how: &str) {
    for _ in 0..500 {
        if !process_alive(pid) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // SAFETY: the test's own sleeper.
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
    panic!("a descendant survived {how}");
}

/// Runs a shell probe whose command line and environment carry `hunter2`, in its own process
/// group so the shell and its `sleep` child can be killed together. Killing only the shell leaves
/// the `sleep` orphaned, which nextest reports as a leaked test process.
#[cfg(unix)]
pub fn spawn_proof_probe() -> std::process::Child {
    use std::os::unix::process::CommandExt;
    std::process::Command::new("/bin/sh")
        .args(["-c", "sleep 60; true", "orbyn-proof-probe-hunter2"])
        .env("ORBYN_PROOF_PROBE", "hunter2")
        .process_group(0)
        .spawn()
        .unwrap()
}

/// Kills the proof probe's whole process group and reaps its shell, waiting until the group is
/// gone so no `sleep` child outlives the test.
#[cfg(unix)]
pub fn stop_proof_probe(mut probe: std::process::Child) {
    let group = -(probe.id() as i32);
    // SAFETY: the probe's own process group, created by `spawn_proof_probe`.
    unsafe {
        libc::kill(group, libc::SIGKILL);
    }
    let _ = probe.wait();
    for _ in 0..250 {
        if unsafe { libc::kill(group, 0) } != 0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the proof probe's process group survived its kill");
}

/// Whether `pid` is a live process, from the task list Windows keeps for all users.
#[cfg(windows)]
pub fn process_alive(pid: u32) -> bool {
    let output = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .unwrap();
    // A failed query is not evidence of a dead process: it must fail the caller, not read as
    // "gone" and let the reaping assertion pass.
    assert!(
        output.status.success(),
        "tasklist failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
}

/// Polls for the process to be gone (up to ten seconds) and kills it before failing, so a failed test leaves nothing behind.
#[cfg(windows)]
pub async fn assert_process_reaped(pid: u32, how: &str) {
    for _ in 0..500 {
        if !process_alive(pid) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    panic!("a descendant survived {how}");
}

/// Polls `check` immediately and then with exponential backoff (`1ms -> 2ms -> 4ms -> 8ms -> 15ms` cap)
/// until it returns `Some` or `timeout` elapses.
pub async fn poll_until<T, F>(timeout: std::time::Duration, mut check: F) -> Option<T>
where
    F: FnMut() -> Option<T>,
{
    poll_until_async(timeout, || std::future::ready(check())).await
}

/// Polls an async `check` immediately and then with exponential backoff (`1ms -> 2ms -> 4ms -> 8ms -> 15ms` cap)
/// until it returns `Some` or `timeout` elapses.
pub async fn poll_until_async<T, F, Fut>(timeout: std::time::Duration, mut check: F) -> Option<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    let mut delay = std::time::Duration::from_millis(1);
    let max_delay = std::time::Duration::from_millis(15);
    loop {
        if let Some(value) = check().await {
            return Some(value);
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        tokio::time::sleep(delay.min(remaining)).await;
        delay = (delay * 2).min(max_delay);
    }
}

#[tokio::test(start_paused = true)]
async fn poll_until_checks_immediately_and_respects_timeout() {
    let start = tokio::time::Instant::now();
    assert_eq!(
        poll_until(std::time::Duration::from_millis(100), || Some(42)).await,
        Some(42)
    );
    assert_eq!(start.elapsed(), std::time::Duration::ZERO);

    let mut attempts = 0;
    let found = poll_until_async(std::time::Duration::from_millis(50), || {
        attempts += 1;
        std::future::ready((attempts == 4).then_some("ok"))
    })
    .await;
    assert_eq!(found, Some("ok"));
    assert_eq!(attempts, 4);
    assert_eq!(start.elapsed(), std::time::Duration::from_millis(7));

    let before_miss = tokio::time::Instant::now();
    let missed: Option<()> = poll_until(std::time::Duration::from_millis(20), || None).await;
    assert_eq!(missed, None);
    assert_eq!(before_miss.elapsed(), std::time::Duration::from_millis(20));
}

/// A child that never returns is killed at the deadline and the failure names it, so a wedged git
/// call fails its test instead of stopping the suite. The child is the platform's own sleeper:
/// what is under test is the deadline, not git.
#[test]
fn a_command_that_never_returns_is_killed_and_the_failure_names_it() {
    #[cfg(windows)]
    let command = {
        let mut command = std::process::Command::new("ping");
        command.args(["-n", "60", "127.0.0.1"]);
        command
    };
    #[cfg(unix)]
    let command = {
        let mut command = std::process::Command::new("sh");
        command.args(["-c", "exec sleep 60"]);
        command
    };
    let started = std::time::Instant::now();
    let reason = output_within(command, std::time::Duration::from_millis(200))
        .expect_err("a child that outlives its deadline must fail");
    assert!(
        reason.contains("did not finish within 200ms") && reason.contains("killed it"),
        "{reason}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "the deadline did not stop the child promptly: {:?}",
        started.elapsed()
    );
}
