//! Linux: crew worker and escape-check proof confinement using Landlock LSM and `bubblewrap` (`bwrap`).
//!
//! Policy selection is fail-closed (hard rule 7):
//! - Landlock is preferred when the kernel ABI supports every rule in [`Confinement`] (ABI >= 1
//!   for workers; ABI >= 4 for proofs with network restriction) and the confinement helper
//!   executable is available.
//! - When Landlock cannot express a rule losslessly — e.g. a read-only regular file or
//!   nonexistent path inside a writable directory, a `fresh` Claude session before its files
//!   exist, or a proof on a kernel older than Landlock ABI v4 — `bwrap` is used instead. Under
//!   `bwrap`, existing files and directories in `read_only`, `closed`, and `transcripts.history`
//!   are masked or bind-mounted read-only; unlike macOS `sandbox-exec`, Linux mount namespaces
//!   cannot phantom-deny nonexistent paths (such as an absent `.git/config.worktree` or
//!   `~/.gitconfig`) or block symlink swaps inside otherwise writable folders, and `fresh: true`
//!   Claude sessions receive an ephemeral `tmpfs` project folder so session writes do not hit the
//!   host `~/.claude/projects`.
//! - If neither Landlock nor `bwrap` can enforce every rule, wrapping fails with
//!   [`CoreError::EngineUnavailable`]; an unconfined process is never started.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::secrets::proof_secrets;
use super::{Confinement, ResolvedCommand};
use orbyn_util::error::{CoreError, Result};

mod bwrap;
mod landlock;
mod policy;

pub use bwrap::{build_bwrap_args, bwrap_available};
pub use landlock::{landlock_abi, maybe_exec_confined_from_args};
pub use policy::{Access, LandlockPlan, LandlockRule, build_landlock_plan, target_access};

/// Resolves the helper binary that handles `EXEC_MARKER` before `exec`ing the target command.
pub fn resolve_helper_bin() -> Option<PathBuf> {
    if let Some(compiled) = option_env!("CARGO_BIN_EXE_orbyn-confine") {
        let path = PathBuf::from(compiled);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let parent = exe.parent()?;
    let in_test_dir = parent.file_name() == Some(OsStr::new("deps"))
        || parent.file_name() == Some(OsStr::new("out"));
    if !in_test_dir
        && exe
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("orbynd") || name.starts_with("orbyn-confine"))
        && exe.is_file()
    {
        return Some(exe);
    }
    for dir in exe.ancestors().skip(1).take(6) {
        for name in ["orbyn-confine", "orbynd"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn unavailable_with(
    abi: Option<u32>,
    helper: Option<&Path>,
    bwrap: Option<&Path>,
) -> Option<String> {
    if (abi.is_some_and(|version| version >= 1) && helper.is_some()) || bwrap.is_some() {
        return None;
    }
    Some(
        "Crew workers could not start: neither Linux Landlock nor bubblewrap (bwrap) is available on this machine."
            .to_owned(),
    )
}

pub fn proof_unavailable_with(
    secrets: Result<Vec<PathBuf>>,
    abi: Option<u32>,
    helper: Option<&Path>,
    bwrap: Option<&Path>,
) -> Option<String> {
    if let Err(error) = secrets {
        return Some(error.to_string());
    }
    if (abi.is_some_and(|version| version >= 4) && helper.is_some()) || bwrap.is_some() {
        return None;
    }
    Some(
        "The escape-check proof cannot be restricted: neither Linux Landlock ABI v4+ nor bubblewrap (bwrap) is available on this machine."
            .to_owned(),
    )
}

pub fn unavailable() -> Option<String> {
    let abi = landlock_abi();
    let helper = resolve_helper_bin();
    let bwrap = bwrap::bwrap_worker().map(PathBuf::as_path);
    unavailable_with(abi, helper.as_deref(), bwrap)
}

pub fn proof_unavailable() -> Option<String> {
    let secrets = proof_secrets(std::env::var_os("HOME"), orbyn_util::util::account_home());
    let abi = landlock_abi();
    let helper = resolve_helper_bin();
    let bwrap = bwrap::bwrap_proof().map(PathBuf::as_path);
    proof_unavailable_with(secrets, abi, helper.as_deref(), bwrap)
}

pub fn wrap(confinement: &Confinement, command: &mut ResolvedCommand) -> Result<()> {
    if let Some(reason) = unavailable() {
        return Err(CoreError::EngineUnavailable(reason));
    }
    let abi = landlock_abi();
    let helper = resolve_helper_bin();
    if abi.is_some_and(|version| version >= 1)
        && let Some(helper) = helper.as_deref()
        && let Ok(plan) = build_landlock_plan(confinement, None)
    {
        apply_landlock_plan(&plan, helper, command);
        return Ok(());
    }
    if let Some(bwrap) = bwrap::bwrap_worker() {
        let args = build_bwrap_args(confinement, None)?;
        apply_bwrap(bwrap, args, command);
        return Ok(());
    }
    Err(CoreError::EngineUnavailable(
        "A crew worker could not be restricted: its rules require bubblewrap (bwrap), which is not available on this machine."
            .to_owned(),
    ))
}

pub fn wrap_proof(confinement: &Confinement, command: &mut ResolvedCommand) -> Result<()> {
    wrap_proof_at(
        confinement,
        command,
        std::env::var_os("HOME"),
        orbyn_util::util::account_home(),
    )
}

pub(super) fn wrap_proof_at(
    confinement: &Confinement,
    command: &mut ResolvedCommand,
    home: Option<OsString>,
    account: Option<PathBuf>,
) -> Result<()> {
    let secrets = proof_secrets(home, account)?;
    let abi = landlock_abi();
    let helper = resolve_helper_bin();
    let bwrap = bwrap::bwrap_proof();
    wrap_proof_with_probe(confinement, command, secrets, abi, helper.as_deref(), bwrap)
}

pub(super) fn wrap_proof_with_probe(
    confinement: &Confinement,
    command: &mut ResolvedCommand,
    secrets: Vec<PathBuf>,
    abi: Option<u32>,
    helper: Option<&Path>,
    bwrap: Option<&PathBuf>,
) -> Result<()> {
    if let Some(reason) = proof_unavailable_with(
        Ok(secrets.clone()),
        abi,
        helper,
        bwrap.map(PathBuf::as_path),
    ) {
        return Err(CoreError::EngineUnavailable(reason));
    }
    if abi.is_some_and(|version| version >= 4)
        && let Some(helper) = helper
        && let Ok(plan) = build_landlock_plan(confinement, Some(&secrets))
    {
        apply_landlock_plan(&plan, helper, command);
        return Ok(());
    }
    if let Some(bwrap) = bwrap {
        let args = build_bwrap_args(confinement, Some(&secrets))?;
        apply_bwrap(bwrap, args, command);
        return Ok(());
    }
    Err(CoreError::EngineUnavailable(
        "The escape-check proof cannot be restricted: neither Linux Landlock ABI v4+ nor bubblewrap (bwrap) is available on this machine."
            .to_owned(),
    ))
}

fn apply_landlock_plan(plan: &LandlockPlan, helper: &Path, command: &mut ResolvedCommand) {
    let mut prefix: Vec<OsString> = Vec::with_capacity(plan.rules.len() * 2 + 4);
    prefix.push(landlock::EXEC_MARKER.into());
    if plan.deny_net {
        prefix.push(landlock::ARG_DENY_NET.into());
    }
    for rule in &plan.rules {
        let flag = match (rule.required, rule.access) {
            (true, Access::ReadWrite) => landlock::ARG_REQ_RW,
            (true, Access::ReadExec) => landlock::ARG_REQ_RX,
            (true, Access::ReadOnly) => landlock::ARG_REQ_RO,
            (false, Access::ReadWrite) => landlock::ARG_AMB_RW,
            (false, Access::ReadExec) => landlock::ARG_AMB_RX,
            (false, Access::ReadOnly) => landlock::ARG_AMB_RO,
            (_, Access::Deny) => continue,
        };
        prefix.push(flag.into());
        prefix.push(rule.path.as_os_str().to_os_string());
    }
    prefix.push("--".into());
    prefix.push(std::mem::take(&mut command.program).into_os_string());
    prefix.append(&mut command.prefix);
    command.program = helper.to_path_buf();
    command.prefix = prefix;
}

fn apply_bwrap(bwrap: &Path, mut args: Vec<OsString>, command: &mut ResolvedCommand) {
    args.push("--".into());
    args.push(std::mem::take(&mut command.program).into_os_string());
    args.append(&mut command.prefix);
    command.program = bwrap.to_path_buf();
    command.prefix = args;
}
