use std::collections::BTreeSet;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::confine::Confinement;

/// Maximum total Landlock rule arguments before failing closed to avoid exceeding `ARG_MAX`.
const MAX_LANDLOCK_RULES: usize = 16_384;

/// Effective permission level for a filesystem path in the confinement tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    Deny,
    ReadOnly,
    ReadExec,
    ReadWrite,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LandlockRule {
    pub path: PathBuf,
    pub access: Access,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LandlockPlan {
    pub deny_net: bool,
    pub rules: Vec<LandlockRule>,
}

/// Computes the target access level for `path` under the layered confinement rules.
pub fn target_access(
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
    let is_proof = proof_secrets.is_some();
    for rw in &confinement.allow_write {
        if path.starts_with(rw) {
            access = if is_proof {
                Access::ReadOnly
            } else {
                Access::ReadWrite
            };
        }
    }
    if path.starts_with(&confinement.run_dir) {
        access = Access::ReadWrite;
    }
    if let Some(transcripts) = &confinement.transcripts {
        if path.starts_with(&transcripts.root) || path.starts_with(&transcripts.history) {
            access = Access::Deny;
        }
        if let (Some(session), Some(folder)) = (&transcripts.session, &transcripts.folder) {
            let jsonl = folder.join(format!("{session}.jsonl"));
            let dir = folder.join(session);
            if path.starts_with(&jsonl) || path.starts_with(&dir) {
                access = if is_proof {
                    Access::ReadOnly
                } else {
                    Access::ReadWrite
                };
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
pub fn build_landlock_plan(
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

pub(super) fn is_existing_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

pub(super) fn is_existing_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_mode_keeps_allow_write_and_transcript_session_read_only_and_uses_proof_refusal() {
        let dir = orbyn_util::testing::TempDir::new();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let data = base.join("data");
        let run_dir = data.join("runs/mine");
        let checkout = base.join("work/checkout");
        let secret_dir = base.join("home/.ssh");
        let projects = base.join("home/.claude/projects");
        let folder = projects.join(orbyn_util::util::primitives::project_folder_name(
            &checkout.to_string_lossy(),
        ));
        for d in [&run_dir, &checkout, &secret_dir, &folder.join("sess-1")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(folder.join("sess-1.jsonl"), "{}\n").unwrap();

        let rules = Confinement::new(&data, &run_dir, &[], &[&checkout])
            .unwrap()
            .with_claude_transcripts(&projects, Some("sess-1"), &checkout)
            .unwrap();
        let secrets = [secret_dir];

        assert_eq!(
            target_access(&rules.run_dir, &rules, Some(&secrets)),
            Access::ReadWrite
        );
        assert_eq!(
            target_access(&checkout, &rules, Some(&secrets)),
            Access::ReadOnly
        );
        assert_eq!(
            target_access(&folder.join("sess-1.jsonl"), &rules, Some(&secrets)),
            Access::ReadOnly
        );
        assert_eq!(
            target_access(&folder.join("sess-1"), &rules, Some(&secrets)),
            Access::ReadOnly
        );
        assert_eq!(target_access(&checkout, &rules, None), Access::ReadWrite);
        assert_eq!(
            target_access(&folder.join("sess-1.jsonl"), &rules, None),
            Access::ReadWrite
        );

        let mut command = crate::process::resolve("true").expect("true");
        let err = super::super::wrap_proof_with_probe(
            &rules,
            &mut command,
            secrets.to_vec(),
            Some(1),
            Some(Path::new("/bin/true")),
            None,
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("escape-check proof"), "{msg}");
        assert!(!msg.contains("Crew workers"), "{msg}");
    }
}
