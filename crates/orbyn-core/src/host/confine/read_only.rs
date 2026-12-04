//! The files a worker's own process may not write: the checkout's tracked files outside the brief's write files.
//!
//! The gate refuses a file-change tool that names a path outside the lease, but a shell command is not read, so `sed -i` or a
//! formatter could still rewrite any tracked file (#441). The brief's write files are known when the worker starts, and a lease
//! must lie inside them, so the tracked files outside them can be made unwritable for the whole process under the macOS profile.
//! A directory with nothing writable in it is denied whole, so a new file there is refused as well, and so is an untracked or ignored
//! file inside it (a `web/node_modules` under a folder the brief does not name): denying whole directories is what keeps the profile
//! short, and it is the safer side. A directory the brief only partly covers has its other tracked files denied one by one, so
//! untracked and ignored paths at the top (`target/`, `notes.txt`) and inside the covered folders stay writable. A new file outside
//! the lease in a partly covered folder is still left to the verifier's `file_scope`.
//!
//! The same list carries the files that make Git run a program (`git_control_paths`): a worker that could plant `.git/hooks/pre-commit`
//! or write `.git/config` (`alias`, `core.hooksPath`, `core.fsmonitor`, `core.sshCommand`) would have it run as the person, outside
//! the profile, the first time Orbyn runs `git commit`, a check or a merge in that checkout. They are closed in the checkout's real
//! Git folders, which for a linked worktree are the main checkout's `.git` and `.git/worktrees/<name>`. A worker still writes the
//! index, objects, refs, logs, `info/exclude` and the rest it needs; `git config` and `git remote` writes, and the upstream a branch
//! started at a remote branch records, are refused.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Confinement, read_only_refusal};
use crate::error::Result;

/// The most paths one worker's profile may name. More than this means the lease is spread too thinly through the checkout
/// for a profile to carry, and the worker is refused rather than started with fewer rules than it was promised.
pub const MAX_PATHS: usize = 1000;

/// A path a brief lets the worker write: a file, or a directory and everything under it.
pub type Writable = (String, bool);

#[derive(Default)]
struct Node {
    children: BTreeMap<String, Node>,
}

/// Runs `git` in `checkout` against that checkout's own repository: the variables that point Git at another one are removed, and
/// the language is fixed, since the "not a git repository" answer is matched as text and Git must not translate it.
fn git_in(checkout: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    let mut command = Command::new("git");
    command.args(args).current_dir(checkout);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_PREFIX",
    ] {
        command.env_remove(name);
    }
    command.env("LC_ALL", "C").output()
}

/// The tracked files of `checkout` (`/`-separated, relative to the checkout, so a checkout that is a subfolder of its repository
/// names only its own files), or `None` when it is not a Git work tree (Git says so explicitly): there is nothing tracked to protect
/// and the scope check, which reads Git, has nothing to read either. Any other Git failure refuses the worker.
pub fn tracked_files(checkout: &Path) -> Result<Option<Vec<String>>> {
    let refuse = |why: &str| read_only_refusal(why.to_owned());
    let git = |args: &[&str]| git_in(checkout, args);
    let inside = git(&["rev-parse", "--is-inside-work-tree"])
        .map_err(|error| refuse(&format!("Git did not start ({error})")))?;
    if inside.status.success() {
        if inside.stdout.trim_ascii() != b"true" {
            // Inside a Git folder or a bare repository: there is no work tree to protect.
            return Ok(None);
        }
    } else if String::from_utf8_lossy(&inside.stderr).contains("not a git repository") {
        // Git also says this for a repository it cannot read (a broken HEAD), so a `.git` in the checkout or above it is not "no
        // work tree": the worker is refused rather than started unrestricted.
        if checkout.ancestors().any(|dir| dir.join(".git").exists()) {
            return Err(refuse("Git could not read the checkout's repository"));
        }
        return Ok(None);
    } else {
        // Any other failure (a broken repository, a permission error) must not start the worker unrestricted.
        return Err(refuse(
            "Git could not tell whether the checkout is a work tree",
        ));
    }
    // Run in the checkout without `--full-name`: the names are relative to the checkout itself, which is what the profile joins them
    // to, even when the checkout is a subfolder of its repository.
    let listed = git(&["-c", "core.quotepath=off", "ls-files", "-z"])
        .map_err(|error| refuse(&format!("Git did not start ({error})")))?;
    if !listed.status.success() {
        return Err(refuse("Git could not list the checkout's files"));
    }
    // The files the last commit holds are protected too: a worker's shell can write the index (`git rm --cached`), and a later start
    // would otherwise read the shrunken list. A repository with no commit has no HEAD tree to add.
    let committed = git(&[
        "-c",
        "core.quotepath=off",
        "ls-tree",
        "-r",
        "-z",
        "--name-only",
        "HEAD",
    ])
    .map_err(|error| refuse(&format!("Git did not start ({error})")))?;
    let committed = if committed.status.success() {
        committed.stdout
    } else if unborn_head(&git)? {
        Vec::new()
    } else {
        // A HEAD that names a missing object, or any other failure, must not drop the committed files from the rules.
        return Err(refuse("Git could not list the last commit's files"));
    };
    let mut names = BTreeSet::new();
    for name in listed
        .stdout
        .split(|byte| *byte == 0)
        .chain(committed.split(|byte| *byte == 0))
        .filter(|name| !name.is_empty())
    {
        names.insert(
            std::str::from_utf8(name)
                .map(str::to_owned)
                .map_err(|_| refuse("a tracked file has a name that is not text"))?,
        );
    }
    Ok(Some(names.into_iter().collect()))
}

/// The checkout's rules as a worker starts: its tracked files outside `writable` read-only, and (in a Git work tree) the files
/// that make Git run a program. A folder that is not a Git work tree is left as it was.
pub fn close_checkout(
    confinement: Confinement,
    checkout: &Path,
    writable: &[Writable],
) -> Result<Confinement> {
    let Some(tracked) = tracked_files(checkout)? else {
        return Ok(confinement);
    };
    let git = git_control_paths(checkout)?;
    confinement
        .with_read_only(checkout, &outside_writable(&tracked, writable))?
        .with_git_control(&git)
}

/// The places that make Git run a program or load settings for `checkout`, as absolute paths no worker process may write, rename
/// over or remove. A planted hook or config key would run later as the person, outside the profile, the first time Orbyn runs
/// `git commit`, a check or a merge there:
/// - `hooks` of the common Git folder (whole, so a new hook, a link or a replaced folder is refused), and the folder `core.hooksPath`
///   names when it is outside the checkout;
/// - `config` of the common Git folder (`alias`, `core.hooksPath`, `core.fsmonitor`, `core.sshCommand`, `filter.*`, `include`...);
/// - `config.worktree` of the checkout's own Git folder and of the common one (read when `extensions.worktreeConfig` is on);
/// - for a linked worktree, `commondir` of its own Git folder and the `.git` file of the checkout: either one, rewritten, makes
///   Git read another folder's hooks and config.
///
/// `info/attributes` is left writable: a `filter` or `diff` attribute only names a driver that `config` must define, and `config` is
/// closed. A link at any of these names is closed at its target too, since a write through a link lands there.
fn git_control_paths(checkout: &Path) -> Result<Vec<PathBuf>> {
    let refuse = |why: &str| read_only_refusal(why.to_owned());
    let git = |args: &[&str]| git_in(checkout, args);
    let asked = git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
        "--show-toplevel",
        "--git-path",
        "hooks",
    ])
    .map_err(|error| refuse(&format!("Git did not start ({error})")))?;
    if !asked.status.success() {
        return Err(refuse("Git could not name the checkout's Git folders"));
    }
    let text = String::from_utf8(asked.stdout)
        .map_err(|_| refuse("a Git folder has a name that is not text"))?;
    let lines: Vec<&str> = text.lines().collect();
    let [git_dir, common, top, hooks] = lines[..] else {
        return Err(refuse("Git named the checkout's Git folders unexpectedly"));
    };
    let real = |path: &str| {
        std::fs::canonicalize(path).map_err(|_| refuse(&format!("{path} does not resolve")))
    };
    let (git_dir, common, top) = (real(git_dir)?, real(common)?, real(top)?);
    let mut found: Vec<PathBuf> = Vec::new();
    let mut add = |path: PathBuf| {
        // The name as given and, when it is a link, where it leads: a write through the link lands at the target.
        if let Ok(target) = std::fs::canonicalize(&path)
            && target != path
            && !found.contains(&target)
        {
            found.push(target);
        }
        if !found.contains(&path) {
            found.push(path);
        }
    };
    add(common.join("hooks"));
    add(common.join("config"));
    for dir in [&git_dir, &common] {
        add(dir.join("config.worktree"));
    }
    if git_dir != common {
        add(git_dir.join("commondir"));
    }
    // A linked worktree's `.git` is a file; a checkout's own `.git` folder is covered by the names above and by the rename rule.
    let dot_git = top.join(".git");
    if dot_git.symlink_metadata().is_ok_and(|meta| !meta.is_dir()) {
        add(dot_git);
    }
    // `core.hooksPath` outside the checkout. One inside it is a tracked or leased path, left to the lease and the scope check.
    // Compared with the checkout, not the repository's top: a checkout that is a subfolder has its own files only under it.
    let hooks = Path::new(hooks);
    if hooks != common.join("hooks") && hooks.is_absolute() {
        let hooks = std::fs::canonicalize(hooks).unwrap_or_else(|_| hooks.to_path_buf());
        let checkout =
            std::fs::canonicalize(checkout).map_err(|_| refuse("the checkout does not resolve"))?;
        if !hooks.starts_with(&checkout) {
            add(hooks);
        }
    }
    Ok(found)
}

/// HEAD is a branch that has no commit yet. Only this lets the committed list be empty; a ref that exists but cannot be read is not it.
fn unborn_head(git: &impl Fn(&[&str]) -> std::io::Result<std::process::Output>) -> Result<bool> {
    let refuse = |error: std::io::Error| read_only_refusal(format!("Git did not start ({error})"));
    let symbolic = git(&["symbolic-ref", "-q", "HEAD"]).map_err(refuse)?;
    if !symbolic.status.success() {
        return Ok(false);
    }
    let name = String::from_utf8_lossy(&symbolic.stdout).trim().to_owned();
    // `--verify` resolves the ref without reading its object, so a ref that names a missing object still resolves: that HEAD is
    // not unborn. Only a branch with no ref file yet fails here.
    let resolved = git(&["rev-parse", "--verify", "-q", &name]).map_err(refuse)?;
    Ok(!resolved.status.success() && resolved.status.code() == Some(1))
}

/// The paths (files, or whole directories) holding tracked files that no entry of `writable` covers, as the shortest list that
/// names them: a directory with none of its files writable and no writable path inside it is one entry.
pub fn outside_writable(tracked: &[String], writable: &[Writable]) -> Vec<String> {
    let mut root = Node::default();
    for path in tracked {
        let mut at = &mut root;
        for part in path.split('/') {
            at = at.children.entry(part.to_owned()).or_default();
        }
    }
    let mut found = Vec::new();
    walk(&root, "", writable, &mut found);
    found
}

fn walk(node: &Node, prefix: &str, writable: &[Writable], found: &mut Vec<String>) {
    for (name, child) in &node.children {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if child.children.is_empty() {
            if !file_is_writable(&path, writable) {
                found.push(path);
            }
        } else if in_writable_tree(&path, writable) {
            continue;
        } else if touches(&path, writable) {
            walk(child, &path, writable, found);
        } else {
            found.push(path);
        }
    }
}

/// `path` is a writable tree or lies inside one.
fn in_writable_tree(path: &str, writable: &[Writable]) -> bool {
    writable
        .iter()
        .any(|(root, tree)| *tree && (path == root || inside(root, path)))
}

fn file_is_writable(path: &str, writable: &[Writable]) -> bool {
    writable
        .iter()
        .any(|(root, tree)| path == root || (*tree && inside(root, path)))
}

/// Some writable path is `dir` or lies inside it, so `dir` cannot be denied whole.
fn touches(dir: &str, writable: &[Writable]) -> bool {
    writable
        .iter()
        .any(|(root, _)| root == dir || inside(dir, root))
}

/// `path` lies strictly inside the directory `dir`.
fn inside(dir: &str, path: &str) -> bool {
    path.len() > dir.len() && path.starts_with(dir) && path.as_bytes()[dir.len()] == b'/'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracked(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    fn writable(entries: &[(&str, bool)]) -> Vec<Writable> {
        entries
            .iter()
            .map(|(path, tree)| ((*path).to_owned(), *tree))
            .collect()
    }

    #[test]
    fn a_directory_with_nothing_writable_is_one_entry_and_a_partly_covered_one_lists_its_other_files()
     {
        let files = tracked(&[
            "Cargo.toml",
            "crates/a/src/lib.rs",
            "crates/a/src/other.rs",
            "crates/b/src/lib.rs",
            "web/package.json",
            "web/src/app.ts",
        ]);
        let found = outside_writable(
            &files,
            &writable(&[("crates/a/src", true), ("web/src/app.ts", false)]),
        );
        assert_eq!(
            found,
            vec!["Cargo.toml", "crates/b", "web/package.json"],
            "crates/a is partly covered and web is partly covered; crates/b has nothing writable"
        );
    }

    #[test]
    fn a_tree_covers_everything_under_it_and_a_name_sharing_a_prefix_is_not_under_it() {
        let files = tracked(&["crates/crew/a.rs", "crates/crew-demo/a.rs"]);
        let found = outside_writable(&files, &writable(&[("crates/crew", true)]));
        assert_eq!(found, vec!["crates/crew-demo"]);
    }

    #[test]
    fn a_read_only_brief_leaves_every_tracked_entry_to_deny_and_a_whole_checkout_lease_leaves_none()
    {
        let files = tracked(&["a.rs", "src/b.rs"]);
        assert_eq!(outside_writable(&files, &[]), vec!["a.rs", "src"]);
        assert!(outside_writable(&files, &writable(&[("src", true), ("a.rs", false)])).is_empty());
    }

    #[test]
    fn a_leased_file_that_is_not_tracked_yet_keeps_its_directory_open() {
        let files = tracked(&["src/old.rs", "src/keep.rs"]);
        let found = outside_writable(&files, &writable(&[("src/new.rs", false)]));
        assert_eq!(found, vec!["src/keep.rs", "src/old.rs"]);
    }
}
