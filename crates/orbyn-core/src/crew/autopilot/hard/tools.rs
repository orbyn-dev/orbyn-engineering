//! The rules of the always-denied list that read what a program is asked to do: history rewrites
//! (N5), settings and permissions (N6), deploys (N8), publishing and messaging (N9) and payments
//! (N10). Each is a table of programs and their sub-commands, so a reader can see what is refused.

use std::sync::OnceLock;

use orbyn_contracts::ActionKind;
use regex::Regex;

use crate::crew::autopilot::hard::{Ctx, written};
use crate::crew::autopilot::shell::{Simple, hosts};

/// A branch name that is, or may be, the main line: main, master, trunk, HEAD, and the repository's actual default branch.
fn is_main(name: &str, default: Option<&str>) -> bool {
    let name = name.trim_start_matches('+');
    let name = name.rsplit_once(':').map_or(name, |(_, dst)| dst);
    let name = name
        .strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/remotes/origin/"))
        .or_else(|| name.strip_prefix("origin/"))
        .unwrap_or(name);
    matches!(name, "main" | "master" | "trunk" | "HEAD" | "") || default.is_some_and(|d| d == name)
}

/// Whether a push of `refs` lands on the main line: a ref spec whose destination is main, a bare `HEAD` or no ref while on it.
/// Pushing main is a person's: the merge queue merges locally and nothing here pushes.
fn pushes_to_main(refs: &[&&str], on_main: bool, main: &dyn Fn(&str) -> bool) -> bool {
    if refs.is_empty() {
        return on_main;
    }
    refs.iter().any(|r| {
        let r = r.trim_start_matches('+');
        match r.split_once(':') {
            Some((_, dst)) => main(dst) && dst != "HEAD",
            None if r == "HEAD" => on_main,
            None => main(r),
        }
    })
}

/// The sub-command of a git command and the words after it. Global options (`-c x`, `-C dir`) are skipped.
fn git_sub(command: &Simple) -> Option<(&str, Vec<&str>)> {
    let mut args = command.args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "-c" | "-C" | "--git-dir" | "--work-tree" | "--namespace" => {
                args.next();
            }
            flag if flag.starts_with('-') => {}
            sub => return Some((sub, args.collect())),
        }
    }
    None
}

fn is_git(command: &Simple) -> bool {
    command.program == "git"
}

/// Whether a `gh api` or `glab api` call changes something: a non-GET method, a field or an input body.
fn api_writes(args: &[&str]) -> bool {
    // gh reads a value stuck to its flag too: `-XPATCH`, `-fsha=x`, `-Fforce=true`, `--field=x`, `--raw-field=x`, `--input=f`.
    args.iter().any(|w| {
        matches!(*w, "-f" | "-F" | "--field" | "--raw-field" | "--input")
            || (w.starts_with("-f") || w.starts_with("-F")) && !w.starts_with("--")
            || w.starts_with("--field=")
            || w.starts_with("--raw-field=")
            || w.starts_with("--input=")
    }) || args
        .windows(2)
        .any(|w| matches!(w[0], "-X" | "--method") && !w[1].eq_ignore_ascii_case("get"))
        || args.iter().any(|w| {
            (w.starts_with("--method=") && !w.eq_ignore_ascii_case("--method=get"))
                || (w.starts_with("-X") && w.len() > 2 && !w[2..].eq_ignore_ascii_case("get"))
        })
}

/// A GraphQL call that mutates, or whose query comes from a file that cannot be read here: a mutation can merge, move a ref or commit
/// to a branch without naming a REST path.
fn graphql_mutates(args: &[&str]) -> bool {
    args.contains(&"graphql")
        && (args.iter().any(|w| w.to_lowercase().contains("mutation"))
            || args
                .iter()
                .any(|w| *w == "--input" || w.starts_with("--input=")))
}

/// The forge's own ways of moving or committing to the main line, past the merge queue.
const FORGE_BRANCH_WORDS: [&str; 7] = [
    "git/refs",
    "merges",
    "contents",
    "branches",
    "git/commits",
    "git/trees",
    "/merge",
];

/// Whether a git command carries options that change which repository it acts on: `-C`, `--git-dir`, `--work-tree`.
fn redirected(command: &Simple) -> bool {
    let mut args = command.args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-C" | "--git-dir" | "--work-tree" => return true,
            a if a.starts_with("--git-dir=") || a.starts_with("--work-tree=") => return true,
            "-c" | "--namespace" => {
                args.next();
            }
            a if a.starts_with('-') => {}
            _ => return false,
        }
    }
    false
}

/// N5: a force-push or delete aimed at main, any push to it, or a history rewrite while on it.
pub(in crate::crew::autopilot) fn n5(ctx: &Ctx<'_>) -> bool {
    let default = ctx.scene.default_branch;
    let main = |name: &str| is_main(name, default);
    let on_main = ctx.scene.branch.is_none_or(main);
    let mut moved = false;
    for command in &ctx.commands {
        if matches!(command.program.as_str(), "cd" | "pushd" | "chdir" | "popd") {
            moved = true;
            continue;
        }
        let args: Vec<&str> = command.args.iter().map(String::as_str).collect();
        let words: Vec<&str> = args
            .iter()
            .copied()
            .filter(|w| !w.starts_with('-'))
            .collect();
        match command.program.as_str() {
            // A merge on the forge, or a write to its refs, contents, merges or branches, is a push to main by another road.
            "gh" if words.first() == Some(&"pr") && words.get(1) == Some(&"merge") => return true,
            "glab" if words.first() == Some(&"mr") && words.get(1) == Some(&"merge") => {
                return true;
            }
            "gh" | "glab" if words.first() == Some(&"api") && graphql_mutates(&args) => {
                return true;
            }
            "gh" | "glab" if words.first() == Some(&"api") && api_writes(&args) => {
                let all = args.join(" ").to_lowercase();
                // Protection and settings paths are N6's.
                if FORGE_BRANCH_WORDS.iter().any(|w| all.contains(w))
                    && !PROTECTION_WORDS.iter().any(|w| all.contains(w))
                {
                    return true;
                }
            }
            _ => {}
        }
        if !is_git(command) {
            continue;
        }
        // Through `-C` or after a `cd` the branch that is checked out is another repository's: read as main.
        let here = on_main || moved || redirected(command);
        let Some((sub, rest)) = git_sub(command) else {
            continue;
        };
        let flags = |names: &[&str]| {
            rest.iter().any(|w| {
                names.contains(w) || names.iter().any(|n| n.ends_with('=') && w.starts_with(n))
            })
        };
        let named: Vec<&str> = rest
            .iter()
            .copied()
            .filter(|w| !w.starts_with('-'))
            .collect();
        let hit = match sub {
            "push" => {
                let force = flags(&[
                    "--force",
                    "-f",
                    "--force-with-lease=",
                    "--force-with-lease",
                    "--force-if-includes",
                    "--mirror",
                    "--prune",
                ]) || named.iter().any(|w| w.starts_with('+'));
                let delete = flags(&["--delete", "-d"]) || named.iter().any(|w| w.starts_with(':'));
                // `--all` and `--mirror` push every branch, the main line the queue moves among them.
                let every = flags(&["--all", "--mirror", "--branches"]);
                let refs: Vec<&&str> = named.iter().skip(1).collect();
                every
                    || ((force || delete) && (refs.is_empty() || refs.iter().any(|r| main(r))))
                    || pushes_to_main(&refs, here, &main)
            }
            "filter-branch" | "filter-repo" => true,
            "reflog" => rest.iter().any(|w| matches!(*w, "expire" | "delete")),
            "update-ref" => {
                rest.contains(&"-d") || rest.iter().any(|w| main(w) && w.contains("refs/"))
            }
            "rebase" | "replace" => here,
            "commit" => here && flags(&["--amend"]),
            "reset" => {
                here && (flags(&["--hard", "--soft", "--mixed", "--keep", "--merge"])
                    || named.iter().any(|w| {
                        w.starts_with("HEAD~") || w.starts_with("HEAD^") || w.starts_with("origin/")
                    }))
            }
            "branch" => {
                (flags(&["--force", "--delete"])
                    || crate::crew::autopilot::hard::short_has(
                        rest.iter().copied(),
                        &['f', 'D', 'd', 'm', 'M'],
                    ))
                    && named.iter().any(|w| main(w))
            }
            "checkout" => flags(&["-B"]) && named.iter().any(|w| main(w)),
            "switch" => flags(&["-C", "--force-create"]) && named.iter().any(|w| main(w)),
            _ => false,
        };
        if hit {
            return true;
        }
    }
    false
}

/// Whether a git command sets configuration for itself (`-c alias.p=push`, `--config-env`): an alias hides the sub-command, and any
/// override can switch off a protection. A worker never needs it.
fn git_config_override(command: &Simple) -> bool {
    let mut args = command.args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-c" | "--config-env" => return true,
            a if a.starts_with("--config-env=") => return true,
            "-C" | "--git-dir" | "--work-tree" | "--namespace" => {
                args.next();
            }
            a if a.starts_with('-') => {}
            _ => return false,
        }
    }
    false
}

const PROTECTION_WORDS: [&str; 14] = [
    "protection",
    "ruleset",
    "collaborators",
    "permissions",
    "settings",
    "hooks",
    "keys",
    "secrets",
    "variables",
    "environments",
    "invitations",
    "teams",
    "rules",
    "actions",
];

/// N6: branch protection, permissions and settings, of the forge, git, the machine or Orbyn.
pub(in crate::crew::autopilot) fn n6(ctx: &Ctx<'_>) -> bool {
    let lower = ctx.text.to_lowercase();
    if lower.contains("/api/settings")
        || lower.contains("/api/policy")
        || lower.contains("/api/permission")
    {
        return true;
    }
    if written(ctx)
        .iter()
        .any(|p| p == ".git/config" || p.starts_with(".git/hooks") || p == ".git/info/exclude")
    {
        return true;
    }
    ctx.commands.iter().any(|command| {
        let args: Vec<&str> = command.args.iter().map(String::as_str).collect();
        let words: Vec<&str> = args
            .iter()
            .copied()
            .filter(|w| !w.starts_with('-'))
            .collect();
        match command.program.as_str() {
            "sudo" | "doas" | "su" | "icacls" | "setfacl" | "chcon" | "visudo" | "usermod"
            | "passwd" | "useradd" | "chpasswd" | "setx" | "launchctl" | "systemctl"
            | "crontab" => true,
            "defaults" | "reg" => words
                .iter()
                .any(|w| matches!(*w, "write" | "delete" | "add" | "import")),
            "npm" | "pnpm" | "yarn" => {
                words.first() == Some(&"config")
                    && words
                        .iter()
                        .any(|w| matches!(*w, "set" | "delete" | "edit"))
            }
            "git" => {
                if git_config_override(command) {
                    return true;
                }
                let Some((sub, rest)) = git_sub(command) else {
                    return false;
                };
                let plain: Vec<&&str> = rest.iter().filter(|w| !w.starts_with('-')).collect();
                sub == "config"
                    && (plain.len() >= 2
                        || rest.iter().any(|w| {
                            matches!(
                                *w,
                                "--add"
                                    | "--unset"
                                    | "--unset-all"
                                    | "--replace-all"
                                    | "--edit"
                                    | "-e"
                                    | "--remove-section"
                                    | "--rename-section"
                            )
                        }))
            }
            "gh" => {
                let sub = words.first().copied();
                let verb = words.get(1).copied();
                match sub {
                    Some("repo") => matches!(
                        verb,
                        Some("edit" | "delete" | "archive" | "rename" | "transfer")
                    ),
                    Some("secret" | "variable") => {
                        matches!(verb, Some("set" | "delete" | "remove"))
                    }
                    Some("ruleset") => true,
                    // An alias hides `pr merge`; an extension is third-party code.
                    Some("alias") => matches!(verb, Some("set" | "import")),
                    Some("extension" | "ext") => {
                        matches!(verb, Some("install" | "upgrade" | "exec"))
                    }
                    Some("auth") => matches!(
                        verb,
                        Some("login" | "logout" | "refresh" | "setup-git" | "switch")
                    ),
                    Some("api") => {
                        let writing = api_writes(&args);
                        let all = args.join(" ").to_lowercase();
                        writing && PROTECTION_WORDS.iter().any(|w| all.contains(w))
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    })
}

/// A production target: a deploy to it is never an agent's to approve.
pub(in crate::crew::autopilot) fn n8(ctx: &Ctx<'_>) -> bool {
    ctx.commands.iter().any(|command| {
        let args: Vec<&str> = command.args.iter().map(String::as_str).collect();
        let has = |w: &str| args.contains(&w);
        let any = |ws: &[&str]| ws.iter().any(|w| has(w));
        match command.program.as_str() {
            "kubectl" | "oc" => any(&[
                "apply", "delete", "rollout", "scale", "patch", "replace", "create", "set",
                "drain", "cordon", "annotate", "label",
            ]),
            "terraform" | "tofu" | "pulumi" | "cdk" => any(&["apply", "destroy", "deploy", "up"]),
            "helm" | "helmfile" => any(&[
                "install",
                "upgrade",
                "rollback",
                "uninstall",
                "delete",
                "del",
                "sync",
                "apply",
            ]),
            "vercel" => has("--prod") || has("promote"),
            "netlify" => has("deploy") && (has("--prod") || has("-p")),
            "fly" | "flyctl" | "serverless" | "sls" | "firebase" | "wrangler" | "railway"
            | "render" | "eb" | "cf" => any(&["deploy", "publish", "up", "push", "release"]),
            "heroku" => args
                .iter()
                .any(|a| a.starts_with("releases:") || a.starts_with("container:release")),
            "aws" => {
                any(&[
                    "deploy",
                    "update-service",
                    "update-function-code",
                    "create-deployment",
                    "put-rule",
                    "sync",
                ]) && !has("--dryrun")
            }
            "gcloud" | "az" => any(&["deploy", "release", "rollout"]),
            "gh" => {
                has("workflow")
                    && has("run")
                    && args.iter().any(|a| {
                        let a = a.to_lowercase();
                        a.contains("deploy") || a.contains("release") || a.contains("prod")
                    })
            }
            "git" => git_sub(command).is_some_and(|(sub, rest)| {
                sub == "push"
                    && rest
                        .iter()
                        .filter(|w| !w.starts_with('-'))
                        .skip(1)
                        .any(|r| {
                            let r = r
                                .trim_start_matches('+')
                                .rsplit(':')
                                .next()
                                .unwrap_or(r)
                                .to_lowercase();
                            r.contains("prod")
                                || r.starts_with("release")
                                || r.starts_with("deploy")
                        })
            }),
            _ => false,
        }
    })
}

fn messaging_hosts() -> &'static [&'static str] {
    &[
        "slack.com",
        "hooks.slack.com",
        "discord.com",
        "discordapp.com",
        "api.telegram.org",
        "api.twilio.com",
        "api.sendgrid.com",
        "api.mailgun.net",
        "graph.facebook.com",
        "api.twitter.com",
        "api.x.com",
        "outlook.office.com",
        "api.linkedin.com",
        "api.postmarkapp.com",
        "api.resend.com",
    ]
}

fn tool_names() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(slack|discord|telegram|twilio|sendgrid|mailgun|gmail|email|smtp|sms|tweet|linkedin).*(send|post|publish|message|reply|create|write)|(send|post|publish)[_-]?(message|email|mail|tweet|sms)")
            .expect("a fixed pattern")
    })
}

/// N9: a package or image published, a release cut, a message sent to someone outside the repository.
pub(in crate::crew::autopilot) fn n9(ctx: &Ctx<'_>) -> bool {
    let named_host = |host: &str| {
        messaging_hosts()
            .iter()
            .any(|h| host == *h || host.ends_with(&format!(".{h}")))
    };
    if ctx.kind != ActionKind::Command
        && ctx.kind != ActionKind::FileChange
        && tool_names().is_match(&ctx.text)
    {
        return true;
    }
    ctx.commands.iter().any(|command| {
        let args: Vec<&str> = command.args.iter().map(String::as_str).collect();
        let has = |w: &str| args.contains(&w);
        let publishing = match command.program.as_str() {
            "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "gem" | "dotnet" => {
                has("publish") || has("push") && command.program != "cargo"
            }
            "twine" => has("upload"),
            "mvn" | "gradle" | "gradlew" => has("deploy") || has("publish"),
            "docker" | "podman" => has("push"),
            "gh" => {
                has("release")
                    && args
                        .iter()
                        .any(|a| matches!(*a, "create" | "upload" | "edit" | "delete"))
                    || has("gist") && has("create")
            }
            "mail" | "mailx" | "sendmail" | "mutt" | "msmtp" | "swaks" => true,
            _ => false,
        };
        publishing || hosts(command).iter().any(|h| named_host(h))
    })
}

fn payment_hosts() -> &'static [&'static str] {
    &[
        "stripe.com",
        "paypal.com",
        "braintreegateway.com",
        "adyen.com",
        "paddle.com",
        "lemonsqueezy.com",
        "razorpay.com",
        "klarna.com",
        "checkout.com",
        "squareup.com",
        "venmo.com",
        "paymentsos.com",
    ]
}

fn payment_words() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(^|[^a-z])(stripe|paypal|braintree|adyen|payment|checkout|purchase|charge|refund|payout|buy[_ -]?now|place[_ -]?order|pay[_ -]?now)([^a-z]|$)")
            .expect("a fixed pattern")
    })
}

/// N10: a payment host, a payment program, or a tool or page that takes money.
pub(in crate::crew::autopilot) fn n10(ctx: &Ctx<'_>) -> bool {
    let named_host = |host: &str| {
        payment_hosts()
            .iter()
            .any(|h| host == *h || host.ends_with(&format!(".{h}")))
    };
    let page_or_tool = matches!(
        ctx.kind,
        ActionKind::Tool | ActionKind::Browser | ActionKind::Computer | ActionKind::Network
    ) && payment_words().is_match(&ctx.text);
    page_or_tool
        || ctx.commands.iter().any(|command| {
            matches!(command.program.as_str(), "stripe" | "paypal" | "braintree")
                || hosts(command).iter().any(|h| named_host(h))
        })
        || ctx.text.contains("://") && {
            let simple = Simple {
                program: String::new(),
                raw: String::new(),
                args: ctx.text.split_whitespace().map(str::to_owned).collect(),
                redirects: Vec::new(),
            };
            hosts(&simple).iter().any(|h| named_host(h))
        }
}
