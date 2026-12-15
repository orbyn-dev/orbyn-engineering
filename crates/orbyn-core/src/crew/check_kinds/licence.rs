//! The `licence_scan` check (#793, docs/crew.md "Check kinds this version does not run"). The allowed
//! licences are the project's own data: `licences.allowed` in `.orbyn/crew.json`, read at the commit the
//! task started from so a worker's edit cannot widen it. Orbyn ships no default list; with none the
//! check is not configured and the caller reports it `skipped`, so it never passes or fails.
//!
//! The licences come from what is on disk, with no network and no new dependency: `cargo metadata
//! --offline --locked` for Rust (the workspace's own crates are the project, not its dependencies) and
//! the `license` of every installed package's `package.json` for npm. A licence that is missing, not an
//! SPDX expression, or not covered by the list is a finding, never a pass.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use orbyn_contracts::CheckOutcome;
use serde_json::Value;

use crate::crew::RULES_FILE;
use crate::crew::checks::{Ran, Site, ran};
use crate::error::CoreError;
use crate::source_control::git::{git_hardened, text};

/// The most `crew.json` is read at.
const POLICY_BYTES: usize = 64 * 1024;
/// The most licences a list names, and the longest one.
const MOST_ALLOWED: usize = 256;
const LONGEST_ID: usize = 100;
/// The most `cargo metadata` may print.
const METADATA_BYTES: usize = 64 * 1024 * 1024;
/// The largest `package.json` read; a bigger one has an unknown licence.
const MANIFEST_BYTES: u64 = 1024 * 1024;
/// How deep below the checkout a `package.json` is looked for, and how many installed packages are read.
const PROJECT_DEPTH: usize = 4;
const MOST_PACKAGES: usize = 200_000;
/// The most findings the log lists.
const LISTED: usize = 50;

/// What the scan decided, or that it has no list to decide with.
pub(in crate::crew) enum Scan {
    Done(Box<Ran>),
    NotConfigured,
}

/// One dependency and the licence it declares.
struct Package {
    ecosystem: &'static str,
    name: String,
    version: String,
    /// An SPDX expression, or `None` when the package declares none.
    licence: Option<String>,
}

impl Package {
    fn label(&self) -> String {
        format!("{}:{}@{}", self.ecosystem, self.name, self.version)
    }
}

pub(in crate::crew) async fn scan(
    site: &Site<'_>,
    allowed_for: Duration,
    description: String,
    started: Instant,
) -> Scan {
    let failed = |why: String| {
        let mut result = ran(
            CheckOutcome::Error,
            description.clone(),
            why.clone(),
            started,
        );
        result.reason = Some(why);
        Scan::Done(Box::new(result))
    };
    let Some(commit) = site.base else {
        // There is no commit to read the project's list at, and the checkout's copy is the worker's.
        return Scan::NotConfigured;
    };
    let allowed = match allow_list(site.worktree, commit).await {
        Ok(Some(list)) => list,
        Ok(None) => return Scan::NotConfigured,
        Err(why) => return failed(why),
    };
    let mut packages: Vec<Package> = Vec::new();
    if site.worktree.join("Cargo.toml").is_file() {
        match rust_packages(site.worktree, allowed_for).await {
            Ok(mut found) => packages.append(&mut found),
            Err(why) => return failed(why),
        }
    }
    let root = site.worktree.to_path_buf();
    let npm = tokio::task::spawn_blocking(move || npm_packages(&root)).await;
    match npm {
        Ok(Ok(mut found)) => packages.append(&mut found),
        Ok(Err(why)) => return failed(why),
        Err(_) => return failed("The npm licences could not be read.".to_owned()),
    }
    if packages.is_empty() {
        let why =
            "No Rust or npm dependency was found to read, so no licence was verified.".to_owned();
        let mut result = ran(CheckOutcome::Skipped, description, why.clone(), started);
        result.reason = Some(why);
        return Scan::Done(Box::new(result));
    }
    let set: HashSet<String> = allowed.iter().map(|id| id.to_lowercase()).collect();
    let mut findings: Vec<(String, String)> = Vec::new();
    for package in &packages {
        match &package.licence {
            None => findings.push((package.label(), "declares no licence".to_owned())),
            Some(expression) if !permitted(expression, &set) => findings.push((
                package.label(),
                format!("declares {expression}, which the allowed licences do not cover"),
            )),
            Some(_) => {}
        }
    }
    let rust = packages.iter().filter(|p| p.ecosystem == "rust").count();
    let npm = packages.len() - rust;
    let counts = format!(
        "{} package(s) read (rust {rust}, npm {npm}) against {} allowed licence(s)\n",
        packages.len(),
        allowed.len()
    );
    if findings.is_empty() {
        return Scan::Done(Box::new(ran(
            CheckOutcome::Pass,
            description,
            format!("{counts}every licence is allowed\n"),
            started,
        )));
    }
    let mut log = format!(
        "{counts}{} package(s) with a licence the project does not allow\n",
        findings.len()
    );
    for (label, why) in findings.iter().take(LISTED) {
        log.push_str(&format!("{label}: {why}\n"));
    }
    if findings.len() > LISTED {
        log.push_str(&format!("and {} more\n", findings.len() - LISTED));
    }
    let mut result = ran(CheckOutcome::Fail, description, log, started);
    let listed: Vec<String> = findings
        .iter()
        .take(5)
        .map(|(label, _)| format!("`{label}`"))
        .collect();
    result.reason = Some(format!(
        "{} dependency licence(s) are unknown or not allowed: {}{}.",
        findings.len(),
        listed.join(", "),
        if findings.len() > 5 { " and more" } else { "" }
    ));
    result.names = findings.into_iter().map(|(label, _)| label).collect();
    Scan::Done(Box::new(result))
}

/// `licences.allowed` of `.orbyn/crew.json` at `commit`: `None` when the project has not set one, an
/// error in words when it is set wrongly.
async fn allow_list(repo: &Path, commit: &str) -> Result<Option<Vec<String>>, String> {
    let read = |why: CoreError| why.public_message();
    if git_hardened(repo, &["ls-tree", commit, "--", RULES_FILE])
        .await
        .map_err(read)?
        .is_empty()
    {
        return Ok(None);
    }
    let shown = git_hardened(repo, &["show", &format!("{commit}:{RULES_FILE}")])
        .await
        .map_err(read)?;
    if shown.len() > POLICY_BYTES {
        return Err(format!(
            "{RULES_FILE} is over 64 KiB, so its allowed licences cannot be read."
        ));
    }
    let value: Value = serde_json::from_str(&text(&shown))
        .map_err(|why| format!("{RULES_FILE} is not valid JSON: {why}"))?;
    let Some(section) = value.get("licences") else {
        return Ok(None);
    };
    let wrong = |what: &str| Err(format!("{RULES_FILE} licences: {what}"));
    let Some(section) = section.as_object() else {
        return wrong("must be an object with an `allowed` list.");
    };
    if section.keys().any(|key| key != "allowed") {
        return wrong("only `allowed` is read.");
    }
    let Some(Value::Array(list)) = section.get("allowed") else {
        return wrong("`allowed` must be a list of licence identifiers.");
    };
    if list.is_empty() {
        return wrong(
            "`allowed` is empty, so every dependency would be a finding; name the licences the project allows.",
        );
    }
    if list.len() > MOST_ALLOWED {
        return wrong("`allowed` names too many licences.");
    }
    let mut ids = Vec::with_capacity(list.len());
    for item in list {
        match item.as_str().map(str::trim) {
            Some(id) if !id.is_empty() && id.len() <= LONGEST_ID => ids.push(id.to_owned()),
            _ => {
                return wrong("each `allowed` entry must be a non-empty identifier such as `MIT`.");
            }
        }
    }
    Ok(Some(ids))
}

/// Whether an SPDX licence expression is covered: `OR` needs one side allowed, `AND` both, `WITH` is
/// judged by its licence (an exception only widens one), `/` reads as `OR` as Cargo spells it. An
/// expression that does not parse is not covered. `allowed` holds lower-case identifiers.
pub(in crate::crew) fn permitted(expression: &str, allowed: &HashSet<String>) -> bool {
    let spaced = expression
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('/', " OR ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mut at = 0;
    match either(&tokens, &mut at, allowed) {
        Some(yes) if at == tokens.len() => yes,
        _ => false,
    }
}

fn is_word(token: &str, word: &str) -> bool {
    token.eq_ignore_ascii_case(word)
}

fn either(tokens: &[&str], at: &mut usize, allowed: &HashSet<String>) -> Option<bool> {
    let mut yes = both(tokens, at, allowed)?;
    while tokens.get(*at).is_some_and(|t| is_word(t, "OR")) {
        *at += 1;
        let next = both(tokens, at, allowed)?;
        yes = yes || next;
    }
    Some(yes)
}

fn both(tokens: &[&str], at: &mut usize, allowed: &HashSet<String>) -> Option<bool> {
    let mut yes = atom(tokens, at, allowed)?;
    while tokens.get(*at).is_some_and(|t| is_word(t, "AND")) {
        *at += 1;
        let next = atom(tokens, at, allowed)?;
        yes = yes && next;
    }
    Some(yes)
}

fn atom(tokens: &[&str], at: &mut usize, allowed: &HashSet<String>) -> Option<bool> {
    let token = *tokens.get(*at)?;
    *at += 1;
    if token == "(" {
        let yes = either(tokens, at, allowed)?;
        if tokens.get(*at) != Some(&")") {
            return None;
        }
        *at += 1;
        return Some(yes);
    }
    if token == ")"
        || ["AND", "OR", "WITH"]
            .iter()
            .any(|word| is_word(token, word))
    {
        return None;
    }
    if tokens.get(*at).is_some_and(|t| is_word(t, "WITH")) {
        // The exception must be named; it never makes a licence that is not allowed allowed.
        let exception = tokens.get(*at + 1)?;
        if ["(", ")", "AND", "OR", "WITH"]
            .iter()
            .any(|word| is_word(exception, word))
        {
            return None;
        }
        *at += 2;
    }
    Some(allowed.contains(&token.to_lowercase()))
}

/// Every non-workspace package `cargo metadata` resolves, from the local registry cache only. `--locked`
/// keeps it from rewriting `Cargo.lock` in the checkout: a stale lock file is an error, not a guess.
async fn rust_packages(root: &Path, allowed_for: Duration) -> Result<Vec<Package>, String> {
    if allowed_for.is_zero() {
        return Err("The task's time budget ran out before this check could run.".to_owned());
    }
    let mut command = tokio::process::Command::new("cargo");
    command
        .args(["metadata", "--offline", "--locked", "--format-version", "1"])
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    crate::host::child_env::for_tool(command.as_std_mut());
    let child = crate::host::process::ManagedChild::spawn(command).map_err(|why| {
        format!(
            "The Rust licences could not be read: cargo could not start: {}",
            why.public_message()
        )
    })?;
    let output =
        match tokio::time::timeout(allowed_for, child.output_capped(METADATA_BYTES, 64 * 1024))
            .await
        {
            Err(_) => {
                return Err(
                    "The Rust licences could not be read: cargo metadata ran out of time."
                        .to_owned(),
                );
            }
            Ok(Err(_)) => {
                return Err(
                    "The Rust licences could not be read: cargo metadata printed too much."
                        .to_owned(),
                );
            }
            Ok(Ok(output)) => output,
        };
    if !output.status.success() {
        let errors = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "The Rust licences could not be read offline: {}",
            crate::crew::checks::tail(&errors, 400)
        ));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout).map_err(|_| {
        "The Rust licences could not be read: cargo metadata printed something else.".to_owned()
    })?;
    let members: HashSet<&str> = metadata
        .get("workspace_members")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let Some(list) = metadata.get("packages").and_then(Value::as_array) else {
        return Err(
            "The Rust licences could not be read: cargo metadata listed no packages.".to_owned(),
        );
    };
    let mut found = Vec::new();
    for item in list {
        if item
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| members.contains(id))
        {
            continue;
        }
        let field = |name: &str| {
            item.get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        found.push(Package {
            ecosystem: "rust",
            name: field("name"),
            version: field("version"),
            licence: item
                .get("license")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned),
        });
    }
    Ok(found)
}

/// Every installed package under the `node_modules` of each project the checkout holds. A project that
/// declares dependencies and has none installed cannot be read, which is an error and not a pass.
fn npm_packages(root: &Path) -> Result<Vec<Package>, String> {
    let mut found = Vec::new();
    let mut pending: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        let manifest = dir.join("package.json");
        if manifest.is_file() {
            let installed = dir.join("node_modules");
            if installed.is_dir() {
                read_installed(&installed, 0, &mut found)?;
            } else if declares_dependencies(&manifest) {
                let shown = dir.strip_prefix(root).unwrap_or(&dir).display().to_string();
                return Err(format!(
                    "The npm licences could not be read: the dependencies of {} are not installed, and licences come from the installed packages.",
                    if shown.is_empty() {
                        "package.json".to_owned()
                    } else {
                        format!("{shown}/package.json")
                    }
                ));
            }
        }
        if depth >= PROJECT_DEPTH {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if matches!(name.as_ref(), ".git" | "node_modules" | "target") {
                continue;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                pending.push((entry.path(), depth + 1));
            }
        }
    }
    Ok(found)
}

fn declares_dependencies(manifest: &Path) -> bool {
    let Ok(bytes) = std::fs::read(manifest) else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    ["dependencies", "devDependencies", "optionalDependencies"]
        .iter()
        .any(|key| {
            value
                .get(key)
                .and_then(Value::as_object)
                .is_some_and(|map| !map.is_empty())
        })
}

/// Reads each package folder of one `node_modules`, scoped ones and packages nested under another.
/// A link is not read: a workspace's own package is the project, not a dependency.
fn read_installed(modules: &Path, depth: usize, found: &mut Vec<Package>) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(modules) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        if name.starts_with('@') {
            let Ok(scoped) = std::fs::read_dir(entry.path()) else {
                continue;
            };
            for inner in scoped.flatten() {
                if inner.file_type().is_ok_and(|kind| kind.is_dir()) {
                    read_package(&inner.path(), depth, found)?;
                }
            }
        } else {
            read_package(&entry.path(), depth, found)?;
        }
    }
    Ok(())
}

fn read_package(dir: &Path, depth: usize, found: &mut Vec<Package>) -> Result<(), String> {
    if found.len() >= MOST_PACKAGES {
        return Err(
            "The npm licences could not be read: more installed packages than this check reads."
                .to_owned(),
        );
    }
    let folder = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let manifest = dir.join("package.json");
    let value = match std::fs::metadata(&manifest) {
        Ok(meta) if meta.is_file() && meta.len() <= MANIFEST_BYTES => std::fs::read(&manifest)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()),
        _ => None,
    };
    let text = |key: &str| {
        value
            .as_ref()
            .and_then(|v| v.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    found.push(Package {
        ecosystem: "npm",
        name: text("name").unwrap_or(folder),
        version: text("version").unwrap_or_else(|| "unknown".to_owned()),
        licence: value.as_ref().and_then(npm_licence),
    });
    if depth < 8 && dir.join("node_modules").is_dir() {
        read_installed(&dir.join("node_modules"), depth + 1, found)?;
    }
    Ok(())
}

/// The licence a `package.json` declares: the `license` string or `{type}` object, or the old
/// `licenses` list, whose entries are alternatives.
fn npm_licence(manifest: &Value) -> Option<String> {
    let one = |value: &Value| -> Option<String> {
        value
            .as_str()
            .or_else(|| value.get("type").and_then(Value::as_str))
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    if let Some(found) = manifest.get("license").and_then(one) {
        return Some(found);
    }
    let list = manifest.get("licenses")?.as_array()?;
    let all: Vec<String> = list.iter().filter_map(one).collect();
    (!all.is_empty() && all.len() == list.len()).then(|| format!("({})", all.join(" OR ")))
}
