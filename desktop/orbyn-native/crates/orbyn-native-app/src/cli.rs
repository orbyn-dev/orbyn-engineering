//! CLI argument parsing and headless `--version` / `--smoke-exit` qualification flags
//! for `orbyn-native-app`.

use orbyn_native_platform::create_platform_shell;
use orbyn_native_theme::{ThemeMode, ThemeTokens};
use serde::Serialize;

use crate::shell::{AppRoute, OrbynShellState};

/// Parsed CLI command for `orbyn-native-app`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliCommand {
    Run,
    Version,
    SmokeExit,
    Help,
}

/// Compact JSON-serializable readiness summary emitted by `--smoke-exit`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SmokeSummary {
    pub version: String,
    pub os: &'static str,
    pub backdrop: &'static str,
    pub titlebar_height_px: f32,
    pub reduce_motion: bool,
    pub theme_mode: &'static str,
    pub routes_count: usize,
    pub modules_wired: Vec<&'static str>,
    pub ok: bool,
}

/// Canonical `--version` output string.
pub fn version_string() -> String {
    format!("orbyn-native-app {}", env!("CARGO_PKG_VERSION"))
}

/// Concise `--help` usage documentation.
pub fn help_text() -> String {
    format!(
        "{}\n\nUSAGE:\n  orbyn-native-app [FLAG]\n\nFLAGS:\n  --version, -V    Print binary version and exit 0\n  --smoke-exit     Initialize theme, platform shell, and app state, emit JSON readiness summary, and exit 0\n  --help, -h       Print this help message and exit 0",
        version_string()
    )
}

/// Parses command-line arguments (excluding `argv[0]`) into a [`CliCommand`].
pub fn parse_cli_args<I, S>(args: I) -> Result<CliCommand, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter();
    let Some(first) = iter.next() else {
        return Ok(CliCommand::Run);
    };

    let cmd = match first.as_ref() {
        "--version" | "-V" => CliCommand::Version,
        "--smoke-exit" => CliCommand::SmokeExit,
        "--help" | "-h" => CliCommand::Help,
        other => {
            return Err(format!("unknown argument: {other}\n\n{}", help_text()));
        }
    };

    if let Some(extra) = iter.next() {
        return Err(format!(
            "unexpected extra argument: {}\n\n{}",
            extra.as_ref(),
            help_text()
        ));
    }

    Ok(cmd)
}

/// Executes deterministic headless readiness checks without creating a window or network socket.
pub fn run_smoke_exit() -> SmokeSummary {
    let tokens = ThemeTokens::for_mode(ThemeMode::Light);
    let platform = create_platform_shell();
    let info = platform.info();
    let metrics = platform.chrome_metrics();
    let reduce_motion = platform.reduce_motion();
    let shell_state = OrbynShellState::demo(tokens.mode, reduce_motion);

    let modules_wired = vec![
        "thread",
        "crew",
        "workbench",
        "prs_issues",
        "usage",
        "skills_memory",
        "settings",
        "onboarding",
        "tray_popover",
        "command_palette",
        "toast_stack",
        "orbynd_daemon",
    ];

    let ok = tokens.mode == ThemeMode::Light
        && metrics.titlebar_height_px > 0.0
        && !shell_state.command_items.is_empty()
        && !shell_state.workbench.file_sources.is_empty()
        && !shell_state.collab_members.is_empty()
        && AppRoute::ALL.len() == 9;

    SmokeSummary {
        version: version_string(),
        os: info.os_name,
        backdrop: metrics.backdrop.label(),
        titlebar_height_px: metrics.titlebar_height_px,
        reduce_motion,
        theme_mode: tokens.mode.id(),
        routes_count: AppRoute::ALL.len(),
        modules_wired,
        ok,
    }
}
