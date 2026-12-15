use std::sync::OnceLock;

use orbyn_contracts::ActionKind;
use regex::Regex;

use super::super::shell::{self, Simple};
use crate::account::changes::{account_paths_in, changes_account_state};
use crate::crew::changes::crew_change;
use crate::redaction::changes::redaction_change;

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
pub(super) fn is_connecting_command(command: &Simple, commands: &[Simple], target: &str) -> bool {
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
