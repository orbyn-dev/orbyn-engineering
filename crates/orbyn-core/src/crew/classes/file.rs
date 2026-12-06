//! `classes` in `.orbyn/crew.json`, read at a commit and parsed strictly. Orbyn only reads this file: it is never written, and
//! the checkout's copy is never the rule, because a worker can edit it. Where the older readers of the file (`review::rules`,
//! `autopilot::hosts`) fail open or check late, this one does not: the `.orbyn` entry must be a tree (a symlink there would read
//! as a missing file), the file must be a plain blob (mode 100644: not a symlink, not a submodule), and its size is read before
//! its content. A file that cannot be read or does not parse blocks every engine; it is never read as "no rules".

use std::path::Path;

use orbyn_contracts::CrewToken;
use serde::Deserialize;
use serde_json::Value;

use super::glob::Glob;
use crate::crew::{RULES_FILE, find_secret, redact};
use crate::source_control::forge::crew::is_commit;
use crate::source_control::git::{git_hardened as git, text};

/// Larger than any sane file.
pub const FILE_MAX: u64 = 64 * 1024;
pub const RULES_MAX: usize = 64;
pub const GLOBS_MAX: usize = 32;
pub const ENGINES_MAX: usize = 16;
pub const NAME_MAX: usize = 40;
pub const REASON_MAX: usize = 200;
/// The class of every path no rule covers.
pub const BUILT_IN: &str = "Everything else";
/// The name of the rule that blocks every engine when the file cannot be trusted.
pub const INVALID_RULE: &str = "crew.json invalid";
/// The name of the rule that blocks every engine when the default branch cannot be read: a git setup problem, not a rules file one.
pub const UNREADABLE_RULE: &str = "default branch unreadable";

/// Keys other slices read. Anything else is reported and ignored.
const KNOWN_KEYS: [&str; 7] = [
    "required",
    "lanes",
    "checks",
    "allowed_hosts",
    "classes",
    "bus",
    "licences",
];

/// One rule: which paths, which engines may take them and why.
#[derive(Clone, Debug)]
pub struct Rule {
    pub name: String,
    /// The patterns as written.
    pub paths: Vec<String>,
    pub(super) globs: Vec<Glob>,
    /// Engine ids. Empty blocks every engine. An id this machine does not have is kept.
    pub engines: Vec<String>,
    pub reason: String,
}

/// What the file says at one commit.
#[derive(Clone, Debug, Default)]
pub struct ClassFile {
    /// The bus section from the same bounded blob. Its failure does not change path-class parsing.
    pub(in crate::crew) bus: Option<Result<crate::crew::bus::config::RepoLimits, String>>,
    /// The commit read. `None` when no commit could be resolved.
    pub commit: Option<String>,
    /// The file's blob id. `None` when the file is missing, or could not be told apart from a missing one.
    pub blob: Option<String>,
    /// Empty when there is no file, no `classes`, or the file is invalid.
    pub rules: Vec<Rule>,
    /// Why the file cannot be trusted. Any problem blocks every engine.
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    /// The problem is the repository's git setup (the default branch cannot be read), not the content of the file.
    pub setup: bool,
}

impl ClassFile {
    pub fn invalid(&self) -> bool {
        !self.problems.is_empty()
    }

    /// The words that block every engine while the file is invalid.
    pub fn problem_text(&self) -> String {
        self.problems.first().cloned().unwrap_or_default()
    }

    /// A file that cannot be read, for a reason that is not about its content.
    pub fn refused(problem: String) -> Self {
        Self {
            setup: true,
            ..Self::broken(None, None, problem)
        }
    }

    fn broken(commit: Option<&str>, blob: Option<String>, problem: String) -> Self {
        Self {
            commit: commit.map(str::to_owned),
            blob,
            problems: vec![redact(&problem)],
            ..Self::default()
        }
    }
}

/// The commit the lead's checkout is at: the base a task starts from. `None` when git cannot say.
pub async fn base_commit(root: &Path) -> Option<String> {
    let out = crate::source_control::git::git_hardened(root, &["rev-parse", "HEAD"])
        .await
        .ok()?;
    let sha = text(&out);
    is_commit(&sha).then_some(sha)
}

/// Whether `root` is a linked worktree of its repository rather than the repository's own checkout: its git directory is not
/// the common one. A folder git cannot read is not linked.
pub async fn is_linked_worktree(root: &Path) -> bool {
    let read = |args: &'static [&'static str]| async move {
        let out = crate::source_control::git::git_hardened(root, args)
            .await
            .ok()?;
        let path = std::path::PathBuf::from(text(&out));
        let path = if path.is_absolute() {
            path
        } else {
            root.join(path)
        };
        std::fs::canonicalize(path).ok()
    };
    match (
        read(&["rev-parse", "--git-dir"]).await,
        read(&["rev-parse", "--git-common-dir"]).await,
    ) {
        (Some(dir), Some(common)) => dir != common,
        _ => false,
    }
}

/// A ref the rules are also read at: the project's default branch, which a checkout or a commit on the way does not move.
#[derive(Clone, Debug)]
pub struct PinnedRef {
    /// The ref in short words, such as `origin/main`.
    pub name: String,
    /// The commit it pointed at when it was read.
    pub commit: String,
    /// True for a remote-tracking ref (`refs/remotes/...`), false for a local branch. The short name alone cannot tell them
    /// apart: a local branch may be called `origin/main`.
    pub remote: bool,
}

/// The default branch tip as of the last fetch, or `None` when the repository has no default-branch ref to read. In order: the
/// remote-tracking ref `origin/HEAD` points at (set by `git clone` or `git remote set-head`); `origin/main`, `origin/master`
/// or `origin/trunk`; then a local branch named by `init.defaultBranch`, `main`, `master` or `trunk`. A remote-tracking ref is
/// moved by `git fetch` and `git pull`, not by `checkout`, `switch`, `reset` or a commit, in any worktree. A local branch is
/// moved by a commit or `git branch -f` on it, so it is the weaker fallback, used only when there is no remote-tracking ref.
/// Neither is out of reach of an agent that runs `git update-ref` in the repository, which the hard rule N7 holds.
pub async fn pinned_ref(root: &Path) -> Option<PinnedRef> {
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(out) = git(root, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"]).await {
        let target = text(&out);
        if target.starts_with("refs/remotes/origin/") && target != "refs/remotes/origin/HEAD" {
            candidates.push(target);
        }
    }
    candidates.extend(
        ["main", "master", "trunk"]
            .iter()
            .map(|b| format!("refs/remotes/origin/{b}")),
    );
    if let Ok(out) = git(root, &["config", "--get", "init.defaultBranch"]).await {
        let name = text(&out);
        // A value such as `main~3` or `@{-1}` is not a branch name: git's own check must give the same name back.
        if !name.is_empty()
            && !name.starts_with('-')
            && git(root, &["check-ref-format", "--branch", &name])
                .await
                .is_ok_and(|checked| text(&checked) == name)
        {
            candidates.push(format!("refs/heads/{name}"));
        }
    }
    candidates.extend(
        ["main", "master", "trunk"]
            .iter()
            .map(|b| format!("refs/heads/{b}")),
    );
    for full in candidates {
        let spec = format!("{full}^{{commit}}");
        let Ok(out) = git(root, &["rev-parse", "--verify", "-q", &spec]).await else {
            continue;
        };
        let commit = text(&out);
        if is_commit(&commit) {
            let remote = full.starts_with("refs/remotes/");
            let name = full
                .strip_prefix("refs/remotes/")
                .or_else(|| full.strip_prefix("refs/heads/"))
                .unwrap_or(&full)
                .to_owned();
            return Some(PinnedRef {
                name,
                commit,
                remote,
            });
        }
    }
    None
}

/// What a checkout's default branch looks like: the ref and the file at it, a git setup that makes it unreadable, or nothing
/// to read at all.
#[derive(Clone, Debug)]
pub enum Pinned {
    /// No default-branch ref, and no `origin` remote: HEAD alone is read, as before.
    Absent,
    /// The default branch and the file at it.
    Read(PinnedRef, ClassFile),
    /// `origin` is configured but its default branch cannot be read. The file blocks every engine; a local branch never
    /// stands in for a ref an agent could have deleted.
    Unreadable(PinnedRef, ClassFile),
}

/// The default branch and the file at it. When `origin` is a configured remote and none of its branches has been fetched, the
/// default branch cannot be read: that is a file that cannot be trusted, never a repository with no default branch. With no
/// `origin` remote and no default-branch ref there is nothing to read, and `None` leaves HEAD alone.
pub async fn read_pinned(root: &Path) -> Pinned {
    let url = git(root, &["config", "--get", "remote.origin.url"])
        .await
        .map(|out| text(&out))
        .unwrap_or_default();
    let pin = pinned_ref(root).await;
    if url.is_empty() {
        let Some(pin) = pin else {
            return Pinned::Absent;
        };
        let file = read_class_file(root, Some(&pin.commit)).await;
        return Pinned::Read(pin, file);
    }
    let fetched = git(root, &["for-each-ref", "--count=1", "refs/remotes/origin/"])
        .await
        .map(|out| !text(&out).is_empty())
        .unwrap_or(false);
    // A remote-tracking ref that resolved is the default branch. Anything else, with `origin` configured, is not readable: a
    // local branch would stand in for a ref an agent could have deleted.
    if let Some(pin) = pin.filter(|p| fetched && p.remote) {
        let file = read_class_file(root, Some(&pin.commit)).await;
        return Pinned::Read(pin, file);
    }
    let pin = PinnedRef {
        name: "origin".to_owned(),
        commit: "none".to_owned(),
        remote: true,
    };
    let why = if fetched {
        "the default branch of the remote origin cannot be told: it has branches here but none is main, master or trunk, and origin/HEAD is not set. Run `git remote set-head origin --auto` (or `git fetch origin <default>`) yourself; an agent is not allowed to"
    } else {
        "the project has a remote named origin but none of its branches has been fetched, so the default branch cannot be read. Run `git fetch origin`; for a new remote with no branches yet, push the default branch first"
    };
    Pinned::Unreadable(pin, ClassFile::refused(why.to_owned()))
}

/// One entry of `git ls-tree -z`.
struct Entry {
    mode: String,
    kind: String,
    sha: String,
    path: String,
}

fn entries(raw: &[u8]) -> Option<Vec<Entry>> {
    raw.split(|b| *b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let line = std::str::from_utf8(part).ok()?;
            let (meta, path) = line.split_once('\t')?;
            let mut meta = meta.split(' ');
            Some(Entry {
                mode: meta.next()?.to_owned(),
                kind: meta.next()?.to_owned(),
                sha: meta.next()?.to_owned(),
                path: path.to_owned(),
            })
        })
        .collect()
}

/// Reads and parses the file at `base`. Anything but a plain, small, valid file is a problem, except that no `.orbyn` and no
/// `crew.json` in it is no file.
pub async fn read_class_file(root: &Path, base: Option<&str>) -> ClassFile {
    let Some(base) = base.filter(|b| is_commit(b)) else {
        return ClassFile::broken(
            None,
            None,
            format!("{RULES_FILE} cannot be read: no commit to read it at"),
        );
    };
    let words = |what: &str| format!("{RULES_FILE} {what}");
    let fail = |blob: Option<String>, what: String| ClassFile::broken(Some(base), blob, what);

    // `.orbyn` must be a tree or absent. As a symlink in the tree, git would list nothing under it and the file would read as missing.
    let dir = match list(root, base, ".orbyn").await {
        Ok(out) => match entries(&out) {
            Some(found) => found,
            None => {
                return fail(
                    None,
                    words("cannot be read: git listed a name that is not text"),
                );
            }
        },
        Err(error) => {
            return fail(
                None,
                words(&format!(
                    "cannot be read at the base commit: {}",
                    error.public_message()
                )),
            );
        }
    };
    match dir.iter().find(|e| e.path == ".orbyn") {
        None => {
            return ClassFile {
                commit: Some(base.to_owned()),
                ..ClassFile::default()
            };
        }
        Some(entry) if entry.mode == "040000" && entry.kind == "tree" => {}
        Some(entry) => {
            return fail(
                None,
                format!(
                    ".orbyn is a {} in the repository, not a folder",
                    kind_words(&entry.mode)
                ),
            );
        }
    }
    let file = match list(root, base, RULES_FILE).await {
        Ok(out) => match entries(&out) {
            Some(found) => found,
            None => {
                return fail(
                    None,
                    words("cannot be read: git listed a name that is not text"),
                );
            }
        },
        Err(error) => {
            return fail(
                None,
                words(&format!(
                    "cannot be read at the base commit: {}",
                    error.public_message()
                )),
            );
        }
    };
    let Some(entry) = file.into_iter().find(|e| e.path == RULES_FILE) else {
        return ClassFile {
            commit: Some(base.to_owned()),
            ..ClassFile::default()
        };
    };
    if entry.mode != "100644" || entry.kind != "blob" || !is_commit(&entry.sha) {
        return fail(
            None,
            format!(
                "{RULES_FILE} is a {} in the repository, not a plain file",
                kind_words(&entry.mode)
            ),
        );
    }
    let blob = entry.sha;
    let size = match git(root, &["cat-file", "-s", &blob]).await {
        Ok(out) => text(&out).parse::<u64>().ok(),
        Err(_) => None,
    };
    match size {
        None => return fail(Some(blob), words("cannot be read: its size is unknown")),
        Some(size) if size > FILE_MAX => {
            return fail(Some(blob), words("is over 64 KiB, so it is not read"));
        }
        Some(_) => {}
    }
    let bytes = match git(root, &["cat-file", "blob", &blob]).await {
        Ok(bytes) if bytes.len() as u64 <= FILE_MAX => bytes,
        Ok(_) => return fail(Some(blob), words("is over 64 KiB, so it is not read")),
        Err(error) => {
            return fail(
                Some(blob),
                words(&format!("cannot be read: {}", error.public_message())),
            );
        }
    };
    let Ok(source) = String::from_utf8(bytes) else {
        return fail(Some(blob), words("is not UTF-8 text"));
    };
    match parse(&source) {
        Ok((rules, notes)) => ClassFile {
            bus: Some(crate::crew::bus::config::parse(&source)),
            commit: Some(base.to_owned()),
            blob: Some(blob),
            rules,
            problems: Vec::new(),
            notes,
            setup: false,
        },
        Err(problem) => {
            let mut file = fail(Some(blob), problem);
            file.bus = Some(crate::crew::bus::config::parse(&source));
            file
        }
    }
}

/// `git ls-tree -z` of one path at `base`, matched literally.
async fn list(root: &Path, base: &str, path: &str) -> crate::error::Result<Vec<u8>> {
    git(
        root,
        &["--literal-pathspecs", "ls-tree", "-z", base, "--", path],
    )
    .await
}

fn kind_words(mode: &str) -> &'static str {
    match mode {
        "120000" => "symlink",
        "160000" => "submodule",
        "040000" => "folder",
        _ => "file with an unexpected mode",
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Section {
    version: u32,
    rules: Vec<Draft>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    name: String,
    paths: Vec<String>,
    engines: Vec<String>,
    reason: String,
}

/// Cuts text for a message, and redacts it: a parse error can quote what it read.
fn quoted(text: &str) -> String {
    let cut: String = redact(text).chars().take(80).collect();
    cut.replace('`', "'")
}

/// The rules of a file's text and the notes about it, or the first problem in plain words.
pub(in crate::crew) fn parse(source: &str) -> Result<(Vec<Rule>, Vec<String>), String> {
    let value: Value = serde_json::from_str(source).map_err(|error| {
        format!(
            "{RULES_FILE} is not valid JSON (line {}, column {})",
            error.line(),
            error.column()
        )
    })?;
    if let Some(class) = find_secret(&value) {
        return Err(format!(
            "{RULES_FILE} holds a {class}, so it is refused; it must hold no secret"
        ));
    }
    let Value::Object(top) = value else {
        return Err(format!("{RULES_FILE} must be a JSON object"));
    };
    let mut notes: Vec<String> = top
        .keys()
        .filter(|key| !KNOWN_KEYS.contains(&key.as_str()))
        .map(|key| {
            format!(
                "`{}` is not read by this version and is ignored",
                quoted(key)
            )
        })
        .collect();
    notes.sort();
    notes.extend(crate::crew::autopilot::allowed_host_notes(
        top.get("allowed_hosts"),
    ));
    let Some(section) = top.get("classes") else {
        return Ok((Vec::new(), notes));
    };
    let section: Section = serde_json::from_value(section.clone())
        .map_err(|error| format!("classes: {}", quoted(&error.to_string())))?;
    if section.version != 1 {
        return Err(format!(
            "classes: version {} is not supported; this version reads 1",
            section.version
        ));
    }
    if section.rules.len() > RULES_MAX {
        return Err(format!(
            "classes: {} rules; the most is {RULES_MAX}",
            section.rules.len()
        ));
    }
    let mut rules: Vec<Rule> = Vec::new();
    for draft in section.rules {
        let rule = one_rule(draft, &rules)?;
        rules.push(rule);
    }
    Ok((rules, notes))
}

fn one_rule(draft: Draft, before: &[Rule]) -> Result<Rule, String> {
    let name = draft.name;
    let fine = !name.is_empty()
        && name.chars().count() <= NAME_MAX
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !fine {
        return Err(format!(
            "classes: the name `{}` must be 1 to {NAME_MAX} characters of a-z, 0-9 and -",
            quoted(&name)
        ));
    }
    if before.iter().any(|r| r.name == name) {
        return Err(format!("classes: the name `{name}` is used twice"));
    }
    let in_rule = |what: String| format!("classes: rule `{name}`: {what}");
    let reason = draft.reason;
    if reason.trim().is_empty()
        || reason.chars().count() > REASON_MAX
        || reason.chars().any(char::is_control)
    {
        return Err(in_rule(format!(
            "the reason must be 1 to {REASON_MAX} characters on one line"
        )));
    }
    if draft.paths.is_empty() || draft.paths.len() > GLOBS_MAX {
        return Err(in_rule(format!(
            "it needs 1 to {GLOBS_MAX} paths, not {}",
            draft.paths.len()
        )));
    }
    if draft.engines.len() > ENGINES_MAX {
        return Err(in_rule(format!(
            "it names {} engines; the most is {ENGINES_MAX}",
            draft.engines.len()
        )));
    }
    let mut globs = Vec::new();
    for path in &draft.paths {
        globs.push(
            Glob::parse(path)
                .map_err(|why| in_rule(format!("the path `{}` {why}", quoted(path))))?,
        );
    }
    let mut engines: Vec<String> = Vec::new();
    for engine in &draft.engines {
        CrewToken::new(engine.clone()).map_err(|_| {
            in_rule(format!(
                "`{}` is not an engine id (lowercase letters, digits, - and _)",
                quoted(engine)
            ))
        })?;
        if !engines.contains(engine) {
            engines.push(engine.clone());
        }
    }
    Ok(Rule {
        name,
        paths: draft.paths,
        globs,
        engines,
        reason,
    })
}
