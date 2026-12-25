//! Reading a command well enough to refuse what the always-denied list names. This is not a
//! shell: it splits a command into simple commands (on `;`, `&&`, `||`, `|`, `&`, newlines,
//! parentheses and backticks), unwraps `sudo`, `env`, `sh -c` and `eval`, drops quotes, and finds
//! the words that are paths, hosts and redirect targets. What it cannot see is in the README:
//! a script that does the forbidden thing inside itself, an obfuscated or encoded command, an
//! alias or a function. Where a word is a variable or `~`, it is read as outside the worktree.

mod network;
mod paths;

pub use network::{host_allowed, hosts, is_network, unreadable_target};
pub use paths::lexical;
pub use paths::{change_dir, is_path_like, outside, outside_from, relative, relative_from};

/// One command with its words and the targets of its redirects, quotes removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Simple {
    pub program: String,
    /// The first word as written, so `./run.sh` is still a path.
    pub raw: String,
    pub args: Vec<String>,
    pub redirects: Vec<String>,
}

const WRAPPERS: [&str; 18] = [
    "env",
    "command",
    "nohup",
    "time",
    "nice",
    "exec",
    "timeout",
    "stdbuf",
    "xargs",
    "caffeinate",
    "setsid",
    "chroot",
    "unshare",
    "flock",
    "watch",
    "parallel",
    "ionice",
    "aws-vault",
];
const SHELLS: [&str; 9] = [
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "cmd",
    "powershell",
    "pwsh",
];

/// The simple commands in `text`, wrappers undone and nested command text parsed too.
pub fn simple_commands(text: &str) -> Vec<Simple> {
    let mut out = Vec::new();
    parse(text, 0, &mut out);
    out
}

#[allow(unused_assignments)]
fn parse(text: &str, depth: u8, out: &mut Vec<Simple>) {
    if depth > 4 {
        return;
    }
    let mut words: Vec<String> = Vec::new();
    let mut redirects: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut redirect = false;
    let mut chars = text.chars().peekable();
    macro_rules! end_word {
        () => {
            if started {
                if redirect {
                    redirect = false;
                    if !word.starts_with('&') {
                        redirects.push(std::mem::take(&mut word));
                    }
                } else {
                    words.push(std::mem::take(&mut word));
                }
                word.clear();
                started = false;
            }
        };
    }
    macro_rules! end_command {
        () => {
            end_word!();
            redirect = false;
            finish(
                std::mem::take(&mut words),
                std::mem::take(&mut redirects),
                depth,
                out,
            );
        };
    }
    while let Some(c) = chars.next() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            } else if c == '\\' && open == '"' {
                if let Some(next) = chars.next() {
                    word.push(next);
                }
            } else {
                word.push(c);
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                started = true;
            }
            '\\' => {
                // A backslash at the end of a line joins it to the next: both characters go (agents often wrap long commands).
                if chars.peek() == Some(&'\r') {
                    chars.next();
                }
                if chars.peek() == Some(&'\n') {
                    chars.next();
                } else if let Some(next) = chars.next() {
                    word.push(next);
                    started = true;
                }
            }
            c if c.is_whitespace() && c != '\n' => {
                end_word!();
            }
            '&' if chars.peek() == Some(&'>') => {}
            '(' | ')' if started && !word.ends_with('$') => word.push(c),
            ';' | '\n' | '|' | '&' | '(' | ')' | '`' => {
                end_command!();
            }
            '>' | '<' => {
                // A bare file descriptor in front of it (`2>`) is not a word.
                if started && word.chars().all(|d| d.is_ascii_digit()) {
                    word.clear();
                    started = false;
                } else {
                    end_word!();
                }
                if chars.peek() == Some(&c) {
                    chars.next();
                }
                if c == '>' {
                    redirect = true;
                }
                // `2>&1`: the `&1` is a descriptor, not a file.
                if chars.peek() == Some(&'&') {
                    chars.next();
                    word.push('&');
                    started = true;
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    end_command!();
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !name.starts_with(|c: char| c.is_ascii_digit())
    })
}

/// The name a program goes by: its last path part, lowercase, with no `.exe`.
pub fn program_name(word: &str) -> String {
    let base = word
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
        .to_lowercase();
    match base.strip_suffix(".exe") {
        Some(stripped) => stripped.to_owned(),
        None => base,
    }
}

/// The options of a wrapper that take a value as a separate word (`sudo -u root`, `xargs -I {}`, `env -u NAME`): the value is not the
/// program.
fn value_options(wrapper: &str) -> &'static [&'static str] {
    match wrapper {
        "sudo" => &[
            "-u",
            "-g",
            "-h",
            "-p",
            "-C",
            "-T",
            "-r",
            "-t",
            "-U",
            "-D",
            "-R",
            "--user",
            "--group",
            "--host",
            "--prompt",
            "--close-from",
            "--command-timeout",
            "--role",
            "--type",
            "--other-user",
            "--chdir",
            "--chroot",
        ],
        "doas" => &["-u", "-C"],
        "env" => &["-u", "-C", "-S", "--unset", "--chdir", "--split-string"],
        "xargs" => &[
            "-I",
            "-n",
            "-P",
            "-L",
            "-s",
            "-d",
            "-E",
            "-a",
            "-J",
            "-R",
            "-S",
            "--max-args",
            "--max-procs",
            "--max-lines",
            "--max-chars",
            "--delimiter",
            "--arg-file",
            "--replace",
            "--eof",
        ],
        "nice" => &["-n", "--adjustment"],
        "timeout" => &["-s", "-k", "--signal", "--kill-after"],
        "stdbuf" => &["-i", "-o", "-e"],
        "time" => &["-f", "-o", "--format", "--output"],
        "exec" => &["-a"],
        "caffeinate" => &["-t", "-w"],
        "flock" => &["-w", "-E", "--timeout", "--conflict-exit-code"],
        "watch" => &["-n", "--interval"],
        "parallel" => &[
            "-j",
            "-n",
            "-N",
            "-S",
            "-a",
            "--jobs",
            "--max-args",
            "--sshlogin",
        ],
        "ionice" => &["-c", "-n", "-p", "--class", "--classdata"],
        _ => &[],
    }
}

/// Drops a wrapper's options, their values, `--`, assignments and a bare number or duration (`timeout 5s`), leaving its command.
fn skip_options(words: &mut Vec<String>, wrapper: &str) -> Option<String> {
    let values = value_options(wrapper);
    let mut split = None;
    while let Some(word) = words.first().cloned() {
        if word == "--" {
            words.remove(0);
            break;
        }
        if wrapper == "env" {
            // `env -S'cmd'` and `env --split-string='cmd'`: the value is attached.
            let attached = word.strip_prefix("--split-string=").or_else(|| {
                word.strip_prefix("-S")
                    .filter(|v| !v.is_empty() && !word.starts_with("--"))
            });
            if let Some(value) = attached {
                split = Some(value.to_owned());
                words.remove(0);
                continue;
            }
        }
        if word.starts_with('-') && word.len() > 1 {
            words.remove(0);
            if values.contains(&word.as_str()) && !words.is_empty() {
                let value = words.remove(0);
                // `env -S 'cmd args'` runs the string as a command line.
                if wrapper == "env" && matches!(word.as_str(), "-S" | "--split-string") {
                    split = Some(value);
                }
            }
        } else if is_assignment(&word)
            || word
                .trim_end_matches(['s', 'm', 'h', 'd'])
                .parse::<f64>()
                .is_ok()
        {
            words.remove(0);
        } else {
            break;
        }
    }
    // These take a positional word before the command: the lock file, the new root. `aws-vault exec <profile>` likewise.
    if matches!(wrapper, "flock" | "chroot") && !words.is_empty() && split.is_none() {
        words.remove(0);
    }
    if wrapper == "flock"
        && split.is_none()
        && matches!(words.first().map(String::as_str), Some("-c" | "--command"))
        && words.len() > 1
    {
        split = Some(words[1].clone());
        words.clear();
    }
    if wrapper == "aws-vault" {
        if let Some(at) = words.iter().position(|w| w == "--") {
            words.drain(..=at);
        } else if let Some(at) = words.iter().position(|w| w == "exec") {
            // No `--`: the word after `exec` and its options is the profile, and what follows is the command.
            words.drain(..=at);
            while words.first().is_some_and(|w| w.starts_with('-')) {
                let option = words.remove(0);
                if matches!(
                    option.as_str(),
                    "--duration"
                        | "-d"
                        | "--region"
                        | "--mfa-token"
                        | "-t"
                        | "--prompt"
                        | "--backend"
                ) && !words.is_empty()
                {
                    words.remove(0);
                }
            }
            if !words.is_empty() {
                words.remove(0);
            }
        } else {
            words.clear();
        }
    }
    split
}

fn finish(mut words: Vec<String>, redirects: Vec<String>, depth: u8, out: &mut Vec<Simple>) {
    for word in &words {
        nested(word, depth, out);
    }
    loop {
        while words.first().is_some_and(|w| is_assignment(w)) {
            words.remove(0);
        }
        let Some(first) = words.first() else { return };
        let name = program_name(first);
        if name == "sudo" || name == "doas" || name == "su" {
            // A privilege change is refused on its own; the command it wraps is read too.
            out.push(Simple {
                program: name.clone(),
                raw: words[0].clone(),
                args: words[1..].to_vec(),
                redirects: Vec::new(),
            });
            words.remove(0);
            skip_options(&mut words, &name);
            continue;
        }
        if WRAPPERS.contains(&name.as_str()) {
            words.remove(0);
            if let Some(split) = skip_options(&mut words, &name) {
                let line = format!("{split} {}", words.join(" "));
                parse(&line, depth + 1, out);
                return;
            }
            if words.is_empty() {
                return;
            }
            continue;
        }
        break;
    }
    let name = program_name(&words[0]);
    let args = words[1..].to_vec();
    if name == "eval" {
        parse(&args.join(" "), depth + 1, out);
        return;
    }
    if (SHELLS.contains(&name.as_str()) || name == "script")
        && let Some(at) = args.iter().position(|a| {
            let a = a.to_lowercase();
            matches!(
                a.as_str(),
                "-c" | "-lc" | "-ic" | "/c" | "/k" | "-command" | "-c:" | "--command"
            )
        })
        && let Some(inner) = args.get(at + 1)
    {
        parse(inner, depth + 1, out);
    }
    out.push(Simple {
        program: name,
        raw: words[0].clone(),
        args,
        redirects,
    });
}

/// Command substitution inside a word: `$(...)` and backticks.
fn nested(word: &str, depth: u8, out: &mut Vec<Simple>) {
    if let Some(at) = word.find("$(") {
        let rest = &word[at + 2..];
        let end = rest.rfind(')').unwrap_or(rest.len());
        parse(&rest[..end], depth + 1, out);
    }
    if word.matches('`').count() >= 2
        && let (Some(a), Some(b)) = (word.find('`'), word.rfind('`'))
        && b > a
    {
        parse(&word[a + 1..b], depth + 1, out);
    }
}

#[cfg(test)]
mod tests;
