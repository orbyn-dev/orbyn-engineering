use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::policy::{is_existing_dir, is_existing_file};
use crate::confine::Confinement;
use orbyn_util::error::{CoreError, Result};

fn bwrap_binary() -> Option<PathBuf> {
    crate::process::resolve("bwrap")
        .map(|resolved| resolved.program)
        .or_else(|| {
            let fixed = PathBuf::from("/usr/bin/bwrap");
            fixed.is_file().then_some(fixed)
        })
}

fn true_binary() -> Option<PathBuf> {
    crate::process::resolve("true")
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
    crate::child_env::for_tool(&mut command);
    match command.output() {
        Ok(output) if output.status.success() => Some(bwrap),
        _ => None,
    }
}

pub(super) fn bwrap_worker() -> Option<&'static PathBuf> {
    static CHECKED: OnceLock<Option<PathBuf>> = OnceLock::new();
    CHECKED
        .get_or_init(|| probe_bwrap_with(&["--bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]))
        .as_ref()
}

pub(super) fn bwrap_proof() -> Option<&'static PathBuf> {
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
pub fn bwrap_available() -> bool {
    bwrap_worker().is_some()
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
pub fn build_bwrap_args(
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
