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
//!
//! Git also applies the person's own settings to every repository, so `UserGit` closes the global config and credential files (read-only,
//! with their link targets, whether or not they exist yet), and `git_control_paths` closes each submodule's hooks and config. See
//! `docs/crew/protocol/SPEC.md` for what stays open.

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
    git_in_home(checkout, args, None)
}

/// `git_in`, with `HOME` set to the person's home when one is given, so a `~/` Git expands is theirs.
fn git_in_home(
    checkout: &Path,
    args: &[&str],
    home: Option<&Path>,
) -> std::io::Result<std::process::Output> {
    let mut command = Command::new("git");
    command.args(args).current_dir(checkout);
    // Routed like every other Git spawn, so the service's account material never reaches the Git this starts in the person's
    // checkout (docs/account-threat-model.md, control 2). The variables removed just below stay removed: this file still decides
    // which repository Git reads.
    crate::host::child_env::for_tool(&mut command);
    if let Some(home) = home {
        command.env("HOME", home);
    }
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
    user_git: &UserGit,
) -> Result<Confinement> {
    user_git.refuse_relative_files()?;
    let Some(tracked) = tracked_files(checkout)? else {
        // Not a work tree: the person's own Git settings still apply to every repository Orbyn runs Git in.
        return confinement.with_git_control(&user_git.paths()?);
    };
    let mut git = git_control_paths(checkout)?;
    git.extend(user_git.paths()?);
    confinement
        .with_read_only(checkout, &outside_writable(&tracked, writable))?
        .with_git_control(&git)
}

/// The system config this machine's Git reads when `GIT_CONFIG_SYSTEM` is not set (`git var GIT_CONFIG_SYSTEM`: `/etc/gitconfig`, or
/// the Homebrew prefix's `etc/gitconfig`). When Git cannot say, `/etc/gitconfig`.
fn compiled_system_config() -> PathBuf {
    let mut command = Command::new("git");
    command
        .args(["var", "GIT_CONFIG_SYSTEM"])
        .env_remove("GIT_CONFIG_SYSTEM")
        .env("LC_ALL", "C");
    // Routed like every Git spawn: the answer is one path, but the child still inherits nothing of the account
    // (docs/account-threat-model.md, control 2).
    crate::host::child_env::for_tool(&mut command);
    let asked = command
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| PathBuf::from(text.trim()))
        .filter(|path| path.is_absolute());
    asked.unwrap_or_else(|| PathBuf::from("/etc/gitconfig"))
}

/// Where the person's own Git settings live, read from the core's environment and never the worker's: Git applies these to every
/// repository, so a `core.fsmonitor`, `alias.*`, `core.hooksPath` or `include.path` there would run a program as the person the first
/// time Orbyn runs Git in any checkout. A worker may read them (Git has to), not write, create, rename or remove them.
#[derive(Clone, Debug, Default)]
pub struct UserGit {
    /// The person's home folders: `HOME` (else `USERPROFILE`), which Git reads, and the account's own home, which Git falls back to.
    pub homes: Vec<PathBuf>,
    /// `XDG_CONFIG_HOME`, when the core has it set.
    pub xdg_config_home: Option<PathBuf>,
    /// Files the core's own environment points Git at (`GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`), and the system config Git was built
    /// with when `GIT_CONFIG_SYSTEM` is not set.
    pub config_files: Vec<PathBuf>,
}

impl UserGit {
    pub fn from_process() -> Self {
        Self::build(
            &|name| std::env::var_os(name).map(PathBuf::from),
            compiled_system_config(),
        )
    }

    /// `from_process` with the environment and the system config path Git was built with named by the caller, so a test can say
    /// what the core has.
    pub(super) fn build(var: &dyn Fn(&str) -> Option<PathBuf>, system_default: PathBuf) -> Self {
        let mut homes = Vec::new();
        for home in [crate::util::home_dir(), crate::util::account_home()]
            .into_iter()
            .flatten()
        {
            if !homes.contains(&home) {
                homes.push(home);
            }
        }
        let mut config_files: Vec<PathBuf> = ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"]
            .iter()
            .filter_map(|name| var(name))
            .collect();
        // With no `GIT_CONFIG_SYSTEM` the core's Git reads the system config it was built with, so that file is closed too.
        if var("GIT_CONFIG_SYSTEM").is_none() {
            config_files.push(system_default);
        }
        Self {
            homes,
            xdg_config_home: var("XDG_CONFIG_HOME"),
            config_files,
        }
    }

    /// Git takes `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` as a file name, and a relative one resolves against whichever folder
    /// Git runs in, which no rule can name; a worker could create that file in a checkout. Refused, not ignored. An empty one is
    /// the way to say "no file" and stays no rule.
    fn refuse_relative_files(&self) -> Result<()> {
        match self
            .config_files
            .iter()
            .chain(&self.xdg_config_home)
            .find(|file| !file.as_os_str().is_empty() && !file.is_absolute())
        {
            Some(file) => Err(read_only_refusal(format!(
                "{} is a relative Git settings name",
                file.display()
            ))),
            None => Ok(()),
        }
    }

    /// The global config, attributes, ignore and credential files, and the folders that hold them, with each link's target: Git's
    /// `~/.gitconfig`, the `git` folder of `XDG_CONFIG_HOME` (else `~/.config`) and `~/.git-credentials`. A name that is empty or
    /// relative names nothing Git would read, so it makes no rule. A path that does not exist yet is named as it would be made.
    pub(super) fn paths(&self) -> Result<Vec<PathBuf>> {
        let mut named: Vec<PathBuf> = Vec::new();
        for home in self.homes.iter().filter(|home| home.is_absolute()) {
            named.push(home.join(".gitconfig"));
            named.push(home.join(".config/git"));
            named.push(home.join(".git-credentials"));
        }
        if let Some(xdg) = self.xdg_config_home.iter().find(|xdg| xdg.is_absolute()) {
            named.push(xdg.join("git"));
        }
        named.extend(
            self.config_files
                .iter()
                .filter(|file| file.is_absolute())
                .cloned(),
        );
        let mut found = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for path in named {
            // A folder between the home and the file may itself be a link (`~/.config -> ~/dotfiles/config`): replaced, it would
            // send Git to other settings, so its own name is closed along with its target.
            for folder in path.ancestors().skip(1) {
                let below_home = self
                    .homes
                    .iter()
                    .any(|home| folder.starts_with(home) && folder != home.as_path());
                if below_home && folder.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
                    closed_names(folder, &mut found)?;
                }
            }
            closed_names(&path, &mut found)?;
            // The names Git reads by name are closed without listing the folder, which may not be listable.
            if path.is_dir() {
                for name in ["config", "attributes", "ignore"] {
                    closed_names(&path.join(name), &mut found)?;
                }
                // A link inside a settings folder (`config -> ~/dotfiles/gitconfig`) leads out of it.
                match std::fs::read_dir(&path) {
                    Ok(entries) => {
                        for entry in entries {
                            let entry = entry.map_err(|error| {
                                read_only_refusal(format!(
                                    "{} could not be listed ({error})",
                                    path.display()
                                ))
                            })?;
                            closed_names(&entry.path(), &mut found)?;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(read_only_refusal(format!(
                            "{} could not be listed ({error})",
                            path.display()
                        )));
                    }
                }
            }
            // Files the config pulls in with `include.path` or `includeIf.*.path` are read as part of it. The home's
            // `.git-credentials` holds credential URLs, not config syntax: it is closed above and never parsed. A file
            // `GIT_CONFIG_GLOBAL` names is config whatever its name.
            let credentials = self
                .homes
                .iter()
                .any(|home| path == home.join(".git-credentials"))
                && !self.config_files.contains(&path);
            if !credentials {
                let config = if path.is_dir() {
                    path.join("config")
                } else {
                    path.clone()
                };
                include_targets(
                    &config,
                    self.homes.first().map(PathBuf::as_path),
                    0,
                    &mut found,
                    &mut seen,
                )?;
            }
        }
        Ok(found)
    }
}

/// The files a Git config names with `include.path` and `includeIf.<condition>.path`, and those files' own includes, closed like
/// the config itself: a worker that writes one changes the settings Git reads. A path is read as Git reads it: Git expands
/// `~/` and `~name/` (and refuses the worker when it cannot), and a relative one is relative to the file that names it. A config that does not exist names nothing; one Git
/// cannot read, or includes nested deeper than Git follows (10), refuses the worker rather than leaving a target open.
fn include_targets(
    config: &Path,
    home: Option<&Path>,
    depth: usize,
    found: &mut Vec<PathBuf>,
    seen: &mut std::collections::HashSet<(PathBuf, usize)>,
) -> Result<()> {
    let refuse = |why: String| read_only_refusal(why);
    // A file reached again at the same depth names the same includes: reading it twice repeats Git runs, not coverage.
    if !seen.insert((config.to_path_buf(), depth)) {
        return Ok(());
    }
    if !config.is_file() {
        return Ok(());
    }
    if depth > 10 {
        return Err(refuse(format!(
            "{} includes files nested deeper than Git follows",
            config.display()
        )));
    }
    let dir = config.parent().unwrap_or_else(|| Path::new("/"));
    let Some(name) = config.to_str() else {
        return Err(refuse(format!(
            "{} has a name that is not text",
            config.display()
        )));
    };
    let listed = git_in_home(
        dir,
        &[
            "config",
            "--file",
            name,
            "-z",
            "--no-includes",
            "--type=path",
            "--get-regexp",
            "^include(if\\..*)?\\.path$",
        ],
        home,
    )
    .map_err(|error| refuse(format!("Git did not start ({error})")))?;
    match listed.status.code() {
        Some(0) => {}
        // No include line in this file.
        Some(1) => return Ok(()),
        _ => {
            return Err(refuse(format!(
                "Git could not read {} to find the files it includes ({})",
                config.display(),
                String::from_utf8_lossy(&listed.stderr).trim()
            )));
        }
    }
    for entry in listed.stdout.split(|byte| *byte == 0) {
        let Some(newline) = entry.iter().position(|byte| *byte == b'\n') else {
            continue;
        };
        let value = std::str::from_utf8(&entry[newline + 1..]).map_err(|_| {
            refuse(format!(
                "{} includes a name that is not text",
                config.display()
            ))
        })?;
        if value.is_empty() {
            continue;
        }
        // Git has expanded `~/` and `~name/` (`--type=path`), as it does when it reads the file; what is left is absolute or
        // relative to the file that names it.
        let target = if Path::new(value).is_absolute() {
            PathBuf::from(value)
        } else {
            dir.join(value)
        };
        closed_names(&target, found)?;
        include_targets(&target, home, depth + 1, found, seen)?;
    }
    Ok(())
}

/// `path` as the sandbox sees it (its folders resolved, its own name kept, so a file that does not exist yet is still named) and, for
/// a link, every place a write through it lands, including a target that does not exist yet. Added to `found` without repeats.
fn closed_names(path: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    let mut current = path.to_path_buf();
    // More than the 32 links the system itself follows, so a chain that resolves anywhere is followed to its end.
    for _ in 0..40 {
        // A folder in this name's chain that is itself a link (`pivot` in `inc -> pivot/settings.inc`) is closed by its own
        // name: replaced, it would lead the whole chain somewhere else. The first two levels (`/var`, `/tmp`, `/Users`) are
        // the system's own links and are left alone.
        for folder in current.ancestors().skip(1) {
            if folder.components().count() > 3
                && folder
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.is_symlink())
            {
                let linked = anchored(folder);
                if !found.contains(&linked) {
                    found.push(linked);
                }
            }
        }
        let named = anchored(&current);
        // A name that is not there yet is closed at its highest missing folder: a link made there (`ln -s /elsewhere ~/.config`) would
        // lead every name below it somewhere else.
        let closed = highest_missing(&named);
        if !found.contains(&closed) {
            found.push(closed);
        }
        let Ok(target) = std::fs::read_link(&named) else {
            return Ok(());
        };
        current = named
            .parent()
            .map_or(target.clone(), |dir| dir.join(target));
    }
    // A chain this long ends nowhere known: the last target would stay writable, so the worker is refused.
    Err(read_only_refusal(format!(
        "{} leads through more links than a profile follows",
        path.display()
    )))
}

/// `path`, or when it is not there, the highest folder above it that is not there either.
fn highest_missing(path: &Path) -> PathBuf {
    let missing = |path: &Path| path.symlink_metadata().is_err();
    let mut highest = path;
    while missing(highest)
        && let Some(parent) = highest.parent()
        && missing(parent)
    {
        highest = parent;
    }
    highest.to_path_buf()
}

/// The path with its longest existing part resolved, which is how the sandbox compares it.
fn anchored(path: &Path) -> PathBuf {
    if let Some(name) = path.file_name()
        && let Some(parent) = path.parent()
    {
        if let Ok(parent) = std::fs::canonicalize(parent) {
            return parent.join(name);
        }
        return anchored(parent).join(name);
    }
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The checkout of every submodule under `dir`, and of the submodules of those, as far as they are initialized: each one's `.git`
/// names the folder Git reads its hooks and config from.
fn submodule_checkouts(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) -> Result<()> {
    let refuse = |why: &str| read_only_refusal(why.to_owned());
    if depth > 8 {
        return Err(refuse("its submodules nest deeper than a profile follows"));
    }
    let listed = git_in(dir, &["ls-files", "-s", "-z"])
        .map_err(|error| refuse(&format!("Git did not start ({error})")))?;
    if !listed.status.success() {
        // A submodule that is not initialized has no index to list: its checkout holds nothing to close further down.
        return if depth == 0 {
            Err(refuse("Git could not list the checkout's submodules"))
        } else {
            Ok(())
        };
    }
    for entry in listed.stdout.split(|byte| *byte == 0) {
        let Some(rest) = entry.strip_prefix(b"160000 ") else {
            continue;
        };
        let Some(tab) = rest.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let name = std::str::from_utf8(&rest[tab + 1..])
            .map_err(|_| refuse("a submodule has a name that is not text"))?;
        let sub = dir.join(name);
        found.push(sub.clone());
        if sub.join(".git").exists() {
            submodule_checkouts(&sub, depth + 1, found)?;
        }
    }
    Ok(())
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
    let mut failed: Option<crate::error::CoreError> = None;
    let mut add = |path: PathBuf| {
        if let Err(error) = closed_names(&path, &mut found) {
            failed.get_or_insert(error);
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
    // Submodules: each module's Git folder has its own `hooks` and `config`, which Git reads when it runs inside the submodule.
    let mut module_roots = vec![common.join("modules")];
    if git_dir != common {
        module_roots.push(git_dir.join("modules"));
    }
    for root in &module_roots {
        let mut dirs = Vec::new();
        if root.exists() {
            module_git_dirs(root, 0, &mut dirs).map_err(|why| refuse(&why))?;
        } else {
            // No module exists, so none can be made for a submodule added during the turn (`mkdir -p .git/modules/x/hooks`).
            add(root.clone());
        }
        for dir in dirs {
            add(dir.join("hooks"));
            add(dir.join("config"));
            add(dir.join("config.worktree"));
            // Git reads a module folder's hooks and config from the folder `commondir` names, so closed even when absent.
            add(dir.join("commondir"));
        }
    }
    // Each submodule's checkout holds a `.git` file naming its module folder; rewritten, it points Git at another folder. An
    // embedded `.git` folder has its own hooks and config instead.
    let own = real(
        checkout
            .to_str()
            .ok_or_else(|| refuse("the checkout has a name that is not text"))?,
    )?;
    let mut submodules = Vec::new();
    submodule_checkouts(&own, 0, &mut submodules)?;
    for sub in submodules {
        let dot_git = sub.join(".git");
        if dot_git.is_dir() && dot_git.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            for part in ["hooks", "config", "config.worktree"] {
                add(dot_git.join(part));
            }
        } else {
            add(dot_git);
        }
        // The Git folder Git names for the submodule (a relative `gitdir:` may lead outside the module folders) and a
        // `core.hooksPath` it sets get the same closure as the checkout's own.
        if sub.join(".git").exists() {
            for path in git_control_paths(&sub)? {
                add(path);
            }
        }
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
    // Files the checkout's own configs include are read as part of them.
    let home = crate::util::home_dir();
    for config in [
        common.join("config"),
        common.join("config.worktree"),
        git_dir.join("config.worktree"),
    ] {
        include_targets(
            &config,
            home.as_deref(),
            0,
            &mut found,
            &mut std::collections::HashSet::new(),
        )?;
    }
    if let Some(error) = failed {
        return Err(error);
    }
    Ok(found)
}

/// The Git folders under a `modules` folder: a folder holding `HEAD` is one, and its own `modules` folder is searched too; any other
/// folder is a namespace (a module named `a/b`) and is searched. More than [`MAX_PATHS`] of them, or a tree deeper than a real one
/// goes, is an error: the profile could not name them, and the worker is refused rather than started with fewer rules.
fn module_git_dirs(
    root: &Path,
    depth: usize,
    found: &mut Vec<PathBuf>,
) -> std::result::Result<(), String> {
    if depth > 16 {
        return Err("its checkout's submodules are nested too deeply".to_owned());
    }
    let entries = std::fs::read_dir(root)
        .map_err(|error| format!("{} cannot be read ({error})", root.display()))?;
    // An entry that cannot be read is an error, not a module folder left without rules.
    let mut names = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("{} cannot be listed ({error})", root.display()))?;
        names.push(entry.path());
    }
    names.sort();
    for path in names {
        if !path.is_dir() {
            continue;
        }
        if path.join("HEAD").exists() {
            found.push(path.clone());
            if found.len() > MAX_PATHS {
                return Err("its checkout has more submodules than a profile can name".to_owned());
            }
            let inner = path.join("modules");
            if inner.is_dir() {
                module_git_dirs(&inner, depth + 1, found)?;
            }
        } else {
            module_git_dirs(&path, depth + 1, found)?;
        }
    }
    Ok(())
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
