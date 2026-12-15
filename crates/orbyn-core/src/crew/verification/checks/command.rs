use std::path::Path;
use std::time::Instant;

use orbyn_contracts::CheckOutcome;
use tokio::process::Command;

use super::{Ran, Site, TIMEOUT, error, ran};

/// The reason a command that hit its deadline carries; a watch reads it to say `timed out`.
pub const RAN_OUT_OF_TIME: &str = "The check ran out of time and was stopped.";
/// The reason a command that printed more than a check may buffer carries; a watch reads it to say `printed too much`.
pub const TOO_MUCH_OUTPUT: &str = "The check printed too much output and was stopped.";
/// The first words of the reason a command that could not start carries; a watch reads them to say `could not start`.
pub const COULD_NOT_START: &str = "The check could not start:";
/// The most a diff-size count reads of an untracked file.

/// Runs one command line in `worktree`, as the answer key's command checks run: it passes on exit 0.
pub(crate) async fn run_line(run: &str, worktree: &Path, deadline: Instant) -> Ran {
    let site = Site {
        worktree,
        deadline,
        base: None,
    };
    run_command(run, 0, &site, Instant::now(), None).await
}

/// [`run_line`] with a bound on what the command may print on each stream: a command over it is stopped with its whole process
/// tree and answers an error whose reason is [`TOO_MUCH_OUTPUT`], so a periodic check cannot make the service buffer without limit.
pub(crate) async fn run_line_capped(
    run: &str,
    worktree: &Path,
    deadline: Instant,
    cap: usize,
) -> Ran {
    let site = Site {
        worktree,
        deadline,
        base: None,
    };
    run_command(run, 0, &site, Instant::now(), Some(cap)).await
}

pub(super) async fn run_command(
    run: &str,
    expect: u32,
    site: &Site<'_>,
    started: Instant,
    cap: Option<usize>,
) -> Ran {
    let cwd = site.worktree;
    let allowed = TIMEOUT.min(site.deadline.saturating_duration_since(Instant::now()));
    if allowed.is_zero() {
        return error(
            run.to_owned(),
            "The task's time budget ran out before this check could run.",
            started,
        );
    }
    let (program, args) = crate::host::terminal::shell_command(run);
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    crate::host::child_env::for_tool(command.as_std_mut());
    let output = async {
        let child = crate::host::process::ManagedChild::spawn(command)
            .map_err(|why| format!("{COULD_NOT_START} {}", why.public_message()))?;
        match cap {
            None => child
                .output()
                .await
                .map_err(|why| format!("{COULD_NOT_START} {}", why.public_message())),
            Some(cap) => match child.output_capped(cap, cap).await {
                Ok(done) => Ok(std::process::Output {
                    status: done.status,
                    stdout: done.stdout,
                    stderr: done.stderr,
                }),
                Err(crate::host::process::CappedOutputError::TooLarge) => {
                    Err(TOO_MUCH_OUTPUT.to_owned())
                }
                Err(crate::host::process::CappedOutputError::Io(why)) => {
                    Err(format!("{COULD_NOT_START} {why}"))
                }
            },
        }
    };
    let output = match tokio::time::timeout(allowed, output).await {
        Ok(Ok(output)) => output,
        Ok(Err(reason)) => {
            return error(run.to_owned(), &reason, started);
        }
        Err(_) => {
            return error(run.to_owned(), RAN_OUT_OF_TIME, started);
        }
    };
    let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
    let errors = String::from_utf8_lossy(&output.stderr);
    if !errors.is_empty() {
        log.push_str(&errors);
    }
    let code = output.status.code().and_then(|c| u32::try_from(c).ok());
    let passed = code == Some(expect);
    let mut result = ran(
        if passed {
            CheckOutcome::Pass
        } else {
            CheckOutcome::Fail
        },
        run.to_owned(),
        log,
        started,
    );
    result.exit_code = code;
    if !passed {
        result.names = failing_names(&result.log);
        let ended = code.map_or_else(
            || "was stopped by a signal".to_owned(),
            |c| format!("exited with {c}"),
        );
        result.reason = Some(format!(
            "The check {ended}, and it should exit with {expect}.\n{}",
            tail(&result.log, 1500)
        ));
    }
    result
}

fn failure_patterns() -> &'static [regex::Regex; 4] {
    static PATTERNS: std::sync::OnceLock<[regex::Regex; 4]> = std::sync::OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            r"(?m)^test (\S+) \.\.\. FAILED",
            r"(?m)^\s*--- FAIL: (\S+)",
            r"(?m)^\s*FAILED (\S+)",
            r"(?m)^\s*(?:\u{2715}|\u{2717}|\u{00d7}) (.+?)(?: \(\d+ ?ms\))?\s*$",
        ]
        .map(|p| regex::Regex::new(p).expect("a fixed pattern"))
    })
}

/// The names of the tests a log says failed, sorted and without repeats.
pub fn failing_names(log: &str) -> Vec<String> {
    let mut names: Vec<String> = failure_patterns()
        .iter()
        .flat_map(|p| p.captures_iter(log))
        .map(|c| c[1].to_owned())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The last `max_lines` lines of `text`, then at most `max_bytes` of UTF-8, never splitting a character: the watch's kept
/// output. A cut inside a line drops that line; the last line is kept whole when it is longer than the byte cap. The result is
/// trimmed at its end.
pub fn tail_lines_bytes(text: &str, max_lines: usize, max_bytes: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    let mut kept = lines[start..].join("\n");
    if kept.len() > max_bytes {
        let mut cut = kept.len() - max_bytes;
        while cut < kept.len() && !kept.is_char_boundary(cut) {
            cut += 1;
        }
        let cut = kept.split_off(cut);
        kept = match cut.split_once('\n') {
            Some((_, rest)) => rest.to_owned(),
            None => cut,
        };
    }
    kept.trim_end().to_owned()
}

/// The last `max` characters of `text`, cut at a line.
pub fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.trim().to_owned();
    }
    let cut: String = text.chars().skip(count - max).collect();
    let cut = cut.split_once('\n').map_or(cut.as_str(), |(_, rest)| rest);
    cut.trim().to_owned()
}
