use std::path::{Path, PathBuf};

use orbyn_contracts::ActionKind;

use super::super::shell::{self, Simple, outside, outside_from, relative};
use super::rules_git::has_windows_drive_or_backslash;
use super::{Ctx, resolve_real_path};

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
pub(super) fn git_parts(command: &Simple) -> Option<GitParts> {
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
pub(in crate::crew::autopilot) fn writes(command: &Simple) -> Vec<String> {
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
pub(in crate::crew::autopilot) fn write_targets(ctx: &Ctx<'_>) -> Vec<(String, Option<PathBuf>)> {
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
pub(super) fn n4_detail(ctx: &Ctx<'_>) -> Option<String> {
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
pub(in crate::crew::autopilot) fn written(ctx: &Ctx<'_>) -> Vec<String> {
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
