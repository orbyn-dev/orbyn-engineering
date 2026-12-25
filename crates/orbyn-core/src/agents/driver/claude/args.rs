use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use orbyn_contracts::PermissionMode;
use serde_json::Value;

use super::parity::auto_mode::is_auto_mode_disabled;
use super::settings::{base_settings, library_agents, run_settings_path};
use crate::agents::console::ConsoleSpec;
use crate::agents::driver::{CLAUDE_APPROVE_TOOL, RunSpec};

/// Windows caps a process command line at 32,767 UTF-16 code units, including the terminator.
pub(crate) const WINDOWS_COMMAND_LINE_LIMIT: usize = 32_767;
/// The private per-run file a Windows run passes its context through.
pub(crate) const CONTEXT_FILE: &str = "append-system-prompt.txt";

/// The context file for a Windows run with context; elsewhere or when blank, inline.
pub(crate) fn context_file_path(spec: &RunSpec) -> Option<PathBuf> {
    (cfg!(windows) && !spec.context.trim().is_empty()).then(|| spec.run_dir.join(CONTEXT_FILE))
}

/// Writes a Windows run's context file; a failed write removes any partial file.
pub(crate) fn write_context_file(spec: &RunSpec, file: Option<&Path>) -> crate::error::Result<()> {
    let Some(path) = file else {
        return Ok(());
    };
    if let Err(error) = crate::util::write_private(path, spec.context.as_bytes()) {
        let _ = std::fs::remove_file(path);
        return Err(crate::error::CoreError::EngineUnavailable(format!(
            "Could not write Claude Code's context file: {error}"
        )));
    }
    Ok(())
}

/// Removes a run's context file when launching fails after it was written.
pub(crate) fn remove_context_file(file: Option<&Path>) {
    if let Some(path) = file {
        let _ = std::fs::remove_file(path);
    }
}

/// Prompt-only modifiers change how a prompt reads; they are not native effort
/// settings and are never injected by Orbyn. `ultrathink` is documented as prompt
/// text a person includes in the prompt ("include `ultrathink` anywhere in your
/// prompt to request deeper reasoning for that turn without changing session effort").
pub(crate) fn is_prompt_modifier(effort: &str) -> bool {
    matches!(effort, "ultrathink")
}

/// Native Claude Code `--effort` / SDK `effort` values pass through unchanged.
/// `ultracode` is a native effort value in Claude Code 2.1.284+ (xhigh plus the
/// ultracode toggle); Orbyn never downgrades it to `xhigh`. Prompt-only modifiers
/// are not native effort settings and are refused by `check_effort` before a run.
pub(crate) fn normalize_effort(effort: &str) -> Option<&str> {
    let trimmed = effort.trim();
    (!trimmed.is_empty() && !is_prompt_modifier(trimmed)).then_some(trimmed)
}

/// Refuses a legacy saved prompt modifier used as an effort setting: it is not
/// silently remapped to a native level and not silently turned into prompt text.
pub(crate) fn check_effort(effort: Option<&str>) -> crate::error::Result<()> {
    match effort.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) if is_prompt_modifier(value) => {
            Err(crate::error::CoreError::UnsupportedOption(
                "Ultrathink is prompt text, not an effort setting. Type it in the prompt or choose a native effort level."
                    .to_owned(),
            ))
        }
        _ => Ok(()),
    }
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
    run_args_with_resume_at(spec, mcp_config, config_dir, None)
}

/// The command line for one run, with an optional one-shot `--resume-session-at`
/// rewind point applied only when the run resumes a session.
pub(crate) fn run_args_with_resume_at(
    spec: &RunSpec,
    mcp_config: &Path,
    config_dir: Option<&Path>,
    resume_at: Option<&str>,
) -> Vec<OsString> {
    let context_file = context_file_path(spec);
    run_args_with_context_file(
        spec,
        mcp_config,
        config_dir,
        resume_at,
        context_file.as_deref(),
    )
}

/// The command line with context inline, or in `context_file` so Windows keeps
/// the process command line under its limit.
pub(crate) fn run_args_with_context_file(
    spec: &RunSpec,
    mcp_config: &Path,
    config_dir: Option<&Path>,
    resume_at: Option<&str>,
    context_file: Option<&Path>,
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
    // Claude records the first request's system prompt and reuses it on later requests
    // and resumes by default; keep the per-turn appended context fresh instead.
    args.push("--system-prompt-snapshot".into());
    args.push("off".into());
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
    // Context goes on Claude's own system-prompt channel, so every slash command
    // (`/goal`, `/compact`) still reaches the CLI bare on stdin.
    push_context_args(&mut args, &spec.context, context_file);
    if let Some(session) = &spec.resume {
        args.push("--resume".into());
        args.push(session.into());
        if let Some(at) = resume_at.filter(|at| crate::agents::claude_history::valid_uuid(at)) {
            args.push("--resume-session-at".into());
            args.push(at.into());
        }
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

fn push_context_args(args: &mut Vec<OsString>, context: &str, context_file: Option<&Path>) {
    if context.trim().is_empty() {
        return;
    }
    match context_file {
        Some(path) => {
            args.push("--append-system-prompt-file".into());
            args.push(path.into());
        }
        None => {
            args.push("--append-system-prompt".into());
            args.push(context.into());
        }
    }
}

/// UTF-16 code units a single argument occupies under `std::process::Command`'s
/// Windows quoting rules.
fn windows_arg_units(arg: &OsStr) -> usize {
    let text = arg.to_string_lossy();
    let quote = text.is_empty() || text.bytes().any(|byte| byte == b' ' || byte == b'\t');
    let mut units = text.encode_utf16().count() + usize::from(quote) * 2;
    let mut backslashes = 0;
    for ch in text.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                units += backslashes + 1;
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
    }
    if quote {
        units += backslashes;
    }
    units
}

/// The full Windows command line size, with the quoted program and terminating NUL.
pub(crate) fn windows_command_line_units(
    program: &OsStr,
    prefix: &[OsString],
    args: &[OsString],
) -> usize {
    let mut total = 2 + program.to_string_lossy().encode_utf16().count() + 1;
    for arg in prefix.iter().chain(args) {
        total += 1 + windows_arg_units(arg);
    }
    total
}

/// Refuses a command line Windows would fail to create (OS error 206) with an
/// actionable message naming the largest argument's flag and no content.
pub(crate) fn check_windows_command_line(
    program: &OsStr,
    prefix: &[OsString],
    args: &[OsString],
) -> crate::error::Result<()> {
    let total = windows_command_line_units(program, prefix, args);
    if total <= WINDOWS_COMMAND_LINE_LIMIT {
        return Ok(());
    }
    let mut offending: Option<String> = None;
    let mut longest = 0;
    for pair in args.windows(2) {
        let flag = pair[0].to_string_lossy();
        if !flag.starts_with("--") {
            continue;
        }
        let length = pair[1].to_string_lossy().encode_utf16().count();
        if length > longest {
            longest = length;
            offending = Some(flag.into_owned());
        }
    }
    let (what, hint) = match offending.as_deref() {
        Some("--agents") => (
            "agent definitions (--agents)",
            "Shorten the agent files in the library's .claude/agents folder and try again.",
        ),
        Some(flag) => (
            flag,
            "Shorten this run's paths or the library's .claude/agents definitions and try again.",
        ),
        None => (
            "launch arguments",
            "Shorten this run's paths or the library's .claude/agents definitions and try again.",
        ),
    };
    Err(crate::error::CoreError::EngineUnavailable(format!(
        "Claude Code's {what} are too long for the Windows command line ({total} characters; the limit is 32,767). {hint}"
    )))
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
    fn normalize_effort_keeps_native_values_and_separates_prompt_modifiers() {
        // ultracode is a native Claude Code effort value: never silently downgraded to xhigh.
        assert_eq!(normalize_effort("ultracode"), Some("ultracode"));
        assert_eq!(normalize_effort("high"), Some("high"));
        assert_eq!(normalize_effort("max"), Some("max"));
        // ultrathink is prompt text, not a native effort setting.
        assert_eq!(normalize_effort("ultrathink"), None);
        assert_eq!(normalize_effort("  ultrathink  "), None);
        assert_eq!(normalize_effort(""), None);
        assert_eq!(normalize_effort("   "), None);
        assert_eq!(normalize_effort(" high "), Some("high"));
        assert!(is_prompt_modifier("ultrathink"));
        assert!(!is_prompt_modifier("ultracode"));
    }

    #[test]
    fn check_effort_refuses_legacy_prompt_modifier_without_remapping() {
        check_effort(Some("ultracode")).unwrap();
        check_effort(Some("high")).unwrap();
        check_effort(None).unwrap();
        let refused = check_effort(Some("ultrathink")).unwrap_err();
        assert_eq!(refused.code(), "unsupported_option");
        assert!(refused.to_string().contains("prompt text"), "{refused}");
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

    #[test]
    fn windows_command_line_limit_is_checked_without_exposing_content() {
        let program = OsStr::new("claude.exe");
        let base = windows_command_line_units(program, &[], &[]);
        assert_eq!(base, 13);
        let fits = OsString::from("a".repeat(WINDOWS_COMMAND_LINE_LIMIT - base - 1));
        assert_eq!(
            windows_command_line_units(program, &[], std::slice::from_ref(&fits)),
            WINDOWS_COMMAND_LINE_LIMIT
        );
        assert!(check_windows_command_line(program, &[], &[fits]).is_ok());
        let over = OsString::from("a".repeat(WINDOWS_COMMAND_LINE_LIMIT - base));
        let error = check_windows_command_line(program, &[], &[over]).unwrap_err();
        assert!(error.to_string().contains("32,767"), "{error}");
        assert_eq!(windows_arg_units(OsStr::new("a b")), 5);
        assert_eq!(windows_arg_units(OsStr::new("a \"b\"")), 9);

        let marker = "AGENT-SECRET-MARKER";
        let agents = OsString::from(format!("{marker}{}", "x".repeat(35_000)));
        let error = check_windows_command_line(program, &[], &[OsString::from("--agents"), agents])
            .unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("--agents") && message.contains(".claude/agents"),
            "{message}"
        );
        assert!(!message.contains(marker), "content leaked: {message}");
    }

    #[test]
    fn context_file_argument_never_puts_context_in_the_command_line() {
        let context = "Unicode \"quoted\" \\ slash \u{1f600}";
        let path = Path::new("/run/append-system-prompt.txt");
        let mut file_args = Vec::new();
        push_context_args(&mut file_args, context, Some(path));
        assert_eq!(
            file_args,
            [
                OsString::from("--append-system-prompt-file"),
                OsString::from(path),
            ]
        );
        assert!(
            file_args
                .iter()
                .all(|arg| !arg.to_string_lossy().contains("Unicode"))
        );
        let mut inline = Vec::new();
        push_context_args(&mut inline, context, None);
        assert_eq!(inline[1], OsString::from(context));
        let mut blank = Vec::new();
        push_context_args(&mut blank, "  ", Some(path));
        assert!(blank.is_empty());
    }
}
