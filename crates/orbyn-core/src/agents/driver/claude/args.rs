use std::ffi::OsString;
use std::path::{Path, PathBuf};

use orbyn_contracts::PermissionMode;
use serde_json::Value;

use super::parity::auto_mode::is_auto_mode_disabled;
use super::settings::{base_settings, library_agents, run_settings_path};
use crate::agents::console::ConsoleSpec;
use crate::agents::driver::{CLAUDE_APPROVE_TOOL, RunKind, RunSpec};

/// Maps catalog effort identifiers to the CLI/SDK effort wire value:
/// `"ultracode"` runs at `"xhigh"`, `"ultrathink"` is prompt-injected so no
/// effort flag is sent, and all other values pass through unchanged.
pub(crate) fn normalize_effort(effort: &str) -> Option<&str> {
    match effort {
        "ultracode" => Some("xhigh"),
        "ultrathink" => None,
        other => Some(other),
    }
}

fn is_slash_command(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix('/') else {
        return false;
    };
    let token = rest.split_whitespace().next().unwrap_or("");
    !token.is_empty() && !token.contains('/')
}

fn contains_ultrathink_word(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let needle = b"ultrathink";
    let mut start = 0;
    while let Some(rel) = lower[start..].find("ultrathink") {
        let pos = start + rel;
        let end = pos + needle.len();
        let before_ok =
            pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_');
        let after_ok =
            end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if before_ok && after_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

/// Injects `"Ultrathink:\n"` into `prompt` when `effort == Some("ultrathink")`,
/// leaving empty prompts, slash commands, and prompts that already contain the
/// word `ultrathink` untouched.
pub(crate) fn apply_effort_prompt(prompt: &str, effort: Option<&str>) -> String {
    if effort != Some("ultrathink") {
        return prompt.to_owned();
    }
    let trimmed = prompt.trim_start();
    if trimmed.is_empty() || is_slash_command(trimmed) || contains_ultrathink_word(prompt) {
        return prompt.to_owned();
    }
    format!("Ultrathink:\n{prompt}")
}

/// Resolves the Claude `--permission-mode` / SDK `permissionMode` value.
/// Returns `"auto"` only when `mode == PermissionMode::Auto` and Claude settings
/// have not disabled auto mode; otherwise `"default"`.
pub(crate) fn permission_mode_arg(
    mode: PermissionMode,
    cwd: &Path,
    config_dir: Option<&Path>,
) -> &'static str {
    if mode == PermissionMode::Auto && !is_auto_mode_disabled(cwd, config_dir) {
        "auto"
    } else {
        "default"
    }
}

/// The exact command line for one run. Tests pin this.
pub fn run_args(spec: &RunSpec, mcp_config: &Path) -> Vec<OsString> {
    run_args_with_config(spec, mcp_config, None)
}

/// The exact command line for one run, resolving `disableAutoMode` against an
/// optional per-instance `CLAUDE_CONFIG_DIR`.
pub(crate) fn run_args_with_config(
    spec: &RunSpec,
    mcp_config: &Path,
    config_dir: Option<&Path>,
) -> Vec<OsString> {
    let permission_mode = permission_mode_arg(spec.mode, &spec.cwd, config_dir);
    let mut args: Vec<OsString> = [
        "-p",
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        // Echoes the prompt as the CLI takes it up, which is how a run tells its own turn from one
        // the CLI ran for a finished background agent.
        "--replay-user-messages",
        "--permission-mode",
        permission_mode,
        "--mcp-config",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    args.push(mcp_config.into());
    // Every settings source still loads, so the checkout's CLAUDE.md, skills and `.mcp.json` work: a real 2.1.318
    // run with `--setting-sources user` lost CLAUDE.md, the project's skills and the library's skills alike. What a
    // checkout's `.claude/settings.json` could do to Orbyn's write scope is shut off in the run's own `--settings`
    // instead (see `guarded_settings`). The library's agents come below, because `--add-dir` loads only skills.
    if let Some(agents) = library_agents(&spec.library) {
        args.push("--agents".into());
        args.push(agents.to_string().into());
    }
    // The run starts in the checkout, so the project's own instructions, hooks and
    // `.mcp.json` are the primary ones, and the library comes in with `--add-dir`:
    // on 2.1.150 that loads its skills and nothing else. A session begun before this
    // started in the library, and resumes there with the checkout added instead.
    for extra in [&spec.checkout, &spec.library] {
        if *extra != spec.cwd && (extra != &spec.library || spec.library != spec.checkout) {
            args.push("--add-dir".into());
            args.push(extra.clone().into());
        }
    }
    // The run's own copy of the device-local skills, laid out as a `.claude/skills`
    // root, so the CLI's native discovery sees them too. It is private to this run.
    if let Some(local_skills) = &spec.local_skills {
        args.push("--add-dir".into());
        args.push(local_skills.clone().into());
    }
    args.push("--permission-prompt-tool".into());
    args.push(CLAUDE_APPROVE_TOOL.into());
    if let Some(model) = &spec.model {
        args.push("--model".into());
        args.push(model.into());
    }
    if let Some(effort) = spec.effort.as_deref().and_then(normalize_effort) {
        args.push("--effort".into());
        args.push(effort.into());
    }
    args.push("--settings".into());
    args.push(run_settings_path(spec).into());
    // `/goal` reaches Claude bare over stdin so the CLI recognizes it as a slash command;
    // attach `spec.context` (including `<chief_of_staff_coordinator>`) via `--append-system-prompt`
    // so CLI goal turns retain the same workspace and coordinator context as SDK turns.
    if matches!(spec.kind, RunKind::Goal(_)) && !spec.context.trim().is_empty() {
        args.push("--append-system-prompt".into());
        args.push(spec.context.clone().into());
    }
    if let Some(session) = &spec.resume {
        args.push("--resume".into());
        args.push(session.into());
    } else if let Some(session) = spec
        .confine
        .as_ref()
        .and_then(|rules| rules.fresh_session())
    {
        // A confined worker's first turn names its session, so the rules can allow that one
        // transcript before Claude has written it.
        args.push("--session-id".into());
        args.push(session.into());
    }
    args
}

/// Claude keeps a session under the folder it started in. Sessions begun when runs
/// started in the library are still there, so one found only under the library's
/// folder resumes from the library; everything else starts in the checkout.
pub fn session_cwd(root: &Path, checkout: &Path, session: Option<&str>) -> PathBuf {
    session_cwd_in(
        crate::agents::usage::history_root(crate::agents::usage::Engine::Claude).as_deref(),
        root,
        checkout,
        session,
    )
}

pub(super) fn session_cwd_in(
    history: Option<&Path>,
    root: &Path,
    checkout: &Path,
    session: Option<&str>,
) -> PathBuf {
    let (Some(history), Some(session)) = (history, session) else {
        return checkout.to_path_buf();
    };
    let has = |dir: &Path| {
        history
            .join(crate::agents::claude_history::project_folder_name(
                &dir.to_string_lossy(),
            ))
            .join(format!("{session}.jsonl"))
            .is_file()
    };
    if checkout != root && !has(checkout) && has(root) {
        root.to_path_buf()
    } else {
        checkout.to_path_buf()
    }
}

/// Claude's interactive command line on a run's session, started where the session
/// lives and given the other folder with `--add-dir`.
pub fn console_args(console: &ConsoleSpec<'_>) -> Vec<OsString> {
    let cwd = session_cwd(console.root, console.checkout, Some(console.session));
    let mut args: Vec<OsString> = vec!["--resume".into(), console.session.into()];
    if let Some(model) = console.model {
        args.extend(["--model".into(), model.into()]);
    }
    args.extend(["--permission-mode".into(), "default".into()]);
    // The same protection as a run: a checkout's allow rules and hooks must not decide a tool call that Orbyn's
    // write scope covers, and the library's settings and agents apply as they do to a run. The person at the
    // terminal still answers every write, so a project's `allow` never skips that question.
    // The `mcp__*` ask rule a run adds in `launch_settings` is left off on purpose: the person is
    // at the keyboard and answers connector calls in their own CLI as they always have.
    args.extend([
        "--settings".into(),
        Value::Object(base_settings(console.root))
            .to_string()
            .into(),
    ]);
    if let Some(agents) = library_agents(console.root) {
        args.extend(["--agents".into(), agents.to_string().into()]);
    }
    for extra in [console.checkout, console.root] {
        if extra != cwd && (extra != console.root || console.root != console.checkout) {
            args.extend(["--add-dir".into(), extra.into()]);
        }
    }
    args
}

/// The command line for reading capabilities. These flags are what keep it inert:
/// a real 2.1.150 ran a `SessionStart` hook and started a user-level MCP server
/// without them, even in an empty folder, and did neither with them. Hooks and
/// servers both live in the user's own config, so a temp folder is not enough.
pub fn capability_args(mcp_config: &Path, settings: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-p",
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--mcp-config",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    args.push(mcp_config.into());
    args.push("--settings".into());
    args.push(settings.into());
    args
}

/// Servers from a claude.ai account are not in any config file, so these stay out
/// of reach of the flags above.
pub(super) const CAPABILITY_ENV: &[(&str, &str)] = &[
    ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
    ("CLAUDE_CODE_AUTO_CONNECT_IDE", "0"),
];

/// The variable that makes the CLI provide the modern task tools (`TaskCreate`,
/// `TaskUpdate`, `TaskGet`, `TaskList`) on every model. Anthropic documents it as off
/// unless set, and as leaving `CLAUDE_CODE_ENABLE_TASKS` to choose between those tools
/// and `TodoWrite`; the driver projects both into the plan activity.
const TASK_TOOLS_VAR: &str = "CLAUDE_CODE_ENABLE_TODO_TOOLS";

/// What a run adds to the CLI's environment. Nothing unless a person turned the task
/// tools on for the service (`ORBYN_CLAUDE_TASK_TOOLS=1`, read once at start), the run is
/// not confined (no confined run has been observed working with them) and the person
/// has not set the variable themselves: their own value, `0` included, is inherited
/// untouched. Orbyn never reads this from repository files, worker output or requests.
pub(crate) fn run_env(
    opted_in: bool,
    confined: bool,
    inherited: Option<&std::ffi::OsStr>,
) -> Vec<(&'static str, &'static str)> {
    if opted_in && !confined && inherited.is_none() {
        vec![(TASK_TOOLS_VAR, "1")]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod parity_tests {
    use super::*;

    #[test]
    fn normalize_effort_maps_ultracode_and_omits_ultrathink() {
        assert_eq!(normalize_effort("ultracode"), Some("xhigh"));
        assert_eq!(normalize_effort("ultrathink"), None);
        assert_eq!(normalize_effort("high"), Some("high"));
        assert_eq!(normalize_effort("max"), Some("max"));
    }

    #[test]
    fn apply_effort_prompt_injects_ultrathink_prefix_and_preserves_slash_commands() {
        assert_eq!(
            apply_effort_prompt("Investigate this failure", Some("ultrathink")),
            "Ultrathink:\nInvestigate this failure"
        );
        assert_eq!(
            apply_effort_prompt("/home/theo/app.ts crashed on load", Some("ultrathink")),
            "Ultrathink:\n/home/theo/app.ts crashed on load"
        );
        assert_eq!(
            apply_effort_prompt("/compact keep recent errors", Some("ultrathink")),
            "/compact keep recent errors"
        );
        assert_eq!(
            apply_effort_prompt(" /review src/model.ts ", Some("ultrathink")),
            " /review src/model.ts "
        );
        assert_eq!(
            apply_effort_prompt("Ultrathink:\nalready set", Some("ultrathink")),
            "Ultrathink:\nalready set"
        );
        assert_eq!(
            apply_effort_prompt("Please ultrathink about this", Some("ultrathink")),
            "Please ultrathink about this"
        );
        assert_eq!(
            apply_effort_prompt("Investigate this failure", Some("high")),
            "Investigate this failure"
        );
        assert_eq!(apply_effort_prompt("   ", Some("ultrathink")), "   ");
    }

    #[test]
    fn permission_mode_arg_respects_auto_and_disable_setting() {
        let dir = crate::testing::TempDir::new();
        let cwd = dir.path().join("project");
        let cfg = dir.path().join("cfg");
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::create_dir_all(&cfg).unwrap();

        assert_eq!(
            permission_mode_arg(PermissionMode::Supervised, &cwd, Some(&cfg)),
            "default"
        );
        assert_eq!(
            permission_mode_arg(PermissionMode::Auto, &cwd, Some(&cfg)),
            "auto"
        );
        std::fs::write(
            cfg.join("settings.json"),
            r#"{"disableAutoMode":"disable"}"#,
        )
        .unwrap();
        assert_eq!(
            permission_mode_arg(PermissionMode::Auto, &cwd, Some(&cfg)),
            "default"
        );
        std::fs::remove_file(cfg.join("settings.json")).unwrap();
        std::fs::write(
            cwd.join(".claude/settings.json"),
            r#"{"disableAutoMode":"disable"}"#,
        )
        .unwrap();
        assert_eq!(
            permission_mode_arg(PermissionMode::Auto, &cwd, Some(&cfg)),
            "default"
        );
    }
}
