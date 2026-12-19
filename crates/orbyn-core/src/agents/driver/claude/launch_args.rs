//! Windows transport for the already resolved Claude CLI run arguments.
use std::ffi::{OsStr, OsString};

use super::{CoreError, Result, RunSpec, write_private};
use crate::host::process::ResolvedCommand;

/// Only transform the real launch. A warm key must still compare the context itself,
/// since the neutral run directory used when computing the key is always the same.
pub(super) fn prepare(
    command: &ResolvedCommand,
    mut args: Vec<OsString>,
    spec: &RunSpec,
    windows: bool,
) -> Result<Vec<OsString>> {
    if !windows {
        return Ok(args);
    }
    if spec.context.trim().is_empty() {
        check_windows_length(command, &args)?;
        return Ok(args);
    }
    let path = spec.run_dir.join("context.txt");
    let at = args
        .windows(2)
        .rposition(|pair| pair[0] == "--append-system-prompt" && pair[1] == spec.context.as_str())
        .ok_or_else(|| CoreError::Internal("Missing Claude system context argument".into()))?;
    args[at] = "--append-system-prompt-file".into();
    args[at + 1] = path.as_os_str().to_owned();
    check_windows_length(command, &args)?;
    // The same private folder as settings and MCP config, including for warm runs.
    write_private(&path, spec.context.as_bytes())?;
    Ok(args)
}

pub(super) fn check_windows_length(command: &ResolvedCommand, args: &[OsString]) -> Result<()> {
    // CreateProcessW counts the quoted executable, separating spaces and terminal NUL.
    let mut units = wide(command.program.as_os_str()).len() + 3;
    for arg in command.prefix.iter().chain(args) {
        units += 1 + quoted_len(arg);
    }
    if units > 32_767 {
        return Err(CoreError::EngineUnavailable(
            "Claude Code exceeds the Windows command line limit of 32,767 UTF-16 units. Shorten the library agent definitions or use shorter project and library paths.".into(),
        ));
    }
    Ok(())
}

/// Match std::process::Command's normal Windows argument quoting. A run of
/// backslashes doubles before a quote, including an inserted closing quote.
fn quoted_len(arg: &OsStr) -> usize {
    let chars = wide(arg);
    let quoted = chars.is_empty() || chars.iter().any(|&c| c == 32 || c == 9);
    let mut units = chars.len();
    let mut slashes = 0;
    for c in chars {
        if c == u16::from(b'\\') {
            slashes += 1;
        } else {
            if c == u16::from(b'"') {
                units += slashes + 1;
            }
            slashes = 0;
        }
    }
    if quoted { units + 2 + slashes } else { units }
}

#[cfg(windows)]
fn wide(arg: &OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    arg.encode_wide().collect()
}

// Allows exercising Windows transport on other test hosts.
#[cfg(not(windows))]
fn wide(arg: &OsStr) -> Vec<u16> {
    arg.to_string_lossy().encode_utf16().collect()
}
