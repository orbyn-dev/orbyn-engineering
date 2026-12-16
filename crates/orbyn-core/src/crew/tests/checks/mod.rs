mod accessibility;
mod budget;
mod http_probe;
mod page_evidence;
mod page_host;
mod page_runner_detail;
mod preview;
// The checks are shell commands (`touch`, `rm`, `sleep`, a loop), so these tests run where there is a POSIX shell.
#[cfg(unix)]
mod rerun;
mod task_checks;
mod unrun_kinds;
mod verify;
mod visual;
