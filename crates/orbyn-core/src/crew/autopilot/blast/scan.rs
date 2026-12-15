use std::sync::OnceLock;

use orbyn_contracts::{GuardCategory, GuardTargetKind};
use regex::Regex;

use super::cloud::{aws, az, docker, gcloud, git, gsutil};
use super::sql::destructive_sql;
use super::ssh::ssh;
use super::{Raw, Read, is_loopback};
use crate::crew::autopilot::shell::Simple;

pub(super) fn host_of(word: &str) -> (String, bool) {
    let word = word.trim().trim_matches(['\'', '"']);
    if word.is_empty() {
        return ("local socket".to_owned(), true);
    }
    if word.starts_with('/') || word.starts_with("unix:") || word.starts_with("npipe:") {
        return ("local socket".to_owned(), true);
    }
    let host = match word.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest).to_owned(),
        None => match word.rsplit_once(':') {
            Some((host, port))
                if port.chars().all(|c| c.is_ascii_digit()) && !host.contains(':') =>
            {
                host.to_owned()
            }
            _ => word.to_owned(),
        },
    };
    let host = host.to_lowercase();
    let local = is_loopback(&host);
    (host, local)
}

/// A comma-separated host list (`psql -h a,b`, a URL's authority): one target each. A list is local only if every host is.
pub(super) fn hosts(word: &str) -> Vec<Raw> {
    let word = word.trim().trim_matches(['\'', '"']);
    word.split(',').map(Raw::host).collect()
}

/// `%2F` and friends in a URL query value, enough to read a socket directory.
fn unescape(value: &str) -> String {
    value
        .replace("%2F", "/")
        .replace("%2f", "/")
        .replace("%3A", ":")
        .replace("%3a", ":")
}

/// The hosts of a URL (`postgresql://u:p@127.0.0.1:1,db.prod/app?host=x`), `None` for a word that is not one. An empty authority is a
/// local socket unless the query names `host=`/`hostaddr=`, which then decide.
pub(super) fn url_hosts(word: &str) -> Option<Vec<Raw>> {
    let word = word.trim().trim_matches(['\'', '"']);
    let (scheme, rest) = word.split_once("://")?;
    let valid = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    if !valid {
        return None;
    }
    if scheme.eq_ignore_ascii_case("file") {
        return Some(vec![Raw::local()]);
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let tail = &rest[end..];
    let host_part = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let mut out: Vec<Raw> = if host_part.is_empty() {
        Vec::new()
    } else {
        hosts(host_part)
    };
    if let Some((_, query)) = tail.split_once('?') {
        for pair in query.split(['&', '#']) {
            if let Some(value) = pair
                .strip_prefix("host=")
                .or_else(|| pair.strip_prefix("hostaddr="))
            {
                out.extend(hosts(&unescape(value)));
            } else if pair.starts_with("service=") {
                out.push(Raw::missing(GuardTargetKind::Host));
            }
        }
    }
    if out.is_empty() {
        out.push(Raw::local());
    }
    Some(out)
}

/// The hosts a libpq connection string (`host=a,b dbname=x`) names; `service=` names none that can be read, so it is unknown.
pub(super) fn conninfo_hosts(text: &str) -> Vec<Raw> {
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "host" | "hostaddr" => out.extend(hosts(value)),
            "service" => out.push(Raw::missing(GuardTargetKind::Host)),
            _ => {}
        }
    }
    out
}

fn scp_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(?:[^@/:\s]+@)?(\[[0-9a-fA-F:.]+\]|[^@/:\s]+):").expect("a fixed pattern")
    })
}

/// The remote hosts a path-like word names: a URL, or `host:path` / `user@host:path` as rsync and git write them. A word that is
/// a path, a drive (`C:`) or an option is not a host. A variable host is kept, so it is read as unresolved.
pub(super) fn remote_hosts(word: &str) -> Vec<Raw> {
    if word.starts_with('-')
        || word.starts_with('/')
        || word.starts_with('.')
        || word.starts_with('~')
    {
        return Vec::new();
    }
    if word.contains("://") {
        return url_hosts(word).unwrap_or_default();
    }
    let Some(captures) = scp_re().captures(word) else {
        return Vec::new();
    };
    let host = &captures[1];
    if host.len() == 1 && host.chars().all(|c| c.is_ascii_alphabetic()) {
        return Vec::new();
    }
    vec![Raw::host(host)]
}

fn env_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?:^|[\s;&|(])([A-Z][A-Z0-9_]*)=("(?:[^"\\]|\\.)*"|'[^']*'|[^\s;&|)]*)"#)
            .expect("a fixed pattern")
    })
}

/// The values the command text assigns to `names` in front of a program (`PGHOST=db psql ...`). The parser drops these words, so
/// they are read from the text.
pub(super) fn env_values(text: &str, names: &[&str]) -> Vec<String> {
    env_re()
        .captures_iter(text)
        .filter(|c| names.contains(&&c[1]))
        .map(|c| c[2].trim_matches(['"', '\'']).to_owned())
        .collect()
}

/// The names the command text assigns in front of a program.
pub(super) fn env_names(text: &str) -> Vec<String> {
    env_re()
        .captures_iter(text)
        .map(|c| c[1].to_owned())
        .collect()
}

/// Values of a flag written `--name value`, `--name=value` or, for a one-letter flag, `-nvalue`.
pub(super) fn flag_values(args: &[String], names: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < args.len() {
        let arg = args[at].as_str();
        for name in names {
            if arg == *name {
                if let Some(next) = args.get(at + 1) {
                    out.push(next.clone());
                }
            } else if let Some(rest) = arg.strip_prefix(&format!("{name}=")) {
                out.push(rest.to_owned());
            } else if name.len() == 2
                && !name.starts_with("--")
                && arg.starts_with(name)
                && arg.len() > 2
                && !arg.starts_with("--")
            {
                out.push(arg[2..].to_owned());
            }
        }
        at += 1;
    }
    out
}

/// The words that are not options, skipping the value of each option in `with_value`.
pub(super) fn positional<'a>(args: &'a [String], with_value: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
            continue;
        }
        if arg.starts_with('-') && arg.len() > 1 {
            skip = with_value.contains(&arg.as_str());
            continue;
        }
        out.push(arg.as_str());
    }
    out
}

pub(super) fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

/// A short-option cluster (`-rf`) holding one of `letters`.
pub(super) fn cluster(args: &[String], letters: &[char]) -> bool {
    args.iter().any(|a| {
        a.starts_with('-')
            && !a.starts_with("--")
            && a.chars().skip(1).any(|c| letters.contains(&c))
    })
}

/// Reads one simple command. `over` is the target of an `ssh` the command runs under: whatever the inner command reaches, it reaches
/// from that host.
pub(super) fn read(command: &Simple, text: &str, over: Option<&[Raw]>, out: &mut Vec<Read>) {
    let args = &command.args;
    let mut reads = Vec::new();
    match command.program.as_str() {
        "ssh" => {
            ssh(command, text, out);
            return;
        }
        "rm" if cluster(args, &['r', 'R']) || has_flag(args, "--recursive") => {
            reads.push(files("rm -r", command, over));
        }
        "find" if find_destroys(args) => reads.push(files("find -delete", command, over)),
        "rsync"
            if args.iter().any(|a| {
                a.starts_with("--delete") || a == "--del" || a == "--remove-source-files"
            }) =>
        {
            reads.push(files("rsync --delete", command, over));
        }
        "shred" | "truncate" => reads.push(files(&command.program, command, over)),
        "psql" | "mysql" | "mariadb" | "mongosh" | "mongo" | "redis-cli" | "cqlsh" => {
            reads.extend(database(command, text, over));
        }
        "aws" => reads.extend(aws(command, text, over)),
        "gcloud" => reads.extend(gcloud(command, text, over)),
        "az" => reads.extend(az(command, text, over)),
        "gsutil" => reads.extend(gsutil(command, text, over)),
        "docker" => reads.extend(docker(command, text, over)),
        "git" => reads.extend(git(command, text, over)),
        "docker-compose" => {
            let mut compose = command.clone();
            compose.args.insert(0, "compose".to_owned());
            reads.extend(docker(&compose, text, over));
        }
        other if !KNOWN_TOOLS.contains(&other) && !HARMLESS.contains(&other) => {
            suffix_scan(command, text, over, out);
        }
        _ => {}
    }
    out.extend(reads);
}

/// Programs the guard reads itself.
const KNOWN_TOOLS: [&str; 18] = [
    "ssh",
    "rm",
    "find",
    "rsync",
    "shred",
    "truncate",
    "psql",
    "mysql",
    "mariadb",
    "mongosh",
    "mongo",
    "redis-cli",
    "cqlsh",
    "aws",
    "gcloud",
    "az",
    "gsutil",
    "docker",
];

/// Programs that only print or search their arguments: a destructive tool named in them is text, not a command.
const HARMLESS: [&str; 19] = [
    "echo", "printf", "cat", "grep", "rg", "egrep", "fgrep", "ls", "head", "tail", "less", "man",
    "which", "type", "sed", "awk", "sudo", "doas", "su",
];

/// A program the guard does not know, followed by the name of a tool it does: a wrapper the parser did not unwrap (`unknown-tool
/// --flag rm -rf x`). Each later word that names a tool is read as the start of a command, so the wrapper cannot hide it.
fn suffix_scan(command: &Simple, text: &str, over: Option<&[Raw]>, out: &mut Vec<Read>) {
    for at in 0..command.args.len().min(16) {
        let word = &command.args[at];
        if word.starts_with('-') {
            continue;
        }
        let name = super::super::shell::program_name(word);
        if KNOWN_TOOLS.contains(&name.as_str()) || name == "git" || name == "docker-compose" {
            let inner = Simple {
                program: name,
                raw: word.clone(),
                args: command.args[at + 1..].to_vec(),
                redirects: Vec::new(),
            };
            read(&inner, text, over, out);
        }
    }
}

/// The programs a `find -exec` runs that remove files.
fn find_destroys(args: &[String]) -> bool {
    if has_flag(args, "-delete") {
        return true;
    }
    let Some(at) = args
        .iter()
        .position(|a| matches!(a.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"))
    else {
        return false;
    };
    args[at + 1..].iter().any(|a| {
        matches!(
            super::super::shell::program_name(a).as_str(),
            "rm" | "shred" | "unlink" | "truncate"
        )
    })
}

fn files(by: &str, command: &Simple, over: Option<&[Raw]>) -> Read {
    let mut targets = Vec::new();
    if let Some(over) = over {
        targets.extend_from_slice(over);
    } else if command.program == "rsync" {
        targets.extend(command.args.iter().flat_map(|a| remote_hosts(a)));
    }
    if targets.is_empty() {
        targets.push(Raw::local());
    }
    Read {
        category: GuardCategory::FileDeletion,
        matched_by: by.to_owned(),
        targets,
    }
}

// ---- databases -----------------------------------------------------------------------------------------------------------

const DB_URL_ENV: [&str; 8] = [
    "PGHOST",
    "PGHOSTADDR",
    "MYSQL_HOST",
    "DATABASE_URL",
    "REDIS_URL",
    "MONGODB_URI",
    "MONGO_URL",
    "CASSANDRA_HOST",
];

/// The queries a client is given on its command line.
fn inline_queries(command: &Simple) -> Vec<String> {
    if command.program == "redis-cli" {
        return vec![command.args.join(" ")];
    }
    flag_values(
        &command.args,
        &["-c", "--command", "-e", "--execute", "--eval"],
    )
}

/// A word that may be a URL or a connection string, read for the hosts it names.
fn db_hosts_of(word: &str, out: &mut Vec<Raw>) {
    if let Some(found) = url_hosts(word) {
        out.extend(found);
    } else if word.contains('=') {
        out.extend(conninfo_hosts(word));
    }
}

fn database(command: &Simple, text: &str, over: Option<&[Raw]>) -> Option<Read> {
    let args = &command.args;
    let queries = inline_queries(command);
    // A pipe, a here-doc, a redirect or `-f -` can feed the client SQL as well, even beside `-c`.
    let stdin = text.contains(['|', '<', '\n'])
        || args
            .windows(2)
            .any(|w| matches!(w[0].as_str(), "-f" | "--file") && w[1] == "-")
        || args.iter().any(|a| a == "--file=-");
    let mysql = matches!(command.program.as_str(), "mysql" | "mariadb");
    // What feeds the client, without the host words (a host named `drop.example.com` is not SQL).
    let mut fed_text = text.to_owned();
    for host in flag_values(args, &["-h", "--host", "--hostname"]) {
        fed_text = fed_text.replace(&host, " ");
    }
    for arg in args {
        if !arg.starts_with('-') && !queries.iter().any(|q| q == arg) {
            let mut named = Vec::new();
            db_hosts_of(arg, &mut named);
            if !named.is_empty() {
                fed_text = fed_text.replace(arg.as_str(), " ");
            }
        }
    }
    let word = queries
        .iter()
        .find_map(|q| destructive_sql(q, false, mysql))
        .or_else(|| {
            if stdin {
                destructive_sql(&fed_text, true, mysql)
            } else {
                None
            }
        })?;
    let matched_by = format!("{}: {word}", command.program);
    if let Some(over) = over {
        return Some(Read {
            category: GuardCategory::Database,
            matched_by,
            targets: over.to_vec(),
        });
    }
    let mut targets: Vec<Raw> = Vec::new();
    for arg in args {
        if arg.starts_with('-') || queries.iter().any(|q| q == arg) {
            continue;
        }
        db_hosts_of(arg, &mut targets);
    }
    for value in flag_values(args, &["-d", "--dbname", "-u", "--uri", "--url"]) {
        db_hosts_of(&value, &mut targets);
    }
    for host in flag_values(args, &["-h", "--host", "--hostname"]) {
        targets.extend(hosts(&host));
    }
    if !flag_values(args, &["-S", "--socket"]).is_empty() {
        targets.push(Raw::local());
    }
    for value in env_values(text, &DB_URL_ENV) {
        if let Some(found) = url_hosts(&value) {
            targets.extend(found);
        } else {
            targets.extend(hosts(&value));
        }
    }
    // A service name hides the host in a file this reads nothing of.
    if !env_values(text, &["PGSERVICE"]).is_empty() {
        targets.push(Raw::missing(GuardTargetKind::Host));
    }
    if command.program == "cqlsh"
        && let Some(host) = positional(
            args,
            &[
                "-u",
                "-p",
                "-k",
                "-e",
                "-f",
                "--username",
                "--password",
                "--keyspace",
                "--execute",
                "--file",
            ],
        )
        .first()
    {
        targets.extend(hosts(host));
    }
    if command.program == "mongosh"
        && targets.is_empty()
        && let Some(word) = positional(
            args,
            &["--eval", "--port", "-u", "-p", "--username", "--password"],
        )
        .iter()
        .find(|w| w.contains('/') || w.contains(':'))
    {
        let head = word.split('/').next().unwrap_or(word);
        targets.extend(hosts(head));
    }
    if targets.is_empty() {
        // The tool's default is whatever the environment says, which is not known here.
        targets.push(Raw::missing(GuardTargetKind::Host));
    }
    Some(Read {
        category: GuardCategory::Database,
        matched_by,
        targets,
    })
}
