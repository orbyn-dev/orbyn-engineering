//! The always-denied list, enforced in code (SPEC.md section 7.1, N1 to N10).

pub mod rules_git;
pub mod tools;
pub mod writes;

use std::path::Path;

use orbyn_contracts::{ActionKind, CrewPathPattern};

use super::shell::{self, Simple};
pub use rules_git::{n2, n3, n7, resolve_real_path, short_has};
pub use tools as hard_tools;
pub use writes::{n4_detail, writes, written};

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
pub struct Ctx<'a> {
    pub kind: ActionKind,
    pub target: String,
    pub text: String,
    pub paths: &'a [String],
    pub commands: Vec<Simple>,
    pub scene: &'a Scene<'a>,
    pub lease_base: Option<&'a Path>,
    pub read_only_tool: bool,
}

/// The first rule an action breaks, if any, given the N1 account/crew-route checker.
pub fn refuse_with(
    kind: ActionKind,
    target: &str,
    paths: &[String],
    scene: &Scene<'_>,
    account_refused: fn(ActionKind, &str, &[String]) -> bool,
) -> Option<Refusal> {
    refuse_in_with(&context(kind, target, paths, scene), account_refused)
}

/// What the rules and the tiers read about an action.
pub fn context<'a>(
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

pub fn refuse_in_with(
    ctx: &Ctx<'_>,
    account_refused: fn(ActionKind, &str, &[String]) -> bool,
) -> Option<Refusal> {
    if account_refused(ctx.kind, &ctx.target, ctx.paths) {
        return Some(Refusal {
            id: RULES[0].0,
            rule: RULES[0].1,
            detail: None,
        });
    }
    let order: [(usize, Rule); 9] = [
        (1, Rule::Flag(n2)),
        (6, Rule::Flag(n7)),
        (3, Rule::Detailed(n4_detail)),
        (4, Rule::Flag(tools::n5)),
        (5, Rule::Flag(tools::n6)),
        (7, Rule::Flag(tools::n8)),
        (8, Rule::Flag(tools::n9)),
        (9, Rule::Flag(tools::n10)),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(allowed_hosts: &[String]) -> Scene<'_> {
        Scene {
            worktree: Path::new("/work/tree"),
            protected: &[],
            allowed_hosts,
            data_dir: None,
            branch: Some("feature"),
            default_branch: Some("main"),
        }
    }

    #[test]
    fn n3_handles_bracketed_and_bare_ipv6_network_targets() {
        let allowed = vec!["2001:db8::1".to_owned()];
        let sc = scene(&allowed);

        // Loopback IPv6 targets (bracketed with/without port, and bare) are allowed.
        for ok in [
            "[::1]:8080",
            "[::1]:8080/health?v=1",
            "[::1]",
            "::1",
            "[2001:db8::1]:443/api",
            "2001:db8::1/api",
        ] {
            let ctx = context(ActionKind::Network, ok, &[], &sc);
            assert!(!n3(&ctx), "expected allowed IPv6 target: {ok}");
        }

        // Unlisted IPv6 targets (including leading `::` forms) and malformed brackets are refused.
        for bad in [
            "::ffff:198.51.100.1",
            "2001:db8::2",
            "[2001:db8::2]:443",
            "[::1",
            "[localhost]:80",
            "[::1]evil",
        ] {
            let ctx = context(ActionKind::Network, bad, &[], &sc);
            assert!(n3(&ctx), "expected refused target: {bad}");
        }
    }
}
