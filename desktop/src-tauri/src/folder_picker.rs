//! The native folder and workspace file dialogs for path fields. The shell only shows it and hands the chosen path back as
//! text, or `null` on cancel. It reads no contents and grants nothing: the page fills a text field and the
//! repository is added untrusted through the Person route as usual.
//!
//! Only the bundled app's main window may ask (the same check as `crew_presence`). The dialog plugin is used from Rust
//! only: no capability hands its commands to a page, so this command is the only way a page opens these dialogs.

use std::path::Path;
use std::sync::mpsc;

use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

/// The stable strings the page can see.
const FORBIDDEN: &str = "forbidden";
const UNAVAILABLE: &str = "unavailable";

/// The path as text, or `None` when the dialog was cancelled.
fn chosen_text(path: Option<&Path>, workspace: bool) -> Result<Option<String>, &'static str> {
    let Some(path) = path else { return Ok(None) };
    if workspace
        && !path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().ends_with(".code-workspace"))
    {
        return Err(UNAVAILABLE);
    }
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Only an absolute path is useful as the OS dialog's initial-directory hint.
/// No filesystem probe: a removed drive or unavailable share is left to the picker.
fn initial_directory(path: Option<&str>) -> Option<&Path> {
    path.filter(|path| {
        path.len() <= 4096 && !path.chars().any(char::is_control) && Path::new(path).is_absolute()
    })
    .map(Path::new)
}

/// Opens the folder or single workspace file dialog and returns the chosen path, or `None` on cancel.
#[tauri::command]
pub async fn pick_folder(
    app: AppHandle,
    window: WebviewWindow,
    initial_path: Option<String>,
    workspace_file: Option<bool>,
) -> Result<Option<String>, &'static str> {
    crate::presence::require_caller(&window).map_err(|_| FORBIDDEN)?;
    // The dialog opens through its callback form, so no thread waits inside the event loop; the single answer comes
    // back over a one-shot channel and the wait is off the async runtime's own threads.
    let (answer, reply) = mpsc::sync_channel(1);
    let workspace = workspace_file.unwrap_or(false);
    let mut dialog = app.dialog().file();
    if let Some(path) = initial_directory(initial_path.as_deref()) {
        dialog = dialog.set_directory(path);
    }
    let selected = move |item: Option<tauri_plugin_dialog::FilePath>| {
        let _ = answer.send(item.and_then(|item| item.into_path().ok()));
    };
    if workspace {
        dialog
            .set_title("Choose a .code-workspace file")
            .add_filter("VS Code workspace", &["code-workspace"])
            .pick_file(selected);
    } else {
        dialog.set_title("Choose a folder").pick_folder(selected);
    }
    let path = tauri::async_runtime::spawn_blocking(move || reply.recv())
        .await
        .map_err(|_| UNAVAILABLE)?
        .map_err(|_| UNAVAILABLE)?;
    chosen_text(path.as_deref(), workspace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_workspace_mode_checks_the_chosen_suffix_and_both_allow_cancel() {
        let file = Path::new("demo.code-workspace");
        assert_eq!(
            chosen_text(Some(file), true).unwrap().as_deref(),
            Some("demo.code-workspace")
        );
        for name in [
            "folder",
            "demo.code-workspace.txt",
            "demo.code-workspace/other",
        ] {
            assert_eq!(chosen_text(Some(Path::new(name)), true), Err(UNAVAILABLE));
            assert_eq!(
                chosen_text(Some(Path::new(name)), false)
                    .unwrap()
                    .as_deref(),
                Some(name)
            );
        }
        assert_eq!(chosen_text(None, true), Ok(None));
        assert_eq!(chosen_text(None, false), Ok(None));
    }

    #[test]
    fn the_initial_directory_is_an_optional_absolute_hint_without_io() {
        let path = std::env::temp_dir().join("missing-folder-picker-hint");
        assert_eq!(initial_directory(path.to_str()), Some(path.as_path()));
        for path in [
            None,
            Some(""),
            Some("relative/folder"),
            Some("D:"),
            Some("bad\npath"),
        ] {
            assert_eq!(initial_directory(path), None);
        }
        let too_long = format!("/{}", "x".repeat(4096));
        assert_eq!(initial_directory(Some(&too_long)), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_hints_accept_drive_roots_and_complete_unc_shares() {
        for path in [r"D:\", r"D:\work", r"\\server\share"] {
            assert_eq!(initial_directory(Some(path)), Some(Path::new(path)));
        }
        assert_eq!(initial_directory(Some(r"\relative")), None);
    }
}
