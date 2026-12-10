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

use std::collections::BTreeSet;
use std::ffi::{CString, OsStr, OsString};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::secrets::{account_home, proof_secrets};
use super::{Confinement, ResolvedCommand};
use crate::error::{CoreError, Result};

const EXEC_MARKER: &str = "__orbyn_confine_exec";
const ARG_DENY_NET: &str = "--deny-net";
const ARG_REQ_RW: &str = "--req-rw";
const ARG_REQ_RX: &str = "--req-rx";
const ARG_REQ_RO: &str = "--req-ro";
const ARG_AMB_RW: &str = "--amb-rw";
const ARG_AMB_RX: &str = "--amb-rx";
const ARG_AMB_RO: &str = "--amb-ro";

/// Maximum total Landlock rule arguments before failing closed to avoid exceeding `ARG_MAX`.
const MAX_LANDLOCK_RULES: usize = 16_384;

// Linux Landlock UAPI constants (`include/uapi/linux/landlock.h`).
const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1 << 0;
const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;

const LANDLOCK_ACCESS_FS_EXECUTE: u64 = 1 << 0;
const LANDLOCK_ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
const LANDLOCK_ACCESS_FS_READ_FILE: u64 = 1 << 2;
const LANDLOCK_ACCESS_FS_READ_DIR: u64 = 1 << 3;
const LANDLOCK_ACCESS_FS_REMOVE_DIR: u64 = 1 << 4;
const LANDLOCK_ACCESS_FS_REMOVE_FILE: u64 = 1 << 5;
const LANDLOCK_ACCESS_FS_MAKE_CHAR: u64 = 1 << 6;
const LANDLOCK_ACCESS_FS_MAKE_DIR: u64 = 1 << 7;
const LANDLOCK_ACCESS_FS_MAKE_REG: u64 = 1 << 8;
const LANDLOCK_ACCESS_FS_MAKE_SOCK: u64 = 1 << 9;
const LANDLOCK_ACCESS_FS_MAKE_FIFO: u64 = 1 << 10;
const LANDLOCK_ACCESS_FS_MAKE_BLOCK: u64 = 1 << 11;
const LANDLOCK_ACCESS_FS_MAKE_SYM: u64 = 1 << 12;
const LANDLOCK_ACCESS_FS_REFER: u64 = 1 << 13;
const LANDLOCK_ACCESS_FS_TRUNCATE: u64 = 1 << 14;
const LANDLOCK_ACCESS_FS_IOCTL_DEV: u64 = 1 << 15;

const LANDLOCK_ACCESS_NET_BIND_TCP: u64 = 1 << 0;
const LANDLOCK_ACCESS_NET_CONNECT_TCP: u64 = 1 << 1;

const LANDLOCK_FILE_ACCESS_MASK: u64 = LANDLOCK_ACCESS_FS_EXECUTE
    | LANDLOCK_ACCESS_FS_WRITE_FILE
    | LANDLOCK_ACCESS_FS_READ_FILE
    | LANDLOCK_ACCESS_FS_TRUNCATE
    | LANDLOCK_ACCESS_FS_IOCTL_DEV;

#[repr(C)]
struct LandlockRulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
}

#[repr(C, packed)]
struct LandlockPathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

const _: () = assert!(std::mem::size_of::<LandlockPathBeneathAttr>() == 12);

/// Effective permission level for a filesystem path in the confinement tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Access {
    Deny,
    ReadOnly,
    ReadExec,
    ReadWrite,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LandlockRule {
    pub path: PathBuf,
    pub access: Access,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LandlockPlan {
    pub deny_net: bool,
    pub rules: Vec<LandlockRule>,
}

fn handled_access_fs(abi: u32) -> u64 {
    let mut mask = LANDLOCK_ACCESS_FS_EXECUTE
        | LANDLOCK_ACCESS_FS_WRITE_FILE
        | LANDLOCK_ACCESS_FS_READ_FILE
        | LANDLOCK_ACCESS_FS_READ_DIR
        | LANDLOCK_ACCESS_FS_REMOVE_DIR
        | LANDLOCK_ACCESS_FS_REMOVE_FILE
        | LANDLOCK_ACCESS_FS_MAKE_CHAR
        | LANDLOCK_ACCESS_FS_MAKE_DIR
        | LANDLOCK_ACCESS_FS_MAKE_REG
        | LANDLOCK_ACCESS_FS_MAKE_SOCK
        | LANDLOCK_ACCESS_FS_MAKE_FIFO
        | LANDLOCK_ACCESS_FS_MAKE_BLOCK
        | LANDLOCK_ACCESS_FS_MAKE_SYM;
    if abi >= 2 {
        mask |= LANDLOCK_ACCESS_FS_REFER;
    }
    if abi >= 3 {
        mask |= LANDLOCK_ACCESS_FS_TRUNCATE;
    }
    if abi >= 5 {
        mask |= LANDLOCK_ACCESS_FS_IOCTL_DEV;
    }
    mask
}

fn access_mask(access: Access, abi: u32, is_dir: bool) -> u64 {
    let handled = handled_access_fs(abi);
    let raw = match access {
        Access::Deny => 0,
        Access::ReadOnly => LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR,
        Access::ReadExec => {
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR
        }
        Access::ReadWrite => handled,
    };
    let mut allowed = raw & handled;
    if !is_dir {
        allowed &= LANDLOCK_FILE_ACCESS_MASK;
    }
    allowed
}

/// Probes the running Linux kernel for the supported Landlock ABI version (1..=N), or `None`
/// if Landlock is disabled or unsupported.
pub(crate) fn landlock_abi() -> Option<u32> {
    static ABI: OnceLock<Option<u32>> = OnceLock::new();
    *ABI.get_or_init(probe_landlock_abi)
}

fn probe_landlock_abi() -> Option<u32> {
    // SAFETY: `landlock_create_ruleset(NULL, 0, LANDLOCK_CREATE_RULESET_VERSION)` is a read-only
    // kernel version query that takes no pointers and returns either the ABI version >= 1 or -1.
    let ret = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<u8>(),
            0usize,
            libc::c_ulong::from(LANDLOCK_CREATE_RULESET_VERSION),
        )
    };
    u32::try_from(ret).ok().filter(|&v| v >= 1)
}

fn bwrap_binary() -> Option<PathBuf> {
    crate::host::process::resolve("bwrap")
        .map(|resolved| resolved.program)
        .or_else(|| {
            let fixed = PathBuf::from("/usr/bin/bwrap");
            fixed.is_file().then_some(fixed)
        })
}

fn true_binary() -> Option<PathBuf> {
    crate::host::process::resolve("true")
        .map(|resolved| resolved.program)
        .or_else(|| {
            ["/bin/true", "/usr/bin/true"]
                .into_iter()
                .map(PathBuf::from)
                .find(|path| path.is_file())
        })
}

fn probe_bwrap_with(args: &[&str]) -> Option<PathBuf> {
    let bwrap = bwrap_binary()?;
    let true_bin = true_binary()?;
    let mut command = std::process::Command::new(&bwrap);
    command.args(args).arg(&true_bin);
    crate::host::child_env::for_tool(&mut command);
    match command.output() {
        Ok(output) if output.status.success() => Some(bwrap),
        _ => None,
    }
}

fn bwrap_worker() -> Option<&'static PathBuf> {
    static CHECKED: OnceLock<Option<PathBuf>> = OnceLock::new();
    CHECKED
        .get_or_init(|| probe_bwrap_with(&["--bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]))
        .as_ref()
}

fn bwrap_proof() -> Option<&'static PathBuf> {
    static CHECKED: OnceLock<Option<PathBuf>> = OnceLock::new();
    CHECKED
        .get_or_init(|| {
            probe_bwrap_with(&[
                "--ro-bind",
                "/",
                "/",
                "--dev",
                "/dev",
                "--proc",
                "/proc",
                "--unshare-net",
                "--unshare-pid",
            ])
        })
        .as_ref()
}

/// Whether `bwrap` can create user-namespace sandboxes on this machine.
pub(crate) fn bwrap_available() -> bool {
    bwrap_worker().is_some()
}

/// Resolves the helper binary that handles `EXEC_MARKER` before `exec`ing the target command.
pub(crate) fn resolve_helper_bin() -> Option<PathBuf> {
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

pub(crate) fn unavailable_with(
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

pub(crate) fn proof_unavailable_with(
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
    let bwrap = bwrap_worker().map(PathBuf::as_path);
    unavailable_with(abi, helper.as_deref(), bwrap)
}

pub fn proof_unavailable() -> Option<String> {
    let secrets = proof_secrets(std::env::var_os("HOME"), account_home());
    let abi = landlock_abi();
    let helper = resolve_helper_bin();
    let bwrap = bwrap_proof().map(PathBuf::as_path);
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
    if let Some(bwrap) = bwrap_worker() {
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
        account_home(),
    )
}

pub(super) fn wrap_proof_at(
    confinement: &Confinement,
    command: &mut ResolvedCommand,
    home: Option<OsString>,
    account: Option<PathBuf>,
) -> Result<()> {
    let secrets = proof_secrets(home, account)?;
    if let Some(reason) = unavailable() {
        return Err(CoreError::EngineUnavailable(reason));
    }
    let abi = landlock_abi();
    let helper = resolve_helper_bin();
    if abi.is_some_and(|version| version >= 4)
        && let Some(helper) = helper.as_deref()
        && let Ok(plan) = build_landlock_plan(confinement, Some(&secrets))
    {
        apply_landlock_plan(&plan, helper, command);
        return Ok(());
    }
    if let Some(bwrap) = bwrap_proof() {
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
    prefix.push(EXEC_MARKER.into());
    if plan.deny_net {
        prefix.push(ARG_DENY_NET.into());
    }
    for rule in &plan.rules {
        let flag = match (rule.required, rule.access) {
            (true, Access::ReadWrite) => ARG_REQ_RW,
            (true, Access::ReadExec) => ARG_REQ_RX,
            (true, Access::ReadOnly) => ARG_REQ_RO,
            (false, Access::ReadWrite) => ARG_AMB_RW,
            (false, Access::ReadExec) => ARG_AMB_RX,
            (false, Access::ReadOnly) => ARG_AMB_RO,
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

/// Computes the target access level for `path` under the layered confinement rules.
pub(crate) fn target_access(
    path: &Path,
    confinement: &Confinement,
    proof_secrets: Option<&[PathBuf]>,
) -> Access {
    let mut access = if proof_secrets.is_some() {
        Access::ReadExec
    } else {
        Access::ReadWrite
    };
    if path.starts_with(&confinement.data) {
        access = Access::Deny;
    }
    for ro in &confinement.allow_read {
        if path.starts_with(ro) {
            access = Access::ReadOnly;
        }
    }
    for ex in &confinement.allow_exec {
        if path.starts_with(ex) {
            access = Access::ReadExec;
        }
    }
    for rw in std::iter::once(&confinement.run_dir).chain(&confinement.allow_write) {
        if path.starts_with(rw) {
            access = Access::ReadWrite;
        }
    }
    if let Some(transcripts) = &confinement.transcripts {
        if path.starts_with(&transcripts.root) || path.starts_with(&transcripts.history) {
            access = Access::Deny;
        }
        if let (Some(session), Some(folder)) = (&transcripts.session, &transcripts.folder) {
            let jsonl = folder.join(format!("{session}.jsonl"));
            let dir = folder.join(session);
            if path.starts_with(&jsonl) || path.starts_with(&dir) {
                access = Access::ReadWrite;
            }
        }
    }
    for closed in &confinement.closed {
        if path.starts_with(closed) {
            access = Access::Deny;
        }
    }
    for ro in &confinement.read_only {
        if path.starts_with(ro) {
            access = access.min(Access::ReadExec);
        }
    }
    if let Some(secrets) = proof_secrets {
        for secret in secrets {
            if path.starts_with(secret) {
                access = Access::Deny;
            }
        }
        if path == Path::new("/dev/null") {
            access = Access::ReadWrite;
        }
    }
    access
}

/// Checks whether Landlock can enforce `confinement` without loosening any rule.
fn check_landlock_expressible(
    confinement: &Confinement,
    proof_secrets: Option<&[PathBuf]>,
) -> std::result::Result<(), &'static str> {
    if let Some(transcripts) = &confinement.transcripts
        && let Some(session) = &transcripts.session
    {
        if transcripts.fresh {
            return Err("Landlock cannot isolate a fresh Claude session before its files exist");
        }
        let Some(folder) = &transcripts.folder else {
            return Err("Landlock requires a known project folder for session isolation");
        };
        let jsonl = folder.join(format!("{session}.jsonl"));
        let dir = folder.join(session);
        if !is_existing_dir(folder) || !is_existing_file(&jsonl) || !is_existing_dir(&dir) {
            return Err("Landlock requires existing session files for transcript isolation");
        }
    }

    if proof_secrets.is_none() {
        for ro in &confinement.read_only {
            let already_non_writable = confinement
                .allow_read
                .iter()
                .chain(&confinement.allow_exec)
                .any(|base| ro.starts_with(base))
                && !std::iter::once(&confinement.run_dir)
                    .chain(&confinement.allow_write)
                    .any(|base| ro.starts_with(base));
            if already_non_writable {
                continue;
            }
            match std::fs::symlink_metadata(ro) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => {
                    return Err(
                        "Landlock cannot protect a read-only regular file or symlink inside a writable directory",
                    );
                }
                Err(_) => {
                    return Err(
                        "Landlock cannot protect a nonexistent read-only path inside a writable directory",
                    );
                }
            }
        }
    }
    Ok(())
}

/// Builds a Landlock allowlist plan by subtracting denied subtrees from `/` and adding allowed
/// subtrees back.
pub(crate) fn build_landlock_plan(
    confinement: &Confinement,
    proof_secrets: Option<&[PathBuf]>,
) -> std::result::Result<LandlockPlan, &'static str> {
    check_landlock_expressible(confinement, proof_secrets)?;
    let special = collect_special_paths(confinement, proof_secrets);
    let mut rules = Vec::new();
    descend_tree(
        Path::new("/"),
        confinement,
        proof_secrets,
        &special,
        false,
        &mut rules,
    )?;
    if rules.len() > MAX_LANDLOCK_RULES {
        return Err("Landlock plan exceeded the maximum rule count");
    }
    Ok(LandlockPlan {
        deny_net: proof_secrets.is_some(),
        rules,
    })
}

fn collect_special_paths(
    confinement: &Confinement,
    proof_secrets: Option<&[PathBuf]>,
) -> Vec<PathBuf> {
    let mut paths: BTreeSet<PathBuf> = BTreeSet::new();
    paths.insert(confinement.data.clone());
    paths.insert(confinement.run_dir.clone());
    for path in confinement
        .allow_read
        .iter()
        .chain(&confinement.allow_exec)
        .chain(&confinement.allow_write)
        .chain(&confinement.closed)
        .chain(&confinement.read_only)
    {
        paths.insert(path.clone());
    }
    if let Some(transcripts) = &confinement.transcripts {
        paths.insert(transcripts.root.clone());
        paths.insert(transcripts.history.clone());
        if let (Some(session), Some(folder)) = (&transcripts.session, &transcripts.folder) {
            paths.insert(folder.join(format!("{session}.jsonl")));
            paths.insert(folder.join(session));
        }
    }
    if let Some(secrets) = proof_secrets {
        for secret in secrets {
            paths.insert(secret.clone());
        }
        paths.insert(PathBuf::from("/proc"));
        paths.insert(PathBuf::from("/dev/null"));
    }
    paths.into_iter().collect()
}

fn is_required_allowance(path: &Path, confinement: &Confinement) -> bool {
    if path == confinement.run_dir
        || confinement.allow_read.iter().any(|p| p == path)
        || confinement.allow_exec.iter().any(|p| p == path)
        || confinement.allow_write.iter().any(|p| p == path)
        || confinement.read_only.iter().any(|p| p == path)
    {
        return true;
    }
    if let Some(transcripts) = &confinement.transcripts
        && let (Some(session), Some(folder)) = (&transcripts.session, &transcripts.folder)
    {
        return path == folder.join(format!("{session}.jsonl")) || path == folder.join(session);
    }
    false
}

fn descend_tree(
    dir: &Path,
    confinement: &Confinement,
    proof_secrets: Option<&[PathBuf]>,
    special: &[PathBuf],
    inside_explicit: bool,
    rules: &mut Vec<LandlockRule>,
) -> std::result::Result<(), &'static str> {
    if rules.len() > MAX_LANDLOCK_RULES {
        return Err("Landlock plan exceeded the maximum rule count");
    }
    let my_access = target_access(dir, confinement, proof_secrets);
    let required = inside_explicit
        || is_required_allowance(dir, confinement)
        || (proof_secrets.is_some() && dir == Path::new("/dev/null"));

    // For escape-check proofs, `/proc` excludes numeric PID directories so other processes'
    // command lines and environments cannot be inspected.
    if proof_secrets.is_some() && dir == Path::new("/proc") {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Err("could not read /proc while building Landlock proof plan");
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                continue;
            }
            let name = entry.file_name();
            let bytes = name.as_bytes();
            if !bytes.is_empty() && bytes.iter().all(u8::is_ascii_digit) {
                continue;
            }
            rules.push(LandlockRule {
                path: entry.path(),
                access: Access::ReadExec,
                required: false,
            });
        }
        return Ok(());
    }

    let strict_children: Vec<&PathBuf> = special
        .iter()
        .filter(|path| path.starts_with(dir) && path.as_path() != dir)
        .collect();
    let has_tighter_child = strict_children
        .iter()
        .any(|child| target_access(child, confinement, proof_secrets) < my_access);
    let has_broader_child = strict_children
        .iter()
        .any(|child| target_access(child, confinement, proof_secrets) > my_access);

    if my_access == Access::Deny {
        if has_broader_child {
            // Only enter explicitly allowed subtrees inside a denied root (such as `run_dir`
            // inside `data` or `own` inside `transcripts.root`) without listing `dir`.
            let minimal = minimal_prefixes(&strict_children, |child| {
                target_access(child, confinement, proof_secrets) > Access::Deny
            });
            for child in minimal {
                descend_tree(child, confinement, proof_secrets, special, true, rules)?;
            }
        }
        return Ok(());
    }

    if !has_tighter_child {
        rules.push(LandlockRule {
            path: dir.to_path_buf(),
            access: my_access,
            required,
        });
        if has_broader_child {
            let minimal = minimal_prefixes(&strict_children, |child| {
                target_access(child, confinement, proof_secrets) > my_access
            });
            for child in minimal {
                descend_tree(child, confinement, proof_secrets, special, true, rules)?;
            }
        }
        return Ok(());
    }

    // `dir` contains a stricter override (e.g. `data` inside `/`, or `read_only` dir inside
    // `checkout`), so we cannot emit a rule on `dir` itself; grant sibling entries instead.
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Err("could not list ancestor directory while building Landlock plan");
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
            continue;
        }
        descend_tree(
            &entry.path(),
            confinement,
            proof_secrets,
            special,
            inside_explicit,
            rules,
        )?;
    }
    Ok(())
}

fn minimal_prefixes<'a>(
    candidates: &[&'a PathBuf],
    predicate: impl Fn(&Path) -> bool,
) -> Vec<&'a Path> {
    let mut selected: Vec<&'a Path> = Vec::new();
    for &candidate in candidates {
        if !predicate(candidate) {
            continue;
        }
        if selected
            .iter()
            .any(|existing| candidate.starts_with(existing))
        {
            continue;
        }
        selected.retain(|existing| !existing.starts_with(candidate));
        selected.push(candidate.as_path());
    }
    selected
}

fn is_existing_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn is_existing_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

fn ensure_denied_sentinel(data: &Path) -> Result<PathBuf> {
    let sentinel = data.join(".confine-denied");
    match std::fs::symlink_metadata(&sentinel) {
        Ok(meta) if meta.is_file() => return Ok(sentinel),
        Ok(_) => {
            return Err(CoreError::EngineUnavailable(format!(
                "A crew worker could not be restricted: {} is not a regular file.",
                sentinel.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(CoreError::EngineUnavailable(format!(
                "A crew worker could not be restricted: {} ({error}).",
                sentinel.display()
            )));
        }
    }
    let result = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o000)
        .open(&sentinel);
    match result {
        Ok(_) => Ok(sentinel),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if is_existing_file(&sentinel) {
                Ok(sentinel)
            } else {
                Err(CoreError::EngineUnavailable(format!(
                    "A crew worker could not be restricted: {} could not be prepared.",
                    sentinel.display()
                )))
            }
        }
        Err(error) => Err(CoreError::EngineUnavailable(format!(
            "A crew worker could not be restricted: {} could not be created ({error}).",
            sentinel.display()
        ))),
    }
}

/// Builds the `bwrap` argument list up to (but not including) `-- <program>`.
///
/// Bind-mounts existing files and directories read-only (`read_only`, `closed`,
/// `transcripts.history`) and masks existing paths; nonexistent paths (such as absent
/// `.git/config.worktree` or `~/.gitconfig`) and symlink swaps inside writable directories cannot
/// be phantom-denied via mount binds under `bwrap`, and `fresh: true` Claude sessions run against
/// an ephemeral `tmpfs` project directory rather than the host `~/.claude/projects`.
pub(crate) fn build_bwrap_args(
    confinement: &Confinement,
    proof_secrets: Option<&[PathBuf]>,
) -> Result<Vec<OsString>> {
    let is_proof = proof_secrets.is_some();
    let mut args: Vec<OsString> = Vec::new();
    let push = |args: &mut Vec<OsString>, items: &[&OsStr]| {
        for item in items {
            args.push((*item).to_os_string());
        }
    };

    if is_proof {
        push(
            &mut args,
            &[OsStr::new("--ro-bind"), OsStr::new("/"), OsStr::new("/")],
        );
    } else {
        push(
            &mut args,
            &[OsStr::new("--bind"), OsStr::new("/"), OsStr::new("/")],
        );
    }
    push(
        &mut args,
        &[
            OsStr::new("--dev"),
            OsStr::new("/dev"),
            OsStr::new("--proc"),
            OsStr::new("/proc"),
        ],
    );
    if is_proof {
        push(
            &mut args,
            &[OsStr::new("--unshare-net"), OsStr::new("--unshare-pid")],
        );
    }

    // Check whether a mode-0000 sentinel file is needed for masking any existing regular file.
    let needs_sentinel = confinement
        .transcripts
        .as_ref()
        .is_some_and(|t| is_existing_file(&t.history))
        || confinement.closed.iter().any(|path| is_existing_file(path))
        || proof_secrets.is_some_and(|secrets| secrets.iter().any(|path| is_existing_file(path)));
    let sentinel = if needs_sentinel {
        Some(ensure_denied_sentinel(&confinement.data)?)
    } else {
        None
    };

    // Protect ancestor directories of protected paths from rename/removal in normal worker mode.
    if !is_proof {
        let mut ancestors: BTreeSet<PathBuf> = BTreeSet::new();
        let roots = std::iter::once(&confinement.data)
            .chain(confinement.transcripts.iter().map(|t| &t.root))
            .chain(confinement.closed.iter())
            .chain(confinement.read_only.iter());
        for root in roots {
            for ancestor in root.ancestors().skip(1) {
                if ancestor.components().count() < 3 {
                    continue;
                }
                if ancestor.starts_with("/dev")
                    || ancestor.starts_with("/proc")
                    || ancestor.starts_with("/sys")
                    || ancestor.starts_with("/run")
                {
                    continue;
                }
                let inside_protected = ancestor.starts_with(&confinement.data)
                    || confinement
                        .transcripts
                        .as_ref()
                        .is_some_and(|t| ancestor.starts_with(&t.root))
                    || confinement.closed.iter().any(|c| ancestor.starts_with(c))
                    || confinement
                        .read_only
                        .iter()
                        .any(|ro| ancestor.starts_with(ro))
                    || confinement
                        .allow_write
                        .iter()
                        .any(|w| ancestor.starts_with(w));
                if !inside_protected && is_existing_dir(ancestor) {
                    ancestors.insert(ancestor.to_path_buf());
                }
            }
        }
        let mut ordered: Vec<PathBuf> = ancestors.into_iter().collect();
        ordered.sort_by_key(|path| (path.components().count(), path.clone()));
        for anc in ordered {
            push(
                &mut args,
                &[OsStr::new("--bind"), anc.as_os_str(), anc.as_os_str()],
            );
        }
    }

    // Mask `data` with a non-listable, non-writable directory and re-bind its allowances.
    push(
        &mut args,
        &[
            OsStr::new("--perms"),
            OsStr::new("0111"),
            OsStr::new("--tmpfs"),
            confinement.data.as_os_str(),
        ],
    );
    let mut allowances: Vec<(PathBuf, bool)> = Vec::new();
    for path in &confinement.allow_read {
        allowances.push((path.clone(), false));
    }
    for path in &confinement.allow_exec {
        allowances.push((path.clone(), false));
    }
    for path in std::iter::once(&confinement.run_dir).chain(&confinement.allow_write) {
        allowances.push((path.clone(), true));
    }
    let mut intermediates: BTreeSet<PathBuf> = BTreeSet::new();
    for (path, _) in &allowances {
        for ancestor in path.ancestors().skip(1) {
            if ancestor.starts_with(&confinement.data) && ancestor != confinement.data {
                intermediates.insert(ancestor.to_path_buf());
            }
        }
    }
    // Remove paths that are themselves allowances so `--bind` mounts cleanly on top.
    for (path, _) in &allowances {
        intermediates.remove(path);
    }
    let mut ordered_inter: Vec<PathBuf> = intermediates.into_iter().collect();
    ordered_inter.sort_by_key(|path| (path.components().count(), path.clone()));
    for dir in ordered_inter {
        push(
            &mut args,
            &[
                OsStr::new("--perms"),
                OsStr::new("0111"),
                OsStr::new("--dir"),
                dir.as_os_str(),
            ],
        );
    }
    allowances.sort_by(|(pa, wa), (pb, wb)| {
        pa.components()
            .count()
            .cmp(&pb.components().count())
            .then_with(|| wa.cmp(wb))
            .then_with(|| pa.cmp(pb))
    });
    allowances.dedup();
    for (path, writable) in &allowances {
        let effective_rw = *writable && (!is_proof || path == &confinement.run_dir);
        let flag = if effective_rw { "--bind" } else { "--ro-bind" };
        push(
            &mut args,
            &[OsStr::new(flag), path.as_os_str(), path.as_os_str()],
        );
    }

    // Transcripts isolation.
    if let Some(transcripts) = &confinement.transcripts {
        if transcripts.session.is_none() {
            if is_existing_dir(&transcripts.root) {
                push(
                    &mut args,
                    &[
                        OsStr::new("--perms"),
                        OsStr::new("0000"),
                        OsStr::new("--tmpfs"),
                        transcripts.root.as_os_str(),
                    ],
                );
            }
        } else if is_existing_dir(&transcripts.root) {
            push(
                &mut args,
                &[
                    OsStr::new("--perms"),
                    OsStr::new("0111"),
                    OsStr::new("--tmpfs"),
                    transcripts.root.as_os_str(),
                ],
            );
            if let Some(folder) = &transcripts.folder {
                let perms = if transcripts.fresh { "0700" } else { "0111" };
                push(
                    &mut args,
                    &[
                        OsStr::new("--perms"),
                        OsStr::new(perms),
                        OsStr::new("--dir"),
                        folder.as_os_str(),
                    ],
                );
                if !transcripts.fresh
                    && let Some(session) = &transcripts.session
                {
                    let flag = if is_proof { "--ro-bind" } else { "--bind" };
                    for candidate in [
                        folder.join(format!("{session}.jsonl")),
                        folder.join(session),
                    ] {
                        if std::fs::symlink_metadata(&candidate)
                            .is_ok_and(|meta| !meta.file_type().is_symlink())
                        {
                            push(
                                &mut args,
                                &[
                                    OsStr::new(flag),
                                    candidate.as_os_str(),
                                    candidate.as_os_str(),
                                ],
                            );
                        }
                    }
                }
            }
        }
        if is_existing_file(&transcripts.history)
            && let Some(sentinel) = &sentinel
        {
            push(
                &mut args,
                &[
                    OsStr::new("--ro-bind"),
                    sentinel.as_os_str(),
                    transcripts.history.as_os_str(),
                ],
            );
        }
    }

    // Closed folders/files.
    let mut closed = confinement.closed.clone();
    closed.sort_by_key(|path| (path.components().count(), path.clone()));
    closed.dedup();
    for path in &closed {
        if is_existing_dir(path) {
            push(
                &mut args,
                &[
                    OsStr::new("--perms"),
                    OsStr::new("0000"),
                    OsStr::new("--tmpfs"),
                    path.as_os_str(),
                ],
            );
        } else if is_existing_file(path)
            && let Some(sentinel) = &sentinel
        {
            push(
                &mut args,
                &[
                    OsStr::new("--ro-bind"),
                    sentinel.as_os_str(),
                    path.as_os_str(),
                ],
            );
        }
    }

    // Read-only paths inside writable trees (only needed in normal worker mode; proof already
    // mounted `/` read-only).
    if !is_proof {
        let mut ro_ancestors: BTreeSet<PathBuf> = BTreeSet::new();
        for ro in &confinement.read_only {
            for ancestor in ro.ancestors().skip(1) {
                let inside_rw = confinement
                    .allow_write
                    .iter()
                    .any(|w| ancestor.starts_with(w) && ancestor != w.as_path());
                let covered_by_ro = confinement
                    .read_only
                    .iter()
                    .any(|other| ancestor.starts_with(other));
                if inside_rw && !covered_by_ro && is_existing_dir(ancestor) {
                    ro_ancestors.insert(ancestor.to_path_buf());
                }
            }
        }
        let mut ordered_ro_anc: Vec<PathBuf> = ro_ancestors.into_iter().collect();
        ordered_ro_anc.sort_by_key(|path| (path.components().count(), path.clone()));
        for anc in ordered_ro_anc {
            push(
                &mut args,
                &[OsStr::new("--bind"), anc.as_os_str(), anc.as_os_str()],
            );
        }

        let mut ro_paths = confinement.read_only.clone();
        ro_paths.sort_by_key(|path| (path.components().count(), path.clone()));
        ro_paths.dedup();
        for path in &ro_paths {
            if std::fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_symlink()) {
                push(
                    &mut args,
                    &[OsStr::new("--ro-bind"), path.as_os_str(), path.as_os_str()],
                );
            }
        }
    }

    // Escape-check proof secrets.
    if let Some(secrets) = proof_secrets {
        let mut sorted_secrets = secrets.to_vec();
        sorted_secrets.sort_by_key(|path| (path.components().count(), path.clone()));
        sorted_secrets.dedup();
        for secret in &sorted_secrets {
            if is_existing_dir(secret) {
                push(
                    &mut args,
                    &[
                        OsStr::new("--perms"),
                        OsStr::new("0000"),
                        OsStr::new("--tmpfs"),
                        secret.as_os_str(),
                    ],
                );
            } else if is_existing_file(secret)
                && let Some(sentinel) = &sentinel
            {
                push(
                    &mut args,
                    &[
                        OsStr::new("--ro-bind"),
                        sentinel.as_os_str(),
                        secret.as_os_str(),
                    ],
                );
            }
        }
    }

    Ok(args)
}

/// Entry point invoked at the very top of `orbynd` / `orbyn-confine` `main()` before any Tokio
/// threads are spawned.
///
/// When argv starts with `[_, "__orbyn_confine_exec", ...]`, parses the Landlock policy, applies
/// `PR_SET_NO_NEW_PRIVS` and `landlock_restrict_self`, and replaces the current process with the
/// wrapped command via `execvp`. Never returns on `EXEC_MARKER` (on any error, exits non-zero
/// rather than running unconfined).
pub fn maybe_exec_confined_from_args() {
    let mut args = std::env::args_os();
    let _self_exe = args.next();
    if args.next().as_deref() != Some(OsStr::new(EXEC_MARKER)) {
        return;
    }
    if let Err(message) = run_confined_exec(args) {
        eprintln!("orbyn-confine: {message}");
        std::process::exit(126);
    }
}

fn run_confined_exec(mut args: impl Iterator<Item = OsString>) -> std::result::Result<(), String> {
    let mut deny_net = false;
    let mut rules: Vec<LandlockRule> = Vec::new();
    let mut target_program: Option<OsString> = None;

    while let Some(arg) = args.next() {
        if arg == OsStr::new("--") {
            target_program = args.next();
            break;
        }
        if arg == OsStr::new(ARG_DENY_NET) {
            deny_net = true;
            continue;
        }
        let (required, access) = if arg == OsStr::new(ARG_REQ_RW) {
            (true, Access::ReadWrite)
        } else if arg == OsStr::new(ARG_REQ_RX) {
            (true, Access::ReadExec)
        } else if arg == OsStr::new(ARG_REQ_RO) {
            (true, Access::ReadOnly)
        } else if arg == OsStr::new(ARG_AMB_RW) {
            (false, Access::ReadWrite)
        } else if arg == OsStr::new(ARG_AMB_RX) {
            (false, Access::ReadExec)
        } else if arg == OsStr::new(ARG_AMB_RO) {
            (false, Access::ReadOnly)
        } else {
            return Err(format!(
                "unexpected confinement flag: {}",
                arg.to_string_lossy()
            ));
        };
        let path = args
            .next()
            .ok_or_else(|| "missing path after confinement flag".to_owned())?;
        rules.push(LandlockRule {
            path: PathBuf::from(path),
            access,
            required,
        });
    }

    let program = target_program.ok_or_else(|| "missing target command after --".to_owned())?;
    let target_args: Vec<OsString> = args.collect();

    apply_landlock_self(deny_net, &rules)?;

    exec_confined_target(&program, &target_args)
}

fn os_str_to_cstring(value: &OsStr, label: &str) -> std::result::Result<CString, String> {
    CString::new(value.as_bytes()).map_err(|_| format!("{label} contains interior NUL byte"))
}

fn exec_confined_target(
    program: &OsStr,
    target_args: &[OsString],
) -> std::result::Result<(), String> {
    let c_program = os_str_to_cstring(program, "target program")?;
    let mut c_args: Vec<CString> = Vec::with_capacity(1 + target_args.len());
    c_args.push(c_program.clone());
    for arg in target_args {
        c_args.push(os_str_to_cstring(arg, "target argument")?);
    }
    let mut argv: Vec<*const libc::c_char> = Vec::with_capacity(c_args.len() + 1);
    for arg in &c_args {
        argv.push(arg.as_ptr());
    }
    argv.push(std::ptr::null());

    // SAFETY: `c_program` and all entries in `c_args` are NUL-terminated and live across `execvp`,
    // and `argv` is NULL-terminated; environment was already scrubbed by the parent before exec.
    unsafe {
        libc::execvp(c_program.as_ptr(), argv.as_ptr());
    }
    let error = std::io::Error::last_os_error();
    Err(format!(
        "failed to exec {}: {error}",
        Path::new(program).display()
    ))
}

fn apply_landlock_self(deny_net: bool, rules: &[LandlockRule]) -> std::result::Result<(), String> {
    let abi =
        probe_landlock_abi().ok_or_else(|| "Landlock is unavailable on this kernel".to_owned())?;
    if deny_net && abi < 4 {
        return Err(format!(
            "Landlock ABI v{abi} does not support network restriction"
        ));
    }
    let attr = LandlockRulesetAttr {
        handled_access_fs: handled_access_fs(abi),
        handled_access_net: if deny_net {
            LANDLOCK_ACCESS_NET_BIND_TCP | LANDLOCK_ACCESS_NET_CONNECT_TCP
        } else {
            0
        },
    };
    let attr_size = if abi >= 4 {
        std::mem::size_of::<LandlockRulesetAttr>()
    } else {
        std::mem::size_of::<u64>()
    };
    // SAFETY: `attr` is initialized and `attr_size` matches the kernel ABI struct size.
    let raw_ruleset = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const attr,
            attr_size,
            0usize,
        )
    };
    if raw_ruleset < 0 {
        return Err(format!(
            "landlock_create_ruleset failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `raw_ruleset >= 0` is a newly created valid file descriptor.
    let ruleset = unsafe { OwnedFd::from_raw_fd(raw_ruleset as i32) };

    for rule in rules {
        add_landlock_path_rule(ruleset.as_fd(), rule, abi)?;
    }

    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes integer arguments and sets the calling thread attribute.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(format!(
            "prctl(PR_SET_NO_NEW_PRIVS) failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `ruleset` is a valid Landlock ruleset fd and flags is 0.
    if unsafe {
        libc::syscall(
            libc::SYS_landlock_restrict_self,
            ruleset.as_raw_fd(),
            0usize,
        )
    } != 0
    {
        return Err(format!(
            "landlock_restrict_self failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

fn add_landlock_path_rule(
    ruleset: BorrowedFd<'_>,
    rule: &LandlockRule,
    abi: u32,
) -> std::result::Result<(), String> {
    let c_path = CString::new(rule.path.as_os_str().as_bytes())
        .map_err(|_| format!("invalid path with NUL byte: {}", rule.path.display()))?;
    let flags = if rule.required {
        libc::O_PATH | libc::O_CLOEXEC
    } else {
        libc::O_PATH | libc::O_CLOEXEC | libc::O_NOFOLLOW
    };
    // SAFETY: `c_path` is a valid NUL-terminated string.
    let raw_fd = unsafe { libc::open(c_path.as_ptr(), flags) };
    if raw_fd < 0 {
        let error = std::io::Error::last_os_error();
        let errno = error.raw_os_error();
        if !rule.required
            && matches!(
                errno,
                Some(libc::ENOENT | libc::EACCES | libc::ELOOP | libc::ENOTDIR | libc::EPERM)
            )
        {
            return Ok(());
        }
        return Err(format!(
            "open({}, O_PATH) failed: {error}",
            rule.path.display()
        ));
    }
    // SAFETY: `raw_fd >= 0` is a newly opened valid file descriptor.
    let path_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    // SAFETY: `stat` is plain POD zero-initialized before `fstat`.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `path_fd` is a valid fd and `stat` is valid writable memory.
    if unsafe { libc::fstat(path_fd.as_raw_fd(), &raw mut stat) } != 0 {
        return Err(format!(
            "fstat({}) failed: {}",
            rule.path.display(),
            std::io::Error::last_os_error()
        ));
    }
    let file_type = stat.st_mode & libc::S_IFMT;
    if file_type == libc::S_IFLNK {
        if !rule.required {
            return Ok(());
        }
        return Err(format!(
            "required rule path {} is a symlink",
            rule.path.display()
        ));
    }
    let is_dir = file_type == libc::S_IFDIR;
    let allowed_access = access_mask(rule.access, abi, is_dir);
    if allowed_access == 0 {
        return Ok(());
    }
    let attr = LandlockPathBeneathAttr {
        allowed_access,
        parent_fd: path_fd.as_raw_fd(),
    };
    // SAFETY: `ruleset` and `attr.parent_fd` are valid fds and `attr` is initialized.
    let ret = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset.as_raw_fd(),
            libc::c_ulong::from(LANDLOCK_RULE_PATH_BENEATH),
            &raw const attr,
            0usize,
        )
    };
    if ret != 0 {
        let error = std::io::Error::last_os_error();
        if !rule.required
            && matches!(
                error.raw_os_error(),
                Some(libc::ENOENT | libc::EINVAL | libc::EBADF)
            )
        {
            return Ok(());
        }
        return Err(format!(
            "landlock_add_rule({}) failed: {error}",
            rule.path.display()
        ));
    }
    Ok(())
}

trait OwnedFdExt {
    fn as_fd(&self) -> BorrowedFd<'_>;
}

impl OwnedFdExt for OwnedFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        std::os::fd::AsFd::as_fd(self)
    }
}
