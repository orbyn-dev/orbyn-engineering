use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use orbyn_contracts::EditorInfo;
use tokio::io::AsyncReadExt;

use crate::error::{CoreError, Result};
use crate::host::process::{ResolvedCommand, resolve};

#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchStyle {
    /// `editor file:line:col`.
    Path,
    /// `editor --goto file:line:col`.
    Goto,
    /// `editor --line N --column C file`.
    LineColumn,
}

pub(super) struct Editor {
    pub(super) id: &'static str,
    name: &'static str,
    /// Tried in order; the first on PATH wins.
    commands: &'static [&'static str],
    args: &'static [&'static str],
    style: LaunchStyle,
    /// macOS `.app` bundle names under `/Applications` or `~/Applications` when no CLI shim is on `PATH`.
    macos_apps: &'static [&'static str],
}

const fn editor(
    id: &'static str,
    name: &'static str,
    commands: &'static [&'static str],
    style: LaunchStyle,
) -> Editor {
    Editor {
        id,
        name,
        commands,
        args: &[],
        style,
        macos_apps: &[],
    }
}

pub(crate) const FILE_MANAGER: &str = "file_manager";

/// Only these can be launched, so a request cannot name an arbitrary program.
pub(super) const EDITORS: &[Editor] = &[
    Editor {
        args: &["--classic"],
        macos_apps: &["Cursor.app"],
        ..editor("cursor", "Cursor", &["cursor"], LaunchStyle::Goto)
    },
    Editor {
        macos_apps: &["Trae.app"],
        ..editor("trae", "Trae", &["trae"], LaunchStyle::Goto)
    },
    Editor {
        args: &["ide"],
        macos_apps: &["Kiro.app"],
        ..editor("kiro", "Kiro", &["kiro"], LaunchStyle::Goto)
    },
    Editor {
        macos_apps: &["Visual Studio Code.app"],
        ..editor("vscode", "VS Code", &["code"], LaunchStyle::Goto)
    },
    Editor {
        macos_apps: &["Visual Studio Code - Insiders.app"],
        ..editor(
            "vscode-insiders",
            "VS Code Insiders",
            &["code-insiders"],
            LaunchStyle::Goto,
        )
    },
    Editor {
        macos_apps: &["VSCodium.app"],
        ..editor("vscodium", "VSCodium", &["codium"], LaunchStyle::Goto)
    },
    Editor {
        macos_apps: &["Windsurf.app"],
        ..editor("windsurf", "Windsurf", &["windsurf"], LaunchStyle::Goto)
    },
    Editor {
        macos_apps: &["Zed.app"],
        ..editor("zed", "Zed", &["zed", "zeditor"], LaunchStyle::Path)
    },
    editor(
        "antigravity",
        "Antigravity",
        &["antigravity-ide", "agy-ide"],
        LaunchStyle::Goto,
    ),
    Editor {
        macos_apps: &["Sublime Text.app"],
        ..editor("sublime", "Sublime Text", &["subl"], LaunchStyle::Path)
    },
    editor("idea", "IntelliJ IDEA", &["idea"], LaunchStyle::LineColumn),
    editor("pycharm", "PyCharm", &["pycharm"], LaunchStyle::LineColumn),
    editor(
        "webstorm",
        "WebStorm",
        &["webstorm"],
        LaunchStyle::LineColumn,
    ),
    editor("goland", "GoLand", &["goland"], LaunchStyle::LineColumn),
    editor(
        "rustrover",
        "RustRover",
        &["rustrover"],
        LaunchStyle::LineColumn,
    ),
    editor("clion", "CLion", &["clion"], LaunchStyle::LineColumn),
    editor("rider", "Rider", &["rider"], LaunchStyle::LineColumn),
    editor(
        "rubymine",
        "RubyMine",
        &["rubymine"],
        LaunchStyle::LineColumn,
    ),
    editor(
        "phpstorm",
        "PhpStorm",
        &["phpstorm"],
        LaunchStyle::LineColumn,
    ),
    editor(
        "datagrip",
        "DataGrip",
        &["datagrip"],
        LaunchStyle::LineColumn,
    ),
];

fn style_name(style: LaunchStyle) -> &'static str {
    match style {
        LaunchStyle::Path => "path",
        LaunchStyle::Goto => "goto",
        LaunchStyle::LineColumn => "line_column",
    }
}

pub(super) fn program_of(editor: &Editor) -> Option<ResolvedCommand> {
    editor.commands.iter().find_map(|name| resolve(name))
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn find_macos_app_in(dirs: &[PathBuf], apps: &[&str]) -> Option<PathBuf> {
    for app in apps {
        for dir in dirs {
            let candidate = dir.join(app);
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn macos_app_of(editor: &Editor) -> Option<PathBuf> {
    if editor.macos_apps.is_empty() {
        return None;
    }
    let mut dirs = vec![PathBuf::from("/Applications")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Applications"));
    }
    find_macos_app_in(&dirs, editor.macos_apps)
}

#[cfg(not(target_os = "macos"))]
fn macos_app_of(editor: &Editor) -> Option<PathBuf> {
    let _ = editor.macos_apps;
    None
}

/// The system file manager's name for this platform.
fn file_manager_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "Finder"
    } else if cfg!(windows) {
        "File Explorer"
    } else {
        "Files"
    }
}

pub fn installed_editors() -> Vec<EditorInfo> {
    EDITORS
        .iter()
        .filter(|editor| program_of(editor).is_some() || macos_app_of(editor).is_some())
        .map(|editor| EditorInfo {
            id: editor.id.to_owned(),
            name: editor.name.to_owned(),
            launch_style: style_name(editor.style).to_owned(),
            file_manager: false,
        })
        .chain(std::iter::once(EditorInfo {
            id: FILE_MANAGER.to_owned(),
            name: file_manager_name().to_owned(),
            launch_style: String::new(),
            file_manager: true,
        }))
        .collect()
}

/// The arguments that open `file` at a position, in this editor's own form.
pub(super) fn launch_args(
    editor: &Editor,
    file: &Path,
    line: Option<u32>,
    column: Option<u32>,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = editor.args.iter().map(OsString::from).collect();
    let target = |suffix: String| {
        let mut full = file.as_os_str().to_owned();
        full.push(suffix);
        full
    };
    let position = match (line, column) {
        (Some(line), Some(column)) => format!(":{line}:{column}"),
        (Some(line), None) => format!(":{line}"),
        _ => String::new(),
    };
    match (editor.style, line) {
        (_, None) => args.push(file.into()),
        (LaunchStyle::Path, Some(_)) => args.push(target(position)),
        (LaunchStyle::Goto, Some(_)) => {
            args.push("--goto".into());
            args.push(target(position));
        }
        (LaunchStyle::LineColumn, Some(line)) => {
            args.push("--line".into());
            args.push(line.to_string().into());
            if let Some(column) = column {
                args.push("--column".into());
                args.push(column.to_string().into());
            }
            args.push(file.into());
        }
    }
    args
}

/// Shows a file in the system file manager.
pub(super) fn reveal_command(file: &Path) -> (&'static str, Vec<OsString>) {
    if cfg!(target_os = "macos") {
        ("open", vec!["-R".into(), "--".into(), file.into()])
    } else if cfg!(windows) {
        let mut select = OsString::from("/select,");
        select.push(file);
        ("explorer", vec![select])
    } else {
        let folder = if file.is_dir() {
            file
        } else {
            file.parent().unwrap_or(file)
        };
        ("xdg-open", vec![folder.into()])
    }
}

/// Resolves an editor or system file manager launch command and argument list for `file`.
pub(crate) fn resolve_editor_launch(
    editor_id: &str,
    file: &Path,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<(ResolvedCommand, Vec<OsString>)> {
    if editor_id == FILE_MANAGER {
        let (program, args) = reveal_command(file);
        let command = resolve(program)
            .ok_or_else(|| CoreError::Invalid("No file manager was found.".into()))?;
        return Ok((command, args));
    }
    let editor = EDITORS
        .iter()
        .find(|editor| editor.id == editor_id)
        .ok_or_else(|| CoreError::Invalid("Choose a known editor.".into()))?;
    if let Some(command) = program_of(editor) {
        let args = launch_args(editor, file, line, column);
        return Ok((command, args));
    }
    if let Some(app_path) = macos_app_of(editor) {
        let open = resolve("open")
            .ok_or_else(|| CoreError::Invalid("That editor is not installed.".into()))?;
        return Ok((
            open,
            vec![
                "-a".into(),
                app_path.into_os_string(),
                "--".into(),
                file.as_os_str().to_owned(),
            ],
        ));
    }
    Err(CoreError::Invalid("That editor is not installed.".into()))
}

const MAX_STDERR_CAPTURE: u64 = 8 * 1024;

async fn drain_stderr(mut err: tokio::process::ChildStderr) -> Vec<u8> {
    let mut captured = Vec::new();
    let _ = (&mut err)
        .take(MAX_STDERR_CAPTURE)
        .read_to_end(&mut captured)
        .await;
    let _ = tokio::io::copy(&mut err, &mut tokio::io::sink()).await;
    captured
}

/// Spawns an external editor or file manager without blocking on GUI lifetimes while
/// catching immediate spawn or launch failures cleanly.
pub(crate) async fn spawn_external(
    command: &ResolvedCommand,
    args: &[OsString],
    cwd: &Path,
) -> Result<()> {
    let mut process = tokio::process::Command::new(&command.program);
    process
        .args(&command.prefix)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    crate::host::child_env::for_tool(process.as_std_mut());
    let mut child = process.spawn().map_err(|error| {
        CoreError::Internal(format!("Could not launch external application: {error}"))
    })?;
    // Drain stderr immediately in a background task so a verbose launcher never blocks on a full
    // pipe during the grace window, and descendant GUI processes never stall on stderr.
    let stderr_task = child
        .stderr
        .take()
        .map(|err| tokio::spawn(drain_stderr(err)));
    match tokio::time::timeout(Duration::from_millis(150), child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => {
            let detail = if let Some(task) = stderr_task {
                match tokio::time::timeout(Duration::from_millis(50), task).await {
                    Ok(Ok(bytes)) => bytes,
                    _ => Vec::new(),
                }
            } else {
                Vec::new()
            };
            let msg = String::from_utf8_lossy(&detail).trim().to_owned();
            let reason = if msg.is_empty() {
                format!("External application exited with {status}.")
            } else {
                format!("External application failed: {msg}")
            };
            Err(CoreError::Internal(reason))
        }
        Ok(Err(error)) => Err(CoreError::Internal(format!(
            "Could not check external application status: {error}"
        ))),
        Err(_) => {
            // Reap the launcher process concurrently with draining stderr so wrapper CLIs
            // (`code`, `cursor`, `subl`, `xdg-open`) never sit as `<defunct>` zombies while a
            // descendant GUI process keeps stderr open.
            tokio::spawn(async move {
                let wait = async move {
                    match child.wait().await {
                        Ok(status) if !status.success() => {
                            tracing::warn!(%status, "external application exited with error");
                        }
                        Err(error) => {
                            tracing::warn!(%error, "waiting on external application failed");
                        }
                        Ok(_) => {}
                    }
                };
                let drain = async move {
                    if let Some(task) = stderr_task {
                        let _ = task.await;
                    }
                };
                tokio::join!(wait, drain);
            });
            Ok(())
        }
    }
}
