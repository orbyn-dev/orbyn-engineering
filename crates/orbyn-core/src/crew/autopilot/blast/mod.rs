//! The blast-radius guard (slice 4i): a destructive command against a production-linked target always needs a second key, even in
//! Full, and a person may always approve it alone, once. This module only reads a command: it finds the destructive category, the
//! targets the command reaches, and judges each target against this device's two lists. It runs nothing and changes nothing.
//!
//! **Heuristic, not a sandbox.** The categories and their patterns are built in (a repository file cannot add or remove one), but a
//! command is read as text: a shell wrapper the parser does not unwrap, an alias, a function, a script the command runs, or a file
//! given to `psql -f` is not read. The guard fails closed where it can see that it cannot tell: a target that is a variable, a tool
//! whose default target is remote and that names none, and an unreadable command that holds a destructive word and a non-local word.
//!
//! N8 (kubectl delete, terraform destroy, helm uninstall) and N3 stay above the guard in the review order: they are refused
//! before this module runs and are never held. A target is **local** when it is loopback, a unix socket, a file or a path (the
//! worktree is N4's), the local Docker socket or `default` context, or a git remote whose URL is a local path. Anything else is
//! production-linked unless this device's `safe` list names it; the `prod` list forces a target production-linked and wins over `safe`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use orbyn_contracts::{GuardCategory, GuardList, GuardTarget, GuardTargetKind};
use regex::Regex;

use super::hard::Ctx;
use super::shell::{Simple, simple_commands};

use cloud::{destructive_words, unparsed};
use scan::*;

/// What the guard needs besides the command: this device's two lists and the worktree's git remotes (name to every push URL).
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub prod: Vec<GuardTarget>,
    pub safe: Vec<GuardTarget>,
    pub remotes: HashMap<String, Vec<String>>,
}

impl Facts {
    /// Splits the stored entries into the two lists.
    pub fn new(entries: Vec<GuardTarget>, remotes: HashMap<String, Vec<String>>) -> Self {
        let (prod, safe) = entries
            .into_iter()
            .partition(|entry| entry.list == GuardList::Prod);
        Self {
            prod,
            safe,
            remotes,
        }
    }
}

/// How one target was judged.
#[derive(Clone, Debug, PartialEq)]
pub enum Class {
    /// Loopback, a socket, a path or the local daemon.
    Local,
    /// On the `safe` list.
    Safe(GuardTarget),
    /// On the `prod` list: production-linked whatever else is true of it.
    Prod(GuardTarget),
    /// Not local and on no list: production-linked.
    Remote,
    /// A variable, or none named where the tool's default is remote: production-linked, because it is not known.
    Unresolved,
    /// A name that only describes the command (a bucket, a region); it never makes a command guarded unless the `prod` list names it.
    Info,
}

impl Class {
    fn production(&self) -> bool {
        matches!(self, Self::Prod(_) | Self::Remote | Self::Unresolved)
    }
}

/// One target of a command and what became of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub kind: GuardTargetKind,
    /// The name as the command gives it (no credentials), or `unresolved` / `not named`.
    pub name: String,
    pub class: Class,
    /// A hash of what it resolved from (a git remote's URL), when it resolved from something.
    pub ident: Option<String>,
}

/// What the guard found in a command: its category and every target judged.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub category: GuardCategory,
    pub matched_by: String,
    pub targets: Vec<Judged>,
}

impl Found {
    /// Whether any target is production-linked.
    pub fn guarded(&self) -> bool {
        self.targets.iter().any(|t| t.class.production())
    }

    /// The targets that matter, for a line a person reads: the production-linked ones, else all.
    pub fn shown_target(&self) -> String {
        let pick: Vec<&Judged> = if self.guarded() {
            self.targets
                .iter()
                .filter(|t| t.class.production())
                .collect()
        } else {
            self.targets.iter().collect()
        };
        let text = pick
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if text.is_empty() {
            "local".to_owned()
        } else {
            text.chars().take(200).collect()
        }
    }

    /// Every target as `kind:name` (with a hash of what it resolved from, if any), sorted: what an approval is bound to, so a target
    /// that changes after the command was held (a `git remote set-url`) is a different command.
    pub fn resolved(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .targets
            .iter()
            .map(|t| match &t.ident {
                Some(ident) => format!("{:?}:{}#{ident}", t.kind, t.name),
                None => format!("{:?}:{}", t.kind, t.name),
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// The list entry that decided the verdict, when one did: a `prod` entry first, then a `safe` one.
    pub fn entry(&self) -> Option<&GuardTarget> {
        self.targets
            .iter()
            .find_map(|t| match &t.class {
                Class::Prod(entry) => Some(entry),
                _ => None,
            })
            .or_else(|| {
                self.targets.iter().find_map(|t| match &t.class {
                    Class::Safe(entry) => Some(entry),
                    _ => None,
                })
            })
    }
}

/// A command the guard holds: what it is, where it points and what matched.
#[derive(Clone, Debug, PartialEq)]
pub struct Blast {
    pub category: GuardCategory,
    pub target: String,
    pub matched_by: String,
    /// `prod` when the `prod` list forced it, else `none`.
    pub list: &'static str,
    /// [`Found::resolved`]: the targets an approval is bound to.
    pub resolved: Vec<String>,
}

/// What the guard holds, if anything: the first destructive reading with a production-linked target.
pub fn blast(ctx: &Ctx<'_>, facts: &Facts) -> Option<Blast> {
    let found = inspect(ctx, facts)?;
    if !found.guarded() {
        return None;
    }
    Some(Blast {
        category: found.category,
        target: found.shown_target(),
        matched_by: found.matched_by.clone(),
        resolved: found.resolved(),
        list: if found
            .targets
            .iter()
            .any(|t| matches!(t.class, Class::Prod(_)))
        {
            "prod"
        } else {
            "none"
        },
    })
}

/// Every destructive reading of the command, judged; the first guarded one, else the first. `None` is not destructive.
pub fn inspect(ctx: &Ctx<'_>, facts: &Facts) -> Option<Found> {
    if ctx.kind != orbyn_contracts::ActionKind::Command {
        return None;
    }
    let mut raws = Vec::new();
    for command in &ctx.commands {
        read(command, &ctx.target, None, &mut raws);
    }
    if raws.is_empty() {
        raws.extend(unparsed(ctx));
    }
    let mut found: Vec<Found> = raws.into_iter().map(|raw| judge(raw, facts)).collect();
    let at = found.iter().position(Found::guarded).unwrap_or(0);
    (!found.is_empty()).then(|| found.swap_remove(at))
}

// ---- reading -------------------------------------------------------------------------------------------------------------

/// A target as a command gives it, before it is judged.
#[derive(Clone, Debug)]
pub(super) struct Raw {
    kind: GuardTargetKind,
    name: String,
    /// Known local (loopback, socket, path, the local daemon).
    local: bool,
    /// Only describes the command (a bucket, a region).
    info: bool,
    /// None was named where the tool's default is remote.
    missing: bool,
    /// What the target resolved from, hashed (a git remote's URL), so a change of it is a change of target.
    ident: Option<String>,
}

impl Raw {
    pub(super) fn host(name: &str) -> Self {
        let (name, local) = host_of(name);
        Self {
            kind: GuardTargetKind::Host,
            name,
            local,
            info: false,
            missing: false,
            ident: None,
        }
    }

    pub(super) fn named(kind: GuardTargetKind, name: &str) -> Self {
        Self {
            kind,
            name: name.trim().to_lowercase(),
            local: false,
            info: false,
            missing: false,
            ident: None,
        }
    }

    pub(super) fn info(kind: GuardTargetKind, name: &str) -> Self {
        Self {
            info: true,
            ..Self::named(kind, name)
        }
    }

    pub(super) fn missing(kind: GuardTargetKind) -> Self {
        Self {
            kind,
            name: "not named".to_owned(),
            local: false,
            info: false,
            missing: true,
            ident: None,
        }
    }

    pub(super) fn local() -> Self {
        Self {
            kind: GuardTargetKind::Host,
            name: "local".to_owned(),
            local: true,
            info: false,
            missing: false,
            ident: None,
        }
    }
}

/// A destructive command read, with the targets it reaches.
pub(super) struct Read {
    pub(super) category: GuardCategory,
    pub(super) matched_by: String,
    pub(super) targets: Vec<Raw>,
}

pub(super) fn variable(word: &str) -> bool {
    word.contains('$') || word.contains('`') || word.starts_with('%')
}

/// Whether one host word is local: `localhost`, or an IP literal that is a loopback address (127.0.0.0/8, `::1`). Nothing else is, so
/// `127.evil.com`, `127.0.0.1.evil.com` and `0.0.0.0` are not.
pub(super) fn is_loopback(host: &str) -> bool {
    let host = host.trim().trim_matches(['[', ']']);
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// One `host[:port]` word: lowercase, no port, no brackets. The second is whether it is local. An empty word and a path are a unix
/// socket.

// ---- judging -------------------------------------------------------------------------------------------------------------

/// Whether `pattern` (a name, or `*.suffix` for the suffix and what is under it) names `name`.
pub fn pattern_matches(pattern: &str, name: &str) -> bool {
    let name = name.trim().trim_matches(['[', ']']).to_lowercase();
    let pattern = pattern.trim().to_lowercase();
    match pattern.strip_prefix("*.") {
        Some(suffix) => name == suffix || name.ends_with(&format!(".{suffix}")),
        None => name == pattern,
    }
}

fn listed(entries: &[GuardTarget], kind: GuardTargetKind, name: &str) -> Option<GuardTarget> {
    entries
        .iter()
        .find(|e| e.kind == kind && pattern_matches(&e.pattern, name))
        .cloned()
}

fn judge(read: Read, facts: &Facts) -> Found {
    let targets = read
        .targets
        .into_iter()
        .flat_map(|raw| judge_one(raw, facts))
        .collect();
    Found {
        category: read.category,
        matched_by: read.matched_by,
        targets,
    }
}

fn judge_one(raw: Raw, facts: &Facts) -> Vec<Judged> {
    // A git remote travels as its word and is resolved here, from the worktree's own remotes: every push URL of it.
    if let Some(word) = raw.name.strip_prefix("remote:") {
        return resolve_remote(word, &facts.remotes)
            .into_iter()
            .map(|r| judge_plain(r, facts))
            .collect();
    }
    vec![judge_plain(raw, facts)]
}

fn judge_plain(raw: Raw, facts: &Facts) -> Judged {
    let judged = |class| Judged {
        kind: raw.kind,
        name: raw.name.clone(),
        class,
        ident: raw.ident.clone(),
    };
    if raw.missing || variable(&raw.name) {
        return judged(Class::Unresolved);
    }
    if let Some(entry) = listed(&facts.prod, raw.kind, &raw.name) {
        return judged(Class::Prod(entry));
    }
    if raw.local {
        return judged(Class::Local);
    }
    if raw.info {
        return judged(Class::Info);
    }
    match listed(&facts.safe, raw.kind, &raw.name) {
        Some(entry) => judged(Class::Safe(entry)),
        None => judged(Class::Remote),
    }
}

/// A git remote word as the targets it pushes to: a URL or path given directly, or every push URL of a name in the worktree's
/// remotes. A name that is not there is unresolved.
fn resolve_remote(word: &str, remotes: &HashMap<String, Vec<String>>) -> Vec<Raw> {
    let direct = word.contains('/') || word.contains(':') || word.ends_with(".git");
    let urls: Vec<String> = if direct {
        vec![word.to_owned()]
    } else {
        remotes.get(word).cloned().unwrap_or_default()
    };
    if urls.is_empty() {
        return vec![Raw::missing(GuardTargetKind::Host)];
    }
    let mut out = Vec::new();
    for url in urls {
        let url = url.trim();
        let ident = Some(crate::util::sha256_hex(url.as_bytes())[..16].to_owned());
        let mut found = if url.starts_with('/')
            || url.starts_with("./")
            || url.starts_with("../")
            || url.starts_with("file://")
            || url
                .as_bytes()
                .get(1..3)
                .is_some_and(|b| b == b":\\" || b == b":/")
        {
            vec![Raw::local()]
        } else {
            let hosts = remote_hosts(url);
            if !hosts.is_empty() {
                hosts
            } else if url.contains(':') {
                // Not a URL and not a path: not known.
                vec![Raw::missing(GuardTargetKind::Host)]
            } else {
                // A bare relative path (`../mirror.git`, `mirror`) is a local path.
                vec![Raw::local()]
            }
        };
        for raw in &mut found {
            raw.ident = ident.clone();
        }
        out.extend(found);
    }
    out
}

/// Reads every push URL of each remote of a worktree (`git remote get-url --push --all`, which applies `pushurl`, `insteadOf` and
/// `pushInsteadOf`), hardened as the other reads of a worker's repository are. A remote that cannot be read is left out, which the
/// guard reads as unresolved.
pub(super) async fn read_remotes(worktree: &Path) -> HashMap<String, Vec<String>> {
    use crate::source_control::git::{git_hardened, text};
    let mut found = HashMap::new();
    let Ok(listed) = git_hardened(worktree, &["remote"]).await else {
        return found;
    };
    for name in text(&listed).lines().take(20) {
        let name = name.trim();
        if name.is_empty() || name.starts_with('-') || name.len() > 100 {
            continue;
        }
        if let Ok(urls) =
            git_hardened(worktree, &["remote", "get-url", "--push", "--all", name]).await
        {
            let urls: Vec<String> = text(&urls)
                .lines()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .take(10)
                .collect();
            found.insert(name.to_owned(), urls);
        }
    }
    found
}

mod cloud;
mod scan;
mod sql;
mod ssh;
#[cfg(test)]
mod tests;
