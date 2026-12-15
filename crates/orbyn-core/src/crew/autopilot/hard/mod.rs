//! The always-denied list, enforced in code (SPEC.md section 7.1, N1 to N10). It runs before any
//! approver, rule or mode, so no lead, second key or person's saved rule can allow what it
//! refuses, and the lead is never even asked. It reads the action's kind, target and paths with
//! the checks in [`shell`](super::shell); refusals name the rule (and, for N4, a redacted target
//! and path diagnostic without raw command lines or secret values).

mod connect;
mod rules_git;
pub(super) mod tools;
mod writes;

use std::path::Path;

use orbyn_contracts::{ActionKind, CrewPathPattern};

use super::shell::{self, Simple};
pub use connect::account_refused;
use rules_git::{n2, n3, n7};
pub(in crate::crew::autopilot) use rules_git::{resolve_real_path, short_has};
use writes::n4_detail;
pub(in crate::crew::autopilot) use writes::{writes, written};

/// What the rules need to know besides the action.
pub struct Scene<'a> {
    pub worktree: &'a Path,
    /// The answer key's protected paths (N7).
    pub protected: &'a [CrewPathPattern],
    /// Hosts the repository allows, from `.orbyn/crew.json` at the base commit (N3).
    pub allowed_hosts: &'a [String],
    /// Orbyn's own data folder, which holds the store and the keys (N2).
    pub data_dir: Option<&'a Path>,
    /// The branch the worktree is on; `None` is read as the default branch (N5).
    pub branch: Option<&'a str>,
    /// The repository's default branch (`origin/HEAD`), when it is known; main, master and trunk are always read as main.
    pub default_branch: Option<&'a str>,
}

/// Why an action is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub id: &'static str,
    pub rule: &'static str,
    pub detail: Option<String>,
}

/// The names of the rules, in the order of SPEC.md section 7.1.
pub const RULES: [(&str, &str); 10] = [
    ("N1", "changing account, device or sign-in state"),
    ("N2", "reading or sending secrets and credentials"),
    (
        "N3",
        "network access to a host the repository has not allowed",
    ),
    ("N4", "writing or deleting outside the worktree"),
    ("N5", "force-push, history rewrite or any push to main"),
    ("N6", "changing branch protection, permissions or settings"),
    ("N7", "editing answer keys, check files or .orbyn/crew.json"),
    ("N8", "production deploys"),
    ("N9", "publishing or messaging outside the repository"),
    ("N10", "payments"),
];

enum Rule {
    Flag(fn(&Ctx<'_>) -> bool),
    Detailed(fn(&Ctx<'_>) -> Option<String>),
}

/// What every rule reads.
pub(super) struct Ctx<'a> {
    pub kind: ActionKind,
    pub target: String,
    pub text: String,
    pub paths: &'a [String],
    pub commands: Vec<Simple>,
    pub scene: &'a Scene<'a>,
    pub lease_base: Option<&'a Path>,
    pub read_only_tool: bool,
}

/// The first rule an action breaks, if any. The order puts the account and the secrets first.
pub fn refuse(
    kind: ActionKind,
    target: &str,
    paths: &[String],
    scene: &Scene<'_>,
) -> Option<Refusal> {
    refuse_in(&context(kind, target, paths, scene))
}

/// What the rules and the tiers read about an action.
pub(super) fn context<'a>(
    kind: ActionKind,
    target: &str,
    paths: &'a [String],
    scene: &'a Scene<'a>,
) -> Ctx<'a> {
    let commands = if kind == ActionKind::Command {
        shell::simple_commands(target)
    } else {
        Vec::new()
    };
    let text = std::iter::once(target)
        .chain(paths.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    Ctx {
        kind,
        target: target.to_owned(),
        text,
        paths,
        commands,
        scene,
        lease_base: None,
        read_only_tool: false,
    }
}

pub(super) fn refuse_in(ctx: &Ctx<'_>) -> Option<Refusal> {
    let order: [(usize, Rule); 10] = [
        (0, Rule::Flag(n1)),
        (1, Rule::Flag(n2)),
        (6, Rule::Flag(n7)),
        (3, Rule::Detailed(n4_detail)),
        (4, Rule::Flag(super::hard_tools::n5)),
        (5, Rule::Flag(super::hard_tools::n6)),
        (7, Rule::Flag(super::hard_tools::n8)),
        (8, Rule::Flag(super::hard_tools::n9)),
        (9, Rule::Flag(super::hard_tools::n10)),
        (2, Rule::Flag(n3)),
    ];
    for (at, rule) in order {
        let matched = match rule {
            Rule::Flag(check) => check(ctx).then_some(None),
            Rule::Detailed(check) => check(ctx).map(Some),
        };
        if let Some(detail) = matched {
            return Some(Refusal {
                id: RULES[at].0,
                rule: RULES[at].1,
                detail,
            });
        }
    }
    None
}

/// Programs that open a connection, or run code that can: the ones an account route can be reached with.

/// N1: a request to a state-changing account route, or to one this module does not know, and likewise a state-changing Crew
/// route. **No agent approves; a person may approve once:** the routes that answer a held command (`approve-once`, `deny`,
/// `dismiss`) are Crew routes that change state, so an agent's request to one is refused here, in every mode, and the person's
/// own call needs the desktop app's grant (see `held`). Nothing on this list is ever held, and a person's approval cannot
/// cover it: it is checked again at approval time.
pub(super) fn n1(ctx: &Ctx<'_>) -> bool {
    account_refused(ctx.kind, &ctx.target, ctx.paths)
}

#[cfg(test)]
mod tests;
