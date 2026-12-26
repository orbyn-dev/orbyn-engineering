//! Names the source revision of this build for the triage playbook (`agents/triage.rs`), so its source link points at the exact
//! commit instead of the main branch.
//!
//! Order: an `ORBYN_SOURCE_REVISION` set in the build's environment wins and is passed on unchanged (a release sets it, and so
//! does anyone who needs a reproducible value). Otherwise the current commit is read from the local checkout with
//! `git rev-parse HEAD`, only when `git` runs and answers a 40-character hex id. A build outside a git checkout, without `git`,
//! with a repository that only encloses this workspace, or with any other answer names no revision and still builds. No network is used and nothing here can fail the build.

use std::path::Path;
use std::process::Command;

fn main() {
    // `orbyn-computer` links Swift libraries via `screencapturekit` on macOS;
    // dependency link-args do not propagate to downstream test/bin targets.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
    println!("cargo:rerun-if-env-changed=ORBYN_SOURCE_REVISION");
    if std::env::var_os("ORBYN_SOURCE_REVISION").is_some() {
        // `option_env!` reads the same variable, so nothing is re-exported.
        return;
    }
    if !own_checkout() {
        return;
    }
    if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]) {
        // Rebuild when the checked-out commit changes (a worktree's HEAD is not under `./.git`).
        println!("cargo:rerun-if-changed={head}");
    }
    // Committing on a branch updates its ref while HEAD still names the same branch.
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(path) = git(&["rev-parse", "--git-path", &branch])
    {
        watch_branch(Path::new(&path));
    }
    if let Some(revision) = git(&["rev-parse", "HEAD"]).filter(|rev| is_commit_id(rev)) {
        println!("cargo:rustc-env=ORBYN_SOURCE_REVISION={revision}");
    }
}

fn watch_branch(loose: &Path) {
    if loose.is_file() {
        println!("cargo:rerun-if-changed={}", loose.display());
        return;
    }
    // A missing input makes Cargo rebuild every time. A packed branch can change
    // in packed-refs, or its next commit can create a loose ref under refs/heads.
    if let Some(packed) = git(&["rev-parse", "--git-path", "packed-refs"])
        && Path::new(&packed).is_file()
    {
        println!("cargo:rerun-if-changed={packed}");
    }
    if let Some(refs) = git(&["rev-parse", "--git-path", "refs"])
        && let Some(parent) = loose
            .ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(&refs))
            .find(|dir| dir.is_dir())
    {
        println!("cargo:rerun-if-changed={}", parent.display());
    }
}

/// Whether the repository `git` finds is this workspace's own checkout and not one that merely encloses it (a copy of the
/// source inside some other repository would otherwise be stamped with that repository's commit).
fn own_checkout() -> bool {
    let (Some(top), Ok(manifest)) = (
        git(&["rev-parse", "--show-toplevel"]),
        std::env::var("CARGO_MANIFEST_DIR"),
    ) else {
        return false;
    };
    let workspace = std::path::Path::new(&manifest).join("../..");
    match (std::fs::canonicalize(top), std::fs::canonicalize(workspace)) {
        (Ok(top), Ok(workspace)) => top == workspace,
        _ => false,
    }
}

fn is_commit_id(text: &str) -> bool {
    text.len() == 40 && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// The trimmed first line `git` prints for `args`, run in this crate's directory; `None` for any failure.
fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_owned())
}
