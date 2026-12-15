use std::sync::OnceLock;

use orbyn_contracts::{GuardCategory, GuardTargetKind};
use regex::Regex;

use super::scan::{
    cluster, env_names, env_values, flag_values, has_flag, hosts, positional, url_hosts,
};
use super::{Raw, Read, variable};
use crate::crew::autopilot::hard::Ctx;
use crate::crew::autopilot::shell::Simple;

// ---- cloud ---------------------------------------------------------------------------------------------------------------

fn cloud_endpoint_local(args: &[String]) -> bool {
    flag_values(args, &["--endpoint-url", "--endpoint"])
        .iter()
        .any(|value| url_hosts(value).is_some_and(|all| all.iter().all(|raw| raw.local)))
}

pub(super) fn aws(command: &Simple, text: &str, over: Option<&[Raw]>) -> Option<Read> {
    let args = &command.args;
    let words = positional(
        args,
        &[
            "--profile",
            "--region",
            "--endpoint-url",
            "--output",
            "--query",
            "--cli-read-timeout",
            "--cli-connect-timeout",
            "--cli-binary-format",
            "--ca-bundle",
            "--color",
            "--endpoint",
        ],
    );
    let (service, action) = (words.first().copied()?, words.get(1).copied().unwrap_or(""));
    let matched_by = match (service, action) {
        ("s3", "rm" | "rb") => format!("aws s3 {action}"),
        ("s3", "sync" | "cp" | "mv") if has_flag(args, "--delete") => {
            "aws s3 sync --delete".to_owned()
        }
        (_, a) if a.starts_with("delete-") || a.starts_with("terminate-") => {
            format!("aws {service} {a}")
        }
        _ => return None,
    };
    if let Some(over) = over {
        return Some(Read {
            category: GuardCategory::Cloud,
            matched_by,
            targets: over.to_vec(),
        });
    }
    let mut targets: Vec<Raw> = Vec::new();
    let profiles: Vec<String> = flag_values(args, &["--profile"])
        .into_iter()
        .chain(env_values(text, &["AWS_PROFILE", "AWS_DEFAULT_PROFILE"]))
        .collect();
    targets.extend(
        profiles
            .iter()
            .map(|p| Raw::named(GuardTargetKind::Profile, p)),
    );
    for arg in args {
        if let Some(rest) = arg.strip_prefix("s3://") {
            targets.push(Raw::info(
                GuardTargetKind::Bucket,
                rest.split('/').next().unwrap_or(rest),
            ));
        }
    }
    for bucket in flag_values(args, &["--bucket"]) {
        targets.push(Raw::info(GuardTargetKind::Bucket, &bucket));
    }
    if cloud_endpoint_local(args) {
        for t in &mut targets {
            t.local = true;
        }
        if targets.is_empty() {
            targets.push(Raw::local());
        }
    } else if profiles.is_empty() {
        // No profile: the default one is used, which is not known here.
        targets.push(Raw::missing(GuardTargetKind::Profile));
    }
    // Static keys, a session token or an endpoint in the environment override whatever profile is named: the account is unknown.
    if env_names(text).iter().any(|name| {
        matches!(
            name.as_str(),
            "AWS_ACCESS_KEY_ID"
                | "AWS_SECRET_ACCESS_KEY"
                | "AWS_SESSION_TOKEN"
                | "AWS_CONFIG_FILE"
                | "AWS_SHARED_CREDENTIALS_FILE"
        ) || name.starts_with("AWS_ENDPOINT_URL")
    }) {
        targets.push(Raw::missing(GuardTargetKind::Profile));
    }
    Some(Read {
        category: GuardCategory::Cloud,
        matched_by,
        targets,
    })
}

pub(super) fn gcloud(command: &Simple, text: &str, over: Option<&[Raw]>) -> Option<Read> {
    let args = &command.args;
    let words = positional(
        args,
        &[
            "--project",
            "--configuration",
            "--format",
            "--account",
            "--region",
            "--zone",
        ],
    );
    let destructive =
        words.contains(&"delete") || words.windows(2).any(|w| w[0] == "storage" && w[1] == "rm");
    if !destructive {
        return None;
    }
    let matched_by = if words.contains(&"delete") {
        "gcloud ... delete"
    } else {
        "gcloud storage rm"
    }
    .to_owned();
    if let Some(over) = over {
        return Some(Read {
            category: GuardCategory::Cloud,
            matched_by,
            targets: over.to_vec(),
        });
    }
    let projects: Vec<String> = flag_values(args, &["--project"])
        .into_iter()
        .chain(env_values(
            text,
            &["CLOUDSDK_CORE_PROJECT", "GOOGLE_CLOUD_PROJECT"],
        ))
        .collect();
    let mut targets: Vec<Raw> = projects
        .iter()
        .map(|p| Raw::named(GuardTargetKind::Project, p))
        .collect();
    for arg in args {
        if let Some(rest) = arg.strip_prefix("gs://") {
            targets.push(Raw::info(
                GuardTargetKind::Bucket,
                rest.split('/').next().unwrap_or(rest),
            ));
        }
    }
    if projects.is_empty() {
        targets.push(Raw::missing(GuardTargetKind::Project));
    }
    Some(Read {
        category: GuardCategory::Cloud,
        matched_by,
        targets,
    })
}

pub(super) fn az(command: &Simple, text: &str, over: Option<&[Raw]>) -> Option<Read> {
    let args = &command.args;
    if !args
        .iter()
        .any(|a| a == "delete" || a.starts_with("delete-"))
    {
        return None;
    }
    let matched_by = "az ... delete".to_owned();
    if let Some(over) = over {
        return Some(Read {
            category: GuardCategory::Cloud,
            matched_by,
            targets: over.to_vec(),
        });
    }
    let subscriptions: Vec<String> = flag_values(args, &["--subscription"])
        .into_iter()
        .chain(env_values(text, &["AZURE_SUBSCRIPTION_ID"]))
        .collect();
    let mut targets: Vec<Raw> = subscriptions
        .iter()
        .map(|s| Raw::named(GuardTargetKind::Project, s))
        .collect();
    if subscriptions.is_empty() {
        targets.push(Raw::missing(GuardTargetKind::Project));
    }
    Some(Read {
        category: GuardCategory::Cloud,
        matched_by,
        targets,
    })
}

pub(super) fn gsutil(command: &Simple, text: &str, over: Option<&[Raw]>) -> Option<Read> {
    let args = &command.args;
    let words = positional(args, &["-o", "-p", "-i"]);
    let matched_by = match words.first().copied() {
        Some("rm") => "gsutil rm".to_owned(),
        Some("rb") => "gsutil rb".to_owned(),
        Some("rsync") if cluster(args, &['d']) => "gsutil rsync -d".to_owned(),
        _ => return None,
    };
    if let Some(over) = over {
        return Some(Read {
            category: GuardCategory::Cloud,
            matched_by,
            targets: over.to_vec(),
        });
    }
    let projects: Vec<String> = flag_values(args, &["-p"])
        .into_iter()
        .chain(env_values(
            text,
            &["CLOUDSDK_CORE_PROJECT", "GOOGLE_CLOUD_PROJECT"],
        ))
        .collect();
    let mut targets: Vec<Raw> = projects
        .iter()
        .map(|p| Raw::named(GuardTargetKind::Project, p))
        .collect();
    for arg in args {
        if let Some(rest) = arg.strip_prefix("gs://") {
            targets.push(Raw::info(
                GuardTargetKind::Bucket,
                rest.split('/').next().unwrap_or(rest),
            ));
        }
    }
    if projects.is_empty() {
        targets.push(Raw::missing(GuardTargetKind::Project));
    }
    Some(Read {
        category: GuardCategory::Cloud,
        matched_by,
        targets,
    })
}

// ---- containers ----------------------------------------------------------------------------------------------------------

pub(super) fn docker(command: &Simple, text: &str, over: Option<&[Raw]>) -> Option<Read> {
    let args = &command.args;
    let words = positional(
        args,
        &[
            "-H",
            "--host",
            "--context",
            "-c",
            "--config",
            "-l",
            "--log-level",
            "--tlscacert",
            "--tlscert",
            "--tlskey",
            "--file",
            "-f",
            "-p",
            "--project-name",
            "--env-file",
            "--profile",
            "--project-directory",
        ],
    );
    let (first, second) = (words.first().copied()?, words.get(1).copied().unwrap_or(""));
    // `docker compose down -v|--volumes|--rmi` and `compose rm` remove containers, volumes or images.
    let compose_destroys = first == "compose"
        && (second == "rm"
            || second == "down"
                && (cluster(args, &['v'])
                    || has_flag(args, "--volumes")
                    || args.iter().any(|a| a.starts_with("--rmi"))));
    let matched_by = match (first, second) {
        ("compose", _) if compose_destroys => format!("docker compose {second}"),
        ("rm" | "rmi" | "prune", _) => format!("docker {first}"),
        (
            "container" | "image" | "volume" | "network" | "system" | "builder" | "stack"
            | "service" | "secret" | "config" | "node" | "plugin",
            "rm" | "prune",
        ) => {
            format!("docker {first} {second}")
        }
        _ => return None,
    };
    if let Some(over) = over {
        return Some(Read {
            category: GuardCategory::Containers,
            matched_by,
            targets: over.to_vec(),
        });
    }
    let mut targets: Vec<Raw> = Vec::new();
    for host in flag_values(args, &["-H", "--host"])
        .into_iter()
        .chain(env_values(text, &["DOCKER_HOST"]))
    {
        match url_hosts(&host) {
            Some(found) => targets.extend(found),
            None => targets.extend(hosts(&host)),
        }
    }
    for context in flag_values(args, &["--context", "-c"])
        .into_iter()
        .chain(env_values(text, &["DOCKER_CONTEXT"]))
    {
        if context == "default" {
            targets.push(Raw::local());
        } else {
            targets.push(Raw::named(GuardTargetKind::Context, &context));
        }
    }
    if targets.is_empty() {
        // The local daemon: not remote, so not guarded.
        targets.push(Raw::local());
    }
    Some(Read {
        category: GuardCategory::Containers,
        matched_by,
        targets,
    })
}

// ---- git -----------------------------------------------------------------------------------------------------------------

fn git_env_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:^|[\s;&|(])GIT_(?:CONFIG\w*|DIR|WORK_TREE|COMMON_DIR)=")
            .expect("a fixed pattern")
    })
}

fn git_remote_change_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\bgit\b[^;&|\n]*\b(?:remote\s+(?:set-url|add|rename|remove|rm|set-branches)\b|config\b[^;&|\n]*\b(?:remote|url)\.)")
            .expect("a fixed pattern")
    })
}

/// The remotes are not known to the parser, so a push is read in two steps: here the push and its remote word, and in
/// [`judge`] the name is looked up (every push URL of it). The remote word travels as a target whose kind is `Host` and whose name is
/// `remote:<word>`. A push that could be redirected by the command itself (`-c remote.x.pushurl=...`, `-C`, `GIT_CONFIG_*` and
/// `GIT_DIR` in the environment) adds a target that cannot be resolved, so it is guarded.
pub(super) fn git(command: &Simple, text: &str, over: Option<&[Raw]>) -> Option<Read> {
    let args = &command.args;
    let mut at = 0;
    // A `git remote set-url|add|rename|remove` or `git config remote.*` earlier in the same command line changes what the push goes to
    // before it runs, so the remotes read now are not the ones it will use.
    let mut redirected = git_env_re().is_match(text) || git_remote_change_re().is_match(text);
    while at < args.len() {
        let word = args[at].as_str();
        match word {
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env" => {
                redirected |= word != "--namespace";
                at += 2;
            }
            w if w.starts_with("--git-dir=")
                || w.starts_with("--work-tree=")
                || w.starts_with("--config-env=")
                || (w.starts_with("-c") && w.len() > 2 && !w.starts_with("--"))
                || (w.starts_with("-C") && w.len() > 2 && !w.starts_with("--")) =>
            {
                redirected = true;
                at += 1;
            }
            w if w.starts_with('-') => at += 1,
            _ => break,
        }
    }
    if args.get(at).map(String::as_str) != Some("push") {
        return None;
    }
    let rest = &args[at + 1..];
    let forced = rest.iter().any(|a| {
        a == "--force"
            || a.starts_with("--force-with-lease")
            || a == "--delete"
            || a == "--mirror"
            || a == "--prune"
    }) || cluster(rest, &['f', 'd']);
    let words = positional(
        rest,
        &["--repo", "-o", "--push-option", "--receive-pack", "--exec"],
    );
    let is_refspec = |w: &&str| w.starts_with('+') || w.starts_with(':');
    let remote_word = words.first().filter(|w| !is_refspec(w)).copied();
    let plus = words.iter().any(is_refspec);
    if !forced && !plus {
        return None;
    }
    let matched_by = if plus && !forced {
        "git push +refspec"
    } else if rest.iter().any(|a| a == "--delete") || cluster(rest, &['d']) {
        "git push --delete"
    } else {
        "git push --force"
    }
    .to_owned();
    if let Some(over) = over {
        return Some(Read {
            category: GuardCategory::Git,
            matched_by,
            targets: over.to_vec(),
        });
    }
    let remote = flag_values(rest, &["--repo"])
        .into_iter()
        .next()
        .or_else(|| remote_word.map(str::to_owned))
        .unwrap_or_else(|| "origin".to_owned());
    let mut targets = vec![Raw {
        kind: GuardTargetKind::Host,
        name: format!("remote:{remote}"),
        local: false,
        info: false,
        missing: false,
        ident: None,
    }];
    if redirected {
        targets.push(Raw::missing(GuardTargetKind::Host));
    }
    Some(Read {
        category: GuardCategory::Git,
        matched_by,
        targets,
    })
}

// ---- the fallback --------------------------------------------------------------------------------------------------------

pub(super) fn destructive_words() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\brm\s+-\w*[rR]|\bdrop\s+\w|\btruncate\b|\bdelete\s+from\b|\bdelete-\w|\bterminate-\w|\bflush(?:all|db)\b|--force\b|\bprune\b|--delete\b|\bshred\b")
            .expect("a fixed pattern")
    })
}

fn nonlocal_word() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b[a-z][a-z0-9+.-]*://[^\s'\x22]+|\b[\w.-]+@[\w.-]+|\b(?:[a-z0-9-]+\.)+[a-z]{2,24}\b|\b(?:\d{1,3}\.){3}\d{1,3}\b|\$\w+|\$\{")
            .expect("a fixed pattern")
    })
}

/// A command that holds a destructive word and a non-local word but that no category read: the parser found no command at all, a
/// quote is open, or the program is a variable. It is guarded, because the guard cannot tell what it reaches.
/// Whether the text ends inside a quote, tracking the shell's rules: an apostrophe inside double quotes and an escaped quote do not open one.
fn quote_left_open(text: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '\\') | (Some('"'), '\\') => {
                chars.next();
            }
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            _ => {}
        }
    }
    quote.is_some()
}

pub(super) fn unparsed(ctx: &Ctx<'_>) -> Option<Read> {
    let text = ctx.target.as_str();
    let open_quote = quote_left_open(text);
    let by_variable = ctx.commands.iter().any(|c| variable(&c.raw));
    if !(ctx.commands.is_empty() || open_quote || by_variable) {
        return None;
    }
    let destructive = destructive_words().find(text)?;
    let others = nonlocal_word().is_match(text);
    if !others {
        return None;
    }
    Some(Read {
        category: GuardCategory::Unparsed,
        matched_by: format!("unreadable: {}", destructive.as_str().trim()),
        targets: vec![Raw {
            kind: GuardTargetKind::Host,
            name: "unresolved".to_owned(),
            local: false,
            info: false,
            missing: true,
            ident: None,
        }],
    })
}
