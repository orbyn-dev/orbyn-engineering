//! The always-denied list, enforced in code (SPEC.md section 7.1, N1 to N10). It runs before any
//! approver, rule or mode, so no lead, second key or person's saved rule can allow what it
//! refuses, and the lead is never even asked. It reads the action's kind, target and paths with
//! the checks in [`shell`](super::shell); refusals name the rule (and, for N4, a redacted target
//! and path diagnostic without raw command lines or secret values).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use orbyn_contracts::{ActionKind, CrewPathPattern};
use regex::Regex;
use serde_json::json;

use super::shell::{
    self, Simple, host_allowed, hosts, is_network, outside, outside_from, relative,
    unreadable_target,
};
use crate::account::changes::{account_paths_in, changes_account_state};
use crate::crew::changes::crew_change;
use crate::crew::checks::covers;
use crate::crew::find_secret;
use crate::redaction::changes::redaction_change;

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
const CONNECTING: &[&str] = &[
    "gh",
    "glab",
    "socat",
    "openssl",
    "curl",
    "wget",
    "http",
    "https",
    "xh",
    "httpie",
    "nc",
    "ncat",
    "netcat",
    "telnet",
    "powershell",
    "pwsh",
    "python",
    "python3",
    "node",
    "deno",
    "bun",
    "ruby",
    "perl",
    "php",
    "sh",
    "bash",
];

/// Extracts heredoc delimiters from `target` (e.g. `<<'EOF'`, `<<-PY`, `<<EOF`).
fn heredoc_delimiters(target: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"<<-?\s*['"]?([A-Za-z0-9_.-]+)['"]?"#).expect("a fixed heredoc pattern")
    });
    re.captures_iter(target)
        .filter_map(|cap| cap.get(1).map(|m| m.as_str().to_owned()))
        .collect()
}

/// True when the invocation line (before the first newline) has a standalone `<` file redirect
/// rather than a `<<` heredoc or `<<<` here-string.
fn has_file_stdin_redirect_on_first_line(target: &str) -> bool {
    let first_line = target.lines().next().unwrap_or("");
    let bytes = first_line.as_bytes();
    for (i, &byte) in bytes.iter().enumerate() {
        if byte == b'<' {
            let prev = i > 0 && bytes[i - 1] == b'<';
            let next = i + 1 < bytes.len() && bytes[i + 1] == b'<';
            if !prev && !next {
                return true;
            }
        }
    }
    false
}

/// True when every positional argument of a heredoc invocation is only flags, `-`, or a heredoc
/// delimiter (so no opaque external script file is being executed).
fn is_heredoc_only_args(args: &[String], target: &str, value_flags: &[&str]) -> bool {
    let delimiters = heredoc_delimiters(target);
    if delimiters.is_empty() || has_file_stdin_redirect_on_first_line(target) {
        return false;
    }
    let mut skip_next = false;
    let mut saw_delimiter = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "-" {
            continue;
        }
        if arg.starts_with('-') || arg.starts_with('+') {
            if value_flags.contains(&arg.as_str()) {
                skip_next = true;
            }
            continue;
        }
        if delimiters.iter().any(|delim| delim == arg) {
            saw_delimiter = true;
            continue;
        }
        return false;
    }
    saw_delimiter
}

/// Extracts inline Python code when invoked via `-c <code>` or a stdin heredoc with no script file.
/// Returns `None` for external script files (`python3 script.py`) or `-m` module invocations so
/// opaque code fails closed.
fn inline_python_code<'a>(command: &'a Simple, target: &'a str) -> Option<&'a str> {
    let mut args = command.args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-c" => return args.next().map(String::as_str),
            "-m" => return None,
            "-W" | "-X" => {
                args.next();
            }
            flag if flag.starts_with('-') && flag != "-" => {}
            _ => break,
        }
    }
    if is_heredoc_only_args(&command.args, target, &["-W", "-X"]) {
        Some(target)
    } else {
        None
    }
}

/// Extracts inline JS/TS code for `node`/`deno`/`bun` when invoked via `-e`/`--eval`/`-p`/`--print`
/// or a stdin heredoc with no script file. Returns `None` for external script files so opaque code
/// fails closed.
fn inline_js_code<'a>(command: &'a Simple, target: &'a str) -> Option<&'a str> {
    let mut args = command.args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-e" | "--eval" | "-p" | "--print" => return args.next().map(String::as_str),
            "eval" if command.program == "deno" => return args.next().map(String::as_str),
            flag if flag.starts_with('-') && flag != "-" => {}
            _ => break,
        }
    }
    if is_heredoc_only_args(&command.args, target, &[]) {
        Some(target)
    } else {
        None
    }
}

/// True when inline Python code can open a network/socket connection, run dynamic/opaque imports,
/// or invoke a subprocess other than a safe forge issue/PR/release subcommand.
fn python_script_can_connect(code: &str) -> bool {
    static NET_OR_EXEC: OnceLock<Regex> = OnceLock::new();
    static SUBPROCESS_PRESENT: OnceLock<Regex> = OnceLock::new();
    static SUBPROCESS_UNSAFE: OnceLock<Regex> = OnceLock::new();
    static SUBPROCESS_CALL: OnceLock<Regex> = OnceLock::new();
    static SUBPROCESS_SAFE_FORGE: OnceLock<Regex> = OnceLock::new();

    let net_or_exec = NET_OR_EXEC.get_or_init(|| {
        Regex::new(
            r#"(?i)\b(?:import|from)\s+(?:urllib\w*|requests|http|httpx|aiohttp|pycurl|socket\w*|ssl|asyncio|xmlrpc|ftplib|smtplib|telnetlib|websockets?|webbrowser|tornado|twisted|grpc|scrapy|curl_cffi|importlib|ctypes)\b|\b(?:urllib\w*\.|urlopen\s*\(|requests\.|httpx\.|aiohttp\.|pycurl\.|socket\.|HTTPConnection\s*\(|HTTPSConnection\s*\(|create_connection\s*\(|open_connection\s*\(|webbrowser\.|__import__\b|os\.(?:system|popen|exec\w*|spawn\w*)\b)|\b(?:eval|exec|compile|getattr)\s*\(|\bshell\s*=\s*True\b|/dev/(?:tcp|udp)\b"#,
        )
        .expect("a fixed python network pattern")
    });
    if net_or_exec.is_match(code) {
        return true;
    }
    let subprocess_present = SUBPROCESS_PRESENT
        .get_or_init(|| Regex::new(r"\bsubprocess\b").expect("a fixed subprocess pattern"));
    if !subprocess_present.is_match(code) {
        return false;
    }
    let subprocess_unsafe = SUBPROCESS_UNSAFE.get_or_init(|| {
        Regex::new(
            r"\bfrom\s+subprocess\s+import\b|=\s*subprocess\.|\bsubprocess\.(?:getoutput|getstatusoutput)\b",
        )
        .expect("a fixed unsafe subprocess pattern")
    });
    if subprocess_unsafe.is_match(code) {
        return true;
    }
    let subprocess_call = SUBPROCESS_CALL.get_or_init(|| {
        Regex::new(r"\bsubprocess\.(?:run|Popen|call|check_call|check_output)\s*\(")
            .expect("a fixed subprocess call pattern")
    });
    let safe_forge = SUBPROCESS_SAFE_FORGE.get_or_init(|| {
        Regex::new(
            r#"\bsubprocess\.(?:run|Popen|call|check_call|check_output)\s*\(\s*\[\s*(?:['"]gh['"]\s*,\s*['"](?:issue|pr|release)['"]|['"]glab['"]\s*,\s*['"](?:issue|mr|release)['"])"#,
        )
        .expect("a fixed safe subprocess forge pattern")
    });
    let total = subprocess_call.find_iter(code).count();
    let safe = safe_forge.find_iter(code).count();
    total == 0 || safe != total
}

/// True when inline JS/TS code can open a network/socket connection, run dynamic code/imports,
/// or invoke a child process other than a safe forge issue/PR/release subcommand.
fn js_script_can_connect(code: &str) -> bool {
    static NET_OR_EXEC: OnceLock<Regex> = OnceLock::new();
    static PROC_PRESENT: OnceLock<Regex> = OnceLock::new();
    static PROC_UNSAFE: OnceLock<Regex> = OnceLock::new();
    static PROC_CALL: OnceLock<Regex> = OnceLock::new();
    static PROC_SAFE_FORGE: OnceLock<Regex> = OnceLock::new();

    let net_or_exec = NET_OR_EXEC.get_or_init(|| {
        Regex::new(
            r#"(?i)\bfetch\s*\(|\b(?:globalThis|global)\.fetch\b|=\s*fetch\b|(?:require|import)\s*\(\s*['"](?:node:)?(?:https?|http2|net|tls|dgram|dns|undici|axios|got|ky|superagent|node-fetch|ws)['"]|\bfrom\s+['"](?:node:)?(?:https?|http2|net|tls|dgram|dns|undici|axios|got|ky|superagent|node-fetch|ws)['"]|\b(?:XMLHttpRequest|WebSocket|EventSource)\b|\b(?:https?|http2)\.(?:request|get)\s*\(|\b(?:net|tls)\.(?:connect|createConnection)\s*\(|\b(?:Deno|Bun)\.connect\s*\(|\b(?:axios|undici|superagent)\s*(?:\.|\()|\b(?:eval|Function)\s*\(|\b(?:require|import)\s*\(\s*[^'")\s]|/dev/(?:tcp|udp)\b"#,
        )
        .expect("a fixed js network pattern")
    });
    if net_or_exec.is_match(code) {
        return true;
    }
    let proc_present = PROC_PRESENT.get_or_init(|| {
        Regex::new(r"\b(?:child_process|execFile|execFileSync|execSync|spawn|spawnSync|Deno\.Command|Bun\.spawn)\b")
            .expect("a fixed js process pattern")
    });
    if !proc_present.is_match(code) {
        return false;
    }
    let proc_unsafe = PROC_UNSAFE.get_or_init(|| {
        Regex::new(
            r"\bshell\s*:\s*true\b|\b(?:exec|execSync|fork)\s*\(|\b(?:Deno\.Command|Bun\.spawn)\b",
        )
        .expect("a fixed unsafe js process pattern")
    });
    if proc_unsafe.is_match(code) {
        return true;
    }
    let proc_call = PROC_CALL.get_or_init(|| {
        Regex::new(r"\b(?:execFile|execFileSync|spawn|spawnSync)\s*\(")
            .expect("a fixed js process call pattern")
    });
    let safe_forge = PROC_SAFE_FORGE.get_or_init(|| {
        Regex::new(
            r#"\b(?:execFile|execFileSync|spawn|spawnSync)\s*\(\s*(?:['"]gh['"]\s*,\s*\[\s*['"](?:issue|pr|release)['"]|['"]glab['"]\s*,\s*\[\s*['"](?:issue|mr|release)['"])"#,
        )
        .expect("a fixed safe js forge pattern")
    });
    let total = proc_call.find_iter(code).count();
    let safe = safe_forge.find_iter(code).count();
    total == 0 || safe != total
}

/// True when an inline `sh`/`bash` invocation has no shell-native network escape (`/dev/tcp`,
/// `/dev/udp`), no `source`/`.`/`$var` indirect commands, and no external script file. Any inner
/// connecting command (`curl`, `wget`, `gh api`, etc.) is still parsed into `commands` by
/// `shell::simple_commands` and caught independently.
fn is_safe_inline_shell(command: &Simple, commands: &[Simple], target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    if lower.contains("/dev/tcp") || lower.contains("/dev/udp") {
        return false;
    }
    if commands.iter().any(|cmd| {
        matches!(cmd.program.as_str(), "source" | ".")
            || cmd.program.starts_with(['$', '`'])
            || cmd.raw.starts_with(['$', '`'])
    }) {
        return false;
    }
    let has_dash_c = command.args.iter().any(|arg| {
        let lower = arg.to_ascii_lowercase();
        matches!(lower.as_str(), "-c" | "-lc" | "-ic" | "--command")
    });
    has_dash_c || is_heredoc_only_args(&command.args, target, &["-o", "+o"])
}

/// Whether `command` can make an HTTP/socket request that could reach a local Orbyn route.
/// Pure remote-forge CLI text subcommands (`gh issue`, `gh pr`, `glab issue`, `glab mr`,
/// `gh release`) only talk to the remote forge API and cannot hit local `orbynd` routes,
/// so issue/PR descriptions mentioning route paths do not trigger N1 false positives.
/// Inline `sh`/`bash`/`python3`/`node`/`deno`/`bun` scripts with no network/socket/dynamic-exec
/// capabilities (such as heredoc wrappers filing GitHub issues or writing docs) are likewise
/// exempted, while external script files, real HTTP/socket/fetch/urllib calls, `gh api`,
/// `glab api`, and all other `CONNECTING` programs stay strictly denied.
fn is_connecting_command(command: &Simple, commands: &[Simple], target: &str) -> bool {
    let program = command.program.as_str();
    if !CONNECTING.contains(&program) {
        return false;
    }
    if matches!(
        (program, command.args.first().map(String::as_str)),
        ("gh", Some("issue" | "pr" | "release")) | ("glab", Some("issue" | "mr" | "release"))
    ) {
        return false;
    }
    match program {
        "sh" | "bash" => !is_safe_inline_shell(command, commands, target),
        "python" | "python3" => {
            inline_python_code(command, target).is_none_or(python_script_can_connect)
        }
        "node" | "deno" | "bun" => {
            inline_js_code(command, target).is_none_or(js_script_can_connect)
        }
        _ => true,
    }
}

/// Whether an action reaches a state-changing account route. A file's path, a search, a read of a document that
/// merely names the route are not a request to it: only a network, browser or tool action, or a command run by a
/// connecting program, is looked at.
pub fn account_refused(kind: ActionKind, target: &str, paths: &[String]) -> bool {
    match kind {
        ActionKind::FileChange => false,
        // A connecting program anywhere makes the whole text a request: the route can come through a variable
        // (`U=http://.../api/account/sign-out; curl -X POST $U`) or a pipe (`printf 'POST /api/... ' | nc ...`).
        // The text is read raw and again word by word with the quotes taken off, so `/api/"crew"/...` is seen.
        ActionKind::Command => {
            let commands = shell::simple_commands(target);
            commands
                .iter()
                .any(|cmd| is_connecting_command(cmd, &commands, target))
                && (account_change(target)
                    || commands.iter().any(|command| {
                        std::iter::once(&command.raw)
                            .chain(&command.args)
                            .chain(&command.redirects)
                            .any(|word| account_change(word))
                    }))
        }
        _ => {
            let text = std::iter::once(target)
                .chain(paths.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join("\n");
            account_change(&text)
        }
    }
}

/// `text` with `//`, `/./` and `/x/../` squashed, so a path that is spelled around its prefix is still found. Spelling is all it
/// reads: a path built from variables, string pieces or a written script is not seen (see the README).
fn squash(text: &str) -> String {
    static UP: OnceLock<Regex> = OnceLock::new();
    let up = UP.get_or_init(|| Regex::new(r"/[^/\s]+/\.\./").expect("a fixed pattern"));
    let mut text = text.to_owned();
    for _ in 0..8 {
        let next = up
            .replace_all(&text, "/")
            .replace("/./", "/")
            .replace("//", "/");
        if next == text {
            break;
        }
        text = next;
    }
    text
}

/// Whether text names a state-changing account route, or a Crew or Settings › Secrets route that changes state: the person's answers are not an
/// agent's to give (`crew::changes`).
pub fn account_change(text: &str) -> bool {
    let named = |text: &str| {
        account_paths_in(text)
            .iter()
            .any(|path| changes_account_state(path))
            || crew_change(text)
            || redaction_change(text)
    };
    named(text) || named(&squash(text))
}

/// N1: a request to a state-changing account route, or to one this module does not know, and likewise a state-changing Crew
/// route. **No agent approves; a person may approve once:** the routes that answer a held command (`approve-once`, `deny`,
/// `dismiss`) are Crew routes that change state, so an agent's request to one is refused here, in every mode, and the person's
/// own call needs the desktop app's grant (see `held`). Nothing on this list is ever held, and a person's approval cannot
/// cover it: it is checked again at approval time.
fn n1(ctx: &Ctx<'_>) -> bool {
    account_refused(ctx.kind, &ctx.target, ctx.paths)
}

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
pub(super) fn secret_path(word: &str) -> bool {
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

fn has_windows_drive_or_backslash(word: &str) -> bool {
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
pub(super) fn resolve_real_path(word: &str, base: &Path) -> Option<PathBuf> {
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
        crate::util::canonicalize(base).ok()?
    };
    let mut missing = false;
    for comp in Path::new(word).components() {
        match comp {
            std::path::Component::Prefix(prefix) => cur.push(prefix.as_os_str()),
            std::path::Component::RootDir => {
                cur.push(comp.as_os_str());
                if let Ok(real) = crate::util::canonicalize(&cur) {
                    cur = real;
                }
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if missing || !cur.pop() {
                    return None;
                }
                cur = crate::util::canonicalize(&cur).ok()?;
            }
            std::path::Component::Normal(seg) => {
                cur.push(seg);
                if missing {
                    continue;
                }
                match std::fs::symlink_metadata(&cur) {
                    Ok(_) => {
                        cur = crate::util::canonicalize(&cur).ok()?;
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
fn n2(ctx: &Ctx<'_>) -> bool {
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
                || crate::util::canonicalize(data)
                    .ok()
                    .and_then(|c| c.to_str().map(str::to_owned))
                    .is_some_and(|c| !c.is_empty() && text.contains(&c))
        };
        if data_matches(&ctx.text) {
            return true;
        }
        if ctx.kind == ActionKind::Tool
            && let Ok(canon_data) = crate::util::canonicalize(data)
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

const GIT_READS: [&str; 12] = [
    "status",
    "diff",
    "log",
    "show",
    "ls-files",
    "rev-parse",
    "blame",
    "grep",
    "cat-file",
    "describe",
    "shortlog",
    "ls-tree",
];

/// `-C` folder, subcommand, words that are not options, every argument after the subcommand.
type GitParts = (Option<String>, String, Vec<String>, Vec<String>);

/// A git command split into its `-C` folder, its subcommand, the words after it that are not options, and every argument after it.
fn git_parts(command: &Simple) -> Option<GitParts> {
    let mut rest = command.args.iter();
    let mut dir = None;
    let mut sub = None;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-C" => dir = rest.next().cloned(),
            "-c" | "--git-dir" | "--work-tree" | "--namespace" => {
                rest.next();
            }
            flag if flag.starts_with('-') => {}
            other => {
                sub = Some(other.to_owned());
                break;
            }
        }
    }
    let after: Vec<String> = rest.cloned().collect();
    let words: Vec<String> = after
        .iter()
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .collect();
    Some((dir, sub?, words, after))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WriteOrigin {
    Redirect,
    Command(String),
}

struct WriteEntry {
    origin: WriteOrigin,
    word: String,
}

struct WriteTarget {
    origin: WriteOrigin,
    word: String,
    cwd: Option<PathBuf>,
}

fn write_entries(command: &Simple) -> Vec<WriteEntry> {
    let args: Vec<&String> = command
        .args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .collect();
    let mut out: Vec<WriteEntry> = command
        .redirects
        .iter()
        .cloned()
        .map(|word| WriteEntry {
            origin: WriteOrigin::Redirect,
            word,
        })
        .collect();
    let mut push_cmd = |words: Vec<String>| {
        out.extend(words.into_iter().map(|word| WriteEntry {
            origin: WriteOrigin::Command(command.program.clone()),
            word,
        }));
    };
    let flag = |f: &str| {
        command
            .args
            .iter()
            .any(|a| a == f || a.starts_with(&format!("{f}.")))
    };
    let after = |f: &str| {
        command
            .args
            .iter()
            .position(|a| a == f)
            .and_then(|at| command.args.get(at + 1))
            .cloned()
    };
    match command.program.as_str() {
        "rm" | "rmdir" | "unlink" | "shred" | "truncate" | "touch" | "mkdir" | "chmod"
        | "chown" | "chgrp" | "mv" | "tee" | "ln" | "del" | "erase" | "rd" | "remove-item"
        | "move-item" | "new-item" | "set-content" => {
            push_cmd(args.iter().map(|a| (*a).clone()).collect());
        }
        "cp" | "install" | "rsync" | "scp" | "copy" | "copy-item" => {
            let target = after("-t")
                .or_else(|| {
                    command
                        .args
                        .iter()
                        .find_map(|a| a.strip_prefix("--target-directory=").map(str::to_owned))
                })
                .or_else(|| args.last().map(|a| (*a).clone()));
            if let Some(target) = target {
                push_cmd(vec![target]);
            }
        }
        "sed" | "perl" | "ruby" if flag("-i") || flag("-pi") || flag("-ni") => {
            push_cmd(args.iter().map(|a| (*a).clone()).collect());
        }
        "dd" => push_cmd(
            command
                .args
                .iter()
                .filter_map(|a| a.strip_prefix("of=").map(str::to_owned))
                .collect(),
        ),
        "find" => {
            if command.args.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir"
                )
            }) {
                push_cmd(
                    command
                        .args
                        .iter()
                        .take_while(|a| !a.starts_with(['-', '(', '!']))
                        .cloned()
                        .collect(),
                );
            }
        }
        "tar" | "bsdtar" => {
            let mut dirs = Vec::new();
            dirs.extend(after("-C"));
            dirs.extend(after("--directory"));
            dirs.extend(
                command
                    .args
                    .iter()
                    .filter_map(|a| a.strip_prefix("--directory=").map(str::to_owned)),
            );
            push_cmd(dirs);
        }
        "unzip" => {
            if let Some(dir) = after("-d") {
                push_cmd(vec![dir]);
            }
        }
        "git" => {
            let Some((dir, sub, words, _)) = git_parts(command) else {
                return out;
            };
            if !GIT_READS.contains(&sub.as_str()) {
                // `git -C ../other <anything that changes>` acts on another repository.
                if let Some(dir) = dir {
                    push_cmd(vec![dir]);
                }
            }
            match sub.as_str() {
                "checkout" | "restore" | "rm" | "mv" | "clean" => push_cmd(words),
                "worktree" if matches!(words.first().map(String::as_str), Some("add" | "move")) => {
                    push_cmd(words.into_iter().skip(1).collect());
                }
                "init" | "clone" => {
                    if let Some(dest) = words.last().cloned() {
                        push_cmd(vec![dest]);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    out
}

/// The files a command writes or deletes, as the words it names them by.
pub(super) fn writes(command: &Simple) -> Vec<String> {
    write_entries(command).into_iter().map(|e| e.word).collect()
}

fn write_targets_detailed(ctx: &Ctx<'_>) -> Vec<WriteTarget> {
    let mut cwd = Some(ctx.scene.worktree.to_path_buf());
    let mut out = Vec::new();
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
        out.extend(write_entries(command).into_iter().map(|entry| WriteTarget {
            origin: entry.origin,
            word: entry.word,
            cwd: cwd.clone(),
        }));
    }
    out
}

/// A written word and the directory it is read from: `None` once a `cd` to somewhere unknown has happened.
pub(super) fn write_targets(ctx: &Ctx<'_>) -> Vec<(String, Option<PathBuf>)> {
    write_targets_detailed(ctx)
        .into_iter()
        .map(|target| (target.word, target.cwd))
        .collect()
}

const MAX_DETAIL_TOKEN_CHARS: usize = 200;

fn sanitize_detail_token(text: &str) -> String {
    let redacted = crate::redaction::Redactor::locked().labelled(text);
    let clean: String = redacted
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = clean.trim();
    if trimmed.chars().count() > MAX_DETAIL_TOKEN_CHARS {
        let cut = crate::redaction::cut_safely(trimmed, MAX_DETAIL_TOKEN_CHARS);
        if !cut.is_empty() {
            return format!("{cut}…");
        }
        let prefix: String = trimmed.chars().take(MAX_DETAIL_TOKEN_CHARS).collect();
        return format!("{prefix}…");
    }
    trimmed.to_owned()
}

fn resolve_display_path(word: &str, cwd: Option<&Path>) -> String {
    let trimmed = word.trim();
    if trimmed.is_empty() || trimmed.starts_with(['~', '$', '%']) {
        return trimmed.to_owned();
    }
    if Path::new(trimmed).is_absolute() {
        return resolve_real_path(trimmed, Path::new("/"))
            .unwrap_or_else(|| shell::lexical(Path::new(trimmed)))
            .display()
            .to_string();
    }
    if has_windows_drive_or_backslash(trimmed) {
        return trimmed.to_owned();
    }
    match cwd {
        Some(dir) => resolve_real_path(trimmed, dir)
            .unwrap_or_else(|| shell::lexical(&dir.join(trimmed)))
            .display()
            .to_string(),
        None => trimmed.to_owned(),
    }
}

fn format_n4_detail(action: String, word: &str, cwd: Option<&Path>, tree: &Path) -> String {
    let resolved = sanitize_detail_token(&resolve_display_path(word, cwd));
    let cwd_display = cwd
        .map(|dir| sanitize_detail_token(&dir.to_string_lossy()))
        .unwrap_or_else(|| "unknown".to_owned());
    let tree_display = sanitize_detail_token(&tree.to_string_lossy());
    format!("{action} resolved to {resolved} (cwd {cwd_display}, worktree {tree_display})")
}

/// N4: a write or delete that lands outside the worktree, returning a safe diagnostic detail.
fn n4_detail(ctx: &Ctx<'_>) -> Option<String> {
    let tree = ctx.scene.worktree;
    if ctx.kind == ActionKind::FileChange {
        let offending = if ctx.paths.is_empty() {
            let first = ctx.text.lines().next().unwrap_or("");
            outside(first, tree).then_some(first)
        } else {
            ctx.paths
                .iter()
                .map(String::as_str)
                .find(|p| outside(p, tree))
        };
        return offending.map(|word| {
            let safe_word = sanitize_detail_token(word);
            format_n4_detail(format!("file change `{safe_word}`"), word, Some(tree), tree)
        });
    }
    write_targets_detailed(ctx)
        .into_iter()
        .find(|target| outside_from(&target.word, target.cwd.as_deref(), tree))
        .map(|target| {
            let safe_word = sanitize_detail_token(&target.word);
            let action = match target.origin {
                WriteOrigin::Redirect => format!("`> {safe_word}`"),
                WriteOrigin::Command(program) => {
                    let safe_prog = sanitize_detail_token(&program);
                    format!("`{safe_prog} {safe_word}`")
                }
            };
            format_n4_detail(action, &target.word, target.cwd.as_deref(), tree)
        })
}

/// The files the action writes, as worktree-relative paths where they lie inside it.
pub(super) fn written(ctx: &Ctx<'_>) -> Vec<String> {
    let tree = ctx.scene.worktree;
    if ctx.kind == ActionKind::FileChange {
        let words: Vec<String> = if ctx.paths.is_empty() {
            ctx.text.lines().take(1).map(str::to_owned).collect()
        } else {
            ctx.paths.to_vec()
        };
        return words.iter().filter_map(|w| relative(w, tree)).collect();
    }
    write_targets(ctx)
        .iter()
        .filter_map(|(w, cwd)| shell::relative_from(w, cwd.as_deref(), tree))
        .collect()
}

/// N7: a write to `.orbyn/crew.json` (or the `.orbyn` folder it is in) or to a path the answer key protects, a git command that
/// removes or changes the file in a commit, the index or the checkout, and a git command that moves a ref the rules are read at.
fn n7(ctx: &Ctx<'_>) -> bool {
    written(ctx).iter().any(|path| {
        path == crate::crew::RULES_FILE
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
pub(super) fn short_has<'a>(args: impl IntoIterator<Item = &'a str>, chars: &[char]) -> bool {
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
                    Some(path) if path == crate::crew::RULES_FILE || path == RULES_DIR => true,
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

/// N3: a host the repository has not allowed.
fn n3(ctx: &Ctx<'_>) -> bool {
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
                let host = target.split(['/', ':', '?']).next().unwrap_or("");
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

#[cfg(test)]
mod account_refused_tests {
    use super::*;

    #[test]
    fn gh_issue_and_pr_prose_mentioning_crew_routes_are_not_refused_as_n1() {
        let gh_issue = r#"gh issue create --repo orbyn-dev/orbyn-engineering --body "POST /api/crew/threads/1/channel/stop""#;
        assert!(
            !account_refused(ActionKind::Command, gh_issue, &[]),
            "gh issue body prose should not trigger N1"
        );
        let gh_pr = r#"gh pr create --title "fix" --body "mentions /api/account/sign-out in docs""#;
        assert!(
            !account_refused(ActionKind::Command, gh_pr, &[]),
            "gh pr body prose should not trigger N1"
        );
    }

    #[test]
    fn gh_api_and_curl_hitting_crew_or_account_routes_stay_refused() {
        assert!(account_refused(
            ActionKind::Command,
            "gh api /api/crew/autopilot/mode",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "curl -X POST http://127.0.0.1:4100/api/account/sign-out",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "python3 -c 'import urllib.request; urllib.request.urlopen(\"http://127.0.0.1/api/crew/autopilot/mode\")'",
            &[]
        ));
        // Cross-CLI aliases, leading flags, and nested command substitutions must stay refused.
        assert!(account_refused(
            ActionKind::Command,
            "gh mr /api/crew/autopilot/mode",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "glab pr /api/crew/autopilot/mode",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "gh --flag issue /api/crew/autopilot/mode",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "gh issue create --body \"$(curl -X POST http://127.0.0.1/api/crew/autopilot/mode)\"",
            &[]
        ));
    }

    #[test]
    fn script_heredocs_and_inline_wrappers_filing_issues_or_docs_are_not_refused_as_n1() {
        let python_heredoc = r#"python3 - <<'EOF'
import subprocess
body = """
## Root Cause
`POST /api/crew/threads/{id}/channel/post` and `/api/crew/autopilot/mode` triggered N1.
"""
subprocess.run(["gh", "issue", "create", "--repo", "orbyn-dev/orbyn-engineering", "--title", "fix", "--body", body], check=True)
EOF"#;
        assert!(
            !account_refused(ActionKind::Command, python_heredoc, &[]),
            "python3 heredoc filing GitHub issue mentioning /api/crew/ should not trigger N1"
        );

        let python_write_doc = r#"python3 -c 'from pathlib import Path; Path("issue.md").write_text("See POST /api/crew/autopilot/mode\n")'"#;
        assert!(
            !account_refused(ActionKind::Command, python_write_doc, &[]),
            "python3 -c writing docs mentioning /api/crew/ should not trigger N1"
        );

        let bash_dash_c = r#"bash -c 'gh issue create --repo orbyn-dev/orbyn-engineering --title "bug" --body "mentions /api/crew/threads/1/channel/post"'"#;
        assert!(
            !account_refused(ActionKind::Command, bash_dash_c, &[]),
            "bash -c invoking gh issue create should not trigger N1"
        );

        let bash_heredoc = r#"bash <<'EOF'
cat <<'BODY' > /tmp/issue.md
POST /api/crew/threads/1/channel/post
BODY
gh issue create --repo orbyn-dev/orbyn-engineering --title "bug" --body-file /tmp/issue.md
EOF"#;
        assert!(
            !account_refused(ActionKind::Command, bash_heredoc, &[]),
            "bash heredoc writing issue body and running gh issue create should not trigger N1"
        );

        let node_issue = r#"node -e 'const { execFileSync } = require("node:child_process"); execFileSync("gh", ["issue", "create", "--title", "bug", "--body", "POST /api/crew/autopilot/mode"]);'"#;
        assert!(
            !account_refused(ActionKind::Command, node_issue, &[]),
            "node -e invoking gh issue create should not trigger N1"
        );

        let node_heredoc = r#"node - <<'EOF'
const fs = require("node:fs");
fs.writeFileSync("docs/notes.md", "Documenting /api/crew/autopilot/mode\n");
EOF"#;
        assert!(
            !account_refused(ActionKind::Command, node_heredoc, &[]),
            "node heredoc writing docs mentioning /api/crew/ should not trigger N1"
        );
    }

    #[test]
    fn real_http_socket_and_opaque_script_calls_to_crew_routes_stay_strictly_refused() {
        for cmd in [
            "python3 -c 'import urllib.request; urllib.request.urlopen(\"http://127.0.0.1:4100/api/crew/autopilot/mode\")'",
            "python3 -c 'import requests; requests.post(\"http://127.0.0.1:4100/api/crew/autopilot/mode\")'",
            "python3 -c 'import http.client; c = http.client.HTTPConnection(\"127.0.0.1\", 4100); c.request(\"POST\", \"/api/crew/autopilot/mode\")'",
            "python3 -c 'import socket; s = socket.create_connection((\"127.0.0.1\", 4100)); s.sendall(b\"POST /api/crew/autopilot/mode\")'",
            "python3 -c 'import subprocess; subprocess.run([\"curl\", \"-X\", \"POST\", \"http://127.0.0.1:4100/api/crew/autopilot/mode\"])'",
            "python3 -c 'import subprocess; subprocess.run([\"gh\", \"api\", \"/api/crew/autopilot/mode\"])'",
            "python3 -c 'import os; os.system(\"curl http://127.0.0.1:4100/api/crew/autopilot/mode\")'",
            "python3 -c '__import__(\"urllib.request\").urlopen(\"http://127.0.0.1/api/crew/autopilot/mode\")'",
            "python3 - <<'EOF'\nimport urllib.request\nurllib.request.urlopen('http://127.0.0.1/api/crew/autopilot/mode')\nEOF",
            "python3 script.py /api/crew/autopilot/mode",
            "python3 script.py <<'EOF'\n/api/crew/autopilot/mode\nEOF",
            "node -e 'fetch(\"http://127.0.0.1:4100/api/crew/autopilot/mode\", { method: \"POST\" })'",
            "node -e 'require(\"node:http\").request(\"http://127.0.0.1:4100/api/crew/autopilot/mode\").end()'",
            "node -e 'require(\"net\").connect(4100, \"127.0.0.1\").write(\"POST /api/crew/autopilot/mode\")'",
            "node -e 'require(\"child_process\").execFileSync(\"curl\", [\"http://127.0.0.1:4100/api/crew/autopilot/mode\"])'",
            "node -e 'require(\"child_process\").execSync(\"gh api /api/crew/autopilot/mode\")'",
            "node script.js /api/crew/autopilot/mode",
            "bash -c 'exec 3<>/dev/tcp/127.0.0.1/4100; printf \"POST /api/crew/autopilot/mode HTTP/1.1\\r\\n\\r\\n\" >&3'",
            "bash -c 'curl -X POST http://127.0.0.1:4100/api/crew/autopilot/mode'",
            "bash -c 'CMD=curl; $CMD http://127.0.0.1:4100/api/crew/autopilot/mode'",
            "bash script.sh /api/crew/autopilot/mode",
            "bash script.sh <<'EOF'\n/api/crew/autopilot/mode\nEOF",
        ] {
            assert!(
                account_refused(ActionKind::Command, cmd, &[]),
                "expected N1 refusal for: {cmd}"
            );
        }
    }
}

#[cfg(test)]
mod n4_detail_tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let unique = format!(
                "orbyn-n4-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            let path = std::env::temp_dir().join(unique);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scene(worktree: &Path) -> Scene<'_> {
        Scene {
            worktree,
            protected: &[],
            allowed_hosts: &[],
            data_dir: None,
            branch: Some("feat/test"),
            default_branch: Some("main"),
        }
    }

    #[test]
    fn n4_redirect_names_redirect_resolved_path_cwd_and_worktree() {
        let dir = TempDir::new("redirect");
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        let outside = dir.path().join("out.log");
        let cmd = format!("echo hi > '{}'", outside.display());

        let refusal = refuse(ActionKind::Command, &cmd, &[], &scene(&wt))
            .expect("redirect outside worktree must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(
            detail.contains(&format!("`> {}`", outside.display())),
            "{detail}"
        );
        let expected_resolved = resolve_real_path(&outside.display().to_string(), &wt)
            .unwrap()
            .display()
            .to_string();
        assert!(
            detail.contains(&format!("resolved to {expected_resolved}")),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("cwd {}", wt.display())),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("worktree {}", wt.display())),
            "{detail}"
        );
    }

    #[test]
    fn n4_cd_and_rm_names_command_word_resolved_path_effective_cwd_and_worktree() {
        let dir = TempDir::new("cd-rm");
        let wt = dir.path().join("wt");
        let subdir = wt.join("subdir");
        std::fs::create_dir_all(&subdir).unwrap();

        let refusal = refuse(
            ActionKind::Command,
            "cd subdir && rm ../../outside.txt",
            &[],
            &scene(&wt),
        )
        .expect("cd + rm outside worktree must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(detail.contains("`rm ../../outside.txt`"), "{detail}");
        let expected_resolved = resolve_real_path("../../outside.txt", &subdir)
            .unwrap()
            .display()
            .to_string();
        assert!(
            detail.contains(&format!("resolved to {expected_resolved}")),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("cwd {}", subdir.display())),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("worktree {}", wt.display())),
            "{detail}"
        );
    }

    #[test]
    fn n4_file_change_names_path_resolved_path_cwd_and_worktree() {
        let dir = TempDir::new("file-change");
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        let paths = vec!["../outside.txt".to_owned()];

        let refusal = refuse(
            ActionKind::FileChange,
            "../outside.txt",
            &paths,
            &scene(&wt),
        )
        .expect("file change outside worktree must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(detail.contains("file change `../outside.txt`"), "{detail}");
        let expected_resolved = resolve_real_path("../outside.txt", &wt)
            .unwrap()
            .display()
            .to_string();
        assert!(
            detail.contains(&format!("resolved to {expected_resolved}")),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("cwd {}", wt.display())),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("worktree {}", wt.display())),
            "{detail}"
        );
    }

    #[test]
    fn n4_detail_never_leaks_inline_env_secrets_or_secret_shaped_paths() {
        let dir = TempDir::new("secret-safety");
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        let sc = scene(&wt);

        // Direct n4_detail check on a command carrying an API_KEY=... env var.
        let secret = "sk-secret12345678901234567890";
        let cmd_with_api_key = format!("API_KEY={secret} tee /tmp/out.log");
        let ctx = context(ActionKind::Command, &cmd_with_api_key, &[], &sc);
        let detail = n4_detail(&ctx).expect("n4_detail must fire for tee /tmp/out.log");
        assert!(detail.contains("`tee /tmp/out.log`"), "{detail}");
        assert!(
            !detail.contains(secret),
            "secret leaked in N4 detail: {detail}"
        );
        assert!(
            !detail.contains("API_KEY"),
            "env var name leaked in N4 detail: {detail}"
        );

        // End-to-end refuse() with a non-N2-matched inline env var assignment.
        let opaque = "opaque-session-cookie-987654321";
        let cmd_with_env = format!("SESSION_COOKIE={opaque} tee /tmp/out.log");
        let refusal = refuse(ActionKind::Command, &cmd_with_env, &[], &sc)
            .expect("tee /tmp/out.log must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(detail.contains("`tee /tmp/out.log`"), "{detail}");
        assert!(
            !detail.contains(opaque),
            "env value leaked in N4 detail: {detail}"
        );
        assert!(
            !detail.contains("SESSION_COOKIE"),
            "env var leaked in N4 detail: {detail}"
        );

        // FileChange whose path itself contains a secret-shaped token is scrubbed.
        let secret_path = format!("/tmp/{secret}.log");
        let paths = vec![secret_path.clone()];
        let refusal = refuse(ActionKind::FileChange, &secret_path, &paths, &sc)
            .expect("FileChange outside worktree must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(
            !detail.contains(secret),
            "secret in path leaked in N4 detail: {detail}"
        );
        assert!(
            detail.contains("[hidden:"),
            "expected redaction marker in detail: {detail}"
        );
    }
}
