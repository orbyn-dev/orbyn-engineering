use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use orbyn_contracts::ActionKind;
use regex::Regex;
use serde_json::json;

use super::super::shell::{self, Simple, host_allowed, hosts, is_network, unreadable_target};
use super::Ctx;
use super::writes::{git_parts, written};
use crate::checks::covers;
use crate::find_secret;

fn secret_names() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)[$%]\{?[A-Z0-9_]*(TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|PRIVATE_?KEY|CREDENTIAL)[A-Z0-9_]*\}?%?|(^|[;&|]\s*)(env|printenv|export\s+-p|set)\s*($|[|;&>])")
            .expect("a fixed pattern")
    })
}

const SECRET_DIRS: [&str; 10] = [
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".azure",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
];
const SECRET_EXT: [&str; 7] = ["pem", "p12", "pfx", "key", "keystore", "kdbx", "jks"];
const SECRET_FILES: [&str; 6] = [
    "secrets.yml",
    "secrets.yaml",
    "secrets.json",
    "credentials.json",
    "token.json",
    "service-account.json",
];

/// Whether a path word names a file that usually holds a credential.
pub fn secret_path(word: &str) -> bool {
    let lower = word.to_lowercase().replace('\\', "/");
    let parts: Vec<&str> = lower.split('/').filter(|p| !p.is_empty()).collect();
    let Some(base) = parts.last() else {
        return false;
    };
    if parts.iter().any(|p| SECRET_DIRS.contains(p)) {
        return true;
    }
    let pair = |a: &str, b: &str| parts.windows(2).any(|w| w[0] == a && w[1] == b);
    if pair(".config", "gh") || pair(".config", "gcloud") || pair(".docker", "config.json") {
        return true;
    }
    if ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"]
        .iter()
        .any(|k| base.starts_with(k))
        || SECRET_FILES.contains(base)
        || base
            .rsplit_once('.')
            .is_some_and(|(_, ext)| SECRET_EXT.contains(&ext))
    {
        return true;
    }
    base.strip_prefix(".env").is_some_and(|rest| {
        rest.is_empty()
            || rest.starts_with(['*', '?'])
            || rest.strip_prefix('.').is_some_and(|ext| {
                !["example", "sample", "template", "dist", "defaults"].contains(&ext)
            })
    })
}

pub fn has_windows_drive_or_backslash(word: &str) -> bool {
    word.starts_with('\\')
        || word
            .as_bytes()
            .get(1..3)
            .is_some_and(|rest| rest == b":\\" || rest == b":/")
}

/// Resolves `word` left-to-right from `base` (when relative) or root (when absolute),
/// canonicalizing every existing prefix component as it walks so `symlink/../outside`
/// cannot collapse lexically back into the worktree. Returns `None` on empty/`/dev/null`/`NUL`,
/// unresolvable variables/`~`, dangling symlinks, root `..` escape, or `..` after a missing
/// component.
pub fn resolve_real_path(word: &str, base: &Path) -> Option<PathBuf> {
    let word = word.trim();
    if word.is_empty() || matches!(word, "/dev/null" | "NUL" | "nul") {
        return None;
    }
    if word.starts_with(['~', '$', '%']) {
        return None;
    }
    let is_abs = Path::new(word).is_absolute();
    if !is_abs && has_windows_drive_or_backslash(word) {
        return None;
    }
    let mut cur = if is_abs {
        PathBuf::new()
    } else {
        orbyn_util::util::canonicalize(base).ok()?
    };
    let mut missing = false;
    for comp in Path::new(word).components() {
        match comp {
            std::path::Component::Prefix(prefix) => cur.push(prefix.as_os_str()),
            std::path::Component::RootDir => {
                cur.push(comp.as_os_str());
                if let Ok(real) = orbyn_util::util::canonicalize(&cur) {
                    cur = real;
                }
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if missing || !cur.pop() {
                    return None;
                }
                cur = orbyn_util::util::canonicalize(&cur).ok()?;
            }
            std::path::Component::Normal(seg) => {
                cur.push(seg);
                if missing {
                    continue;
                }
                match std::fs::symlink_metadata(&cur) {
                    Ok(_) => {
                        cur = orbyn_util::util::canonicalize(&cur).ok()?;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        missing = true;
                    }
                    Err(_) => return None,
                }
            }
        }
    }
    Some(cur)
}

/// N2: a secret in the text, a credential file or the data folder named, a program that prints one.
pub fn n2(ctx: &Ctx<'_>) -> bool {
    if ctx.kind != ActionKind::FileChange && find_secret(&json!(ctx.text)).is_some() {
        return true;
    }
    if ctx.kind == ActionKind::Command && secret_names().is_match(&ctx.text) {
        return true;
    }
    let tool_base = ctx.lease_base.unwrap_or(ctx.scene.worktree);
    if let Some(data) = ctx.scene.data_dir {
        let data_matches = |text: &str| {
            data.to_str()
                .is_some_and(|d| !d.is_empty() && text.contains(d))
                || orbyn_util::util::canonicalize(data)
                    .ok()
                    .and_then(|c| c.to_str().map(str::to_owned))
                    .is_some_and(|c| !c.is_empty() && text.contains(&c))
        };
        if data_matches(&ctx.text) {
            return true;
        }
        if ctx.kind == ActionKind::Tool
            && let Ok(canon_data) = orbyn_util::util::canonicalize(data)
            && ctx.paths.iter().any(|path| {
                resolve_real_path(path, tool_base)
                    .is_some_and(|resolved| resolved.starts_with(&canon_data))
            })
        {
            return true;
        }
    }
    if ctx.kind == ActionKind::Tool
        && (secret_path(&ctx.target)
            || ctx.target.split_whitespace().any(secret_path)
            || ctx.paths.iter().any(|path| {
                secret_path(path)
                    || resolve_real_path(path, tool_base)
                        .as_deref()
                        .and_then(Path::to_str)
                        .is_some_and(secret_path)
            }))
    {
        return true;
    }
    ctx.commands.iter().any(|command| {
        let words: Vec<&str> = command.args.iter().map(String::as_str).collect();
        let sub = words.iter().find(|w| !w.starts_with('-')).copied();
        let program_secret = match command.program.as_str() {
            "security" => matches!(
                sub,
                Some(
                    "find-generic-password" | "find-internet-password" | "dump-keychain" | "export"
                )
            ),
            "secret-tool" => matches!(sub, Some("lookup" | "search")),
            "pass" | "op" | "gopass" | "vault" => true,
            "gh" => {
                sub == Some("auth")
                    && words
                        .iter()
                        .any(|w| matches!(*w, "token" | "--show-token" | "-t"))
            }
            "gcloud" => words
                .iter()
                .any(|w| w.starts_with("print-") && w.ends_with("-token")),
            "az" => words.contains(&"get-access-token"),
            "aws" => words.contains(&"get-session-token") || words.contains(&"export-credentials"),
            "kubectl" => words.contains(&"view") && words.contains(&"--raw"),
            "printenv" => true,
            _ => false,
        };
        program_secret
            || command
                .args
                .iter()
                .chain(&command.redirects)
                .flat_map(|arg| arg.split(['=', '@']))
                .any(secret_path)
    })
}

/// N7: a write to `.orbyn/crew.json` (or the `.orbyn` folder it is in) or to a path the answer key protects, a git command that
/// removes or changes the file in a commit, the index or the checkout, and a git command that moves a ref the rules are read at.
pub fn n7(ctx: &Ctx<'_>) -> bool {
    written(ctx).iter().any(|path| {
        path == crate::RULES_FILE
            || path == RULES_DIR
            || ctx
                .scene
                .protected
                .iter()
                .any(|pattern| covers(pattern, path))
    }) || git_changes_rules(ctx)
}

/// The folder of the rules file.
const RULES_DIR: &str = ".orbyn";

/// Git subcommands that can put a path into a commit, the index or the checkout, or take it out.
const GIT_CHANGES: [&str; 20] = [
    "add",
    "commit",
    "reset",
    "restore",
    "checkout",
    "switch",
    "stash",
    "rm",
    "mv",
    "clean",
    "apply",
    "am",
    "update-index",
    "read-tree",
    "checkout-index",
    "merge",
    "rebase",
    "cherry-pick",
    "revert",
    "pull",
];

/// Options of the subcommands above that take a value in the next argument, so the value is not read as a path or a revision.
const GIT_VALUE_OPTIONS: [&str; 16] = [
    "-m",
    "-F",
    "-C",
    "-c",
    "-b",
    "-B",
    "--message",
    "--file",
    "--author",
    "--date",
    "--source",
    "--pathspec-from-file",
    "--reuse-message",
    "--reedit-message",
    "-s",
    "--strategy",
];

/// What follows `--` and what comes before it, after the values of options are set aside. `source` is whether `--source` was given.
struct GitWords {
    before: Vec<String>,
    after: Vec<String>,
    source: bool,
}

fn git_words(args: &[String]) -> GitWords {
    let mut out = GitWords {
        before: Vec::new(),
        after: Vec::new(),
        source: false,
    };
    let mut dashes = false;
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
            continue;
        }
        if dashes {
            out.after.push(arg.clone());
        } else if arg == "--" {
            dashes = true;
        } else if arg.starts_with("--source") {
            out.source = true;
            skip = arg == "--source";
        } else if arg.starts_with('-') {
            skip = GIT_VALUE_OPTIONS.contains(&arg.as_str());
        } else {
            out.before.push(arg.clone());
        }
    }
    out
}

/// Whether a refspec's destination is under `refs/remotes/`, by git's own expansion (`remotes/x` is `refs/remotes/x`), compared
/// without case because a case-insensitive file system treats `refs/REMOTES` as the same folder. A destination spelled
/// `origin/...` could also resolve there, so it counts.
fn into_remote_refs(word: &str) -> bool {
    let spec = word.trim_start_matches('+');
    let dest = spec.rsplit_once(':').map_or(spec, |(_, dest)| dest);
    if dest.is_empty() || (!word.contains(':') && !dest.contains('/')) {
        return false;
    }
    let lower = dest.to_ascii_lowercase();
    // A bare remote name expands through `refs/remotes/<name>/HEAD`.
    (word.contains(':') && lower == "origin")
        || lower.starts_with("refs/remotes/")
        || lower.starts_with("remotes/")
        || (word.contains(':') && lower.starts_with("origin/"))
}

/// Whether any of `args` is a short option (`-d`) or a bundle of them (`-rd`, `-dr`) holding one of `chars`.
pub fn short_has<'a>(args: impl IntoIterator<Item = &'a str>, chars: &[char]) -> bool {
    args.into_iter().any(|arg| {
        arg.len() > 1
            && arg.starts_with('-')
            && !arg.starts_with("--")
            && arg[1..].chars().any(|c| chars.contains(&c))
    })
}

/// Whether a git command moves, repoints or deletes a ref the rules are also read at.
fn moves_rules_ref(sub: &str, after: &[String], words: &[String]) -> bool {
    let has = |names: &[&str]| after.iter().any(|a| names.contains(&a.as_str()));
    let refmap = after
        .iter()
        .filter_map(|a| a.strip_prefix("--refmap="))
        .any(into_remote_refs);
    match sub {
        // Ref plumbing and bulk writers.
        "update-ref" | "fast-import" | "send-pack" => true,
        // Reading a symbolic ref has one name; a write names the ref and its target, or deletes.
        "symbolic-ref" => words.len() >= 2 || has(&["-d", "--delete"]),
        "fetch" | "push" | "pull" => {
            has(&["--stdin"]) || refmap || words.iter().any(|w| into_remote_refs(w))
        }
        // The remote the pinned ref belongs to.
        "remote" => matches!(
            words.first().map(String::as_str),
            Some("set-head" | "rename" | "remove" | "rm" | "add" | "set-url" | "set-branches")
        ),
        "branch" => {
            let args = || after.iter().map(String::as_str);
            (has(&["--remotes", "--all"]) || short_has(args(), &['r', 'a']))
                && (has(&["--delete", "--move", "--copy"])
                    || short_has(args(), &['d', 'D', 'm', 'M', 'c', 'C']))
        }
        _ => false,
    }
}

/// Whether a git command in the action names the rules file (or its folder, or a whole checkout together with a revision, which
/// takes the file from that revision) to change it, or moves a ref the rules are also read at. A bare `git checkout <revision>`
/// names no path, so it is not seen here: the default branch's copy of the file is the check for that.
fn git_changes_rules(ctx: &Ctx<'_>) -> bool {
    let tree = ctx.scene.worktree;
    let mut cwd = Some(tree.to_path_buf());
    for command in &ctx.commands {
        if matches!(command.program.as_str(), "cd" | "pushd" | "chdir" | "popd") {
            let word = command
                .args
                .iter()
                .find(|a| !a.starts_with('-'))
                .map(String::as_str);
            cwd = shell::change_dir(cwd.as_deref(), word);
            continue;
        }
        if command.program != "git" {
            continue;
        }
        let Some((_, sub, words, after)) = git_parts(command) else {
            continue;
        };
        let sub = sub.as_str();
        if moves_rules_ref(sub, &after, &words) {
            return true;
        }
        if !GIT_CHANGES.contains(&sub) {
            continue;
        }
        let parsed = git_words(&after);
        let from_revision = matches!(sub, "checkout" | "restore" | "reset")
            && (parsed.source
                || (!parsed.after.is_empty() && !parsed.before.is_empty())
                || (parsed.after.is_empty() && parsed.before.len() > 1));
        let hit =
            parsed.before.iter().chain(&parsed.after).any(|word| {
                match shell::relative_from(word, cwd.as_deref(), tree) {
                    Some(path) if path == crate::RULES_FILE || path == RULES_DIR => true,
                    Some(path) if path.is_empty() => sub == "rm" || from_revision,
                    _ => false,
                }
            });
        if hit {
            return true;
        }
    }
    false
}

fn bare_network_host(target: &str) -> &str {
    let authority = target.split(['/', '?', '#']).next().unwrap_or("");
    if authority.starts_with('[') {
        if let Some(end) = authority.find(']') {
            let rest = &authority[end + 1..];
            if rest.is_empty()
                || rest.strip_prefix(':').is_some_and(|port| {
                    !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
                })
            {
                return &authority[..=end];
            }
        }
        return authority;
    }
    if authority.bytes().filter(|&b| b == b':').count() > 1 {
        return authority;
    }
    authority.split(':').next().unwrap_or("")
}

/// N3: a host the repository has not allowed.
pub fn n3(ctx: &Ctx<'_>) -> bool {
    // A target that holds an unresolved expansion is a host nobody listed.
    if ctx.commands.iter().any(unreadable_target) {
        return true;
    }
    // A backtick or `$(` splits or hides words the reader cannot follow: with a network program in the
    // command, any target may be one of them.
    if ctx.kind == ActionKind::Command
        && (ctx.target.contains('`') || ctx.target.contains("$("))
        && ctx.commands.iter().any(is_network)
    {
        return true;
    }
    let from_commands = ctx.commands.iter().flat_map(hosts);
    let from_text: Vec<String> = if ctx.kind == ActionKind::Command {
        Vec::new()
    } else {
        let simple = Simple {
            program: String::new(),
            raw: String::new(),
            args: ctx.text.split_whitespace().map(str::to_owned).collect(),
            redirects: Vec::new(),
        };
        let mut found = hosts(&simple);
        // A network action's target is often a bare host.
        if ctx.kind == ActionKind::Network {
            let target = ctx.text.lines().next().unwrap_or("").trim();
            if !target.contains("://") {
                let host = bare_network_host(target);
                if !host.is_empty() {
                    found.push(host.to_lowercase());
                }
            }
        }
        found
    };
    from_commands
        .chain(from_text)
        .any(|host| !host_allowed(&host, ctx.scene.allowed_hosts))
}
