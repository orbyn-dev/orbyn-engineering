//! The native folder and local file dialogs for path fields. The shell only shows them and hands
//! the chosen path back as text, or `null` on cancel. It reads nothing and grants nothing: the
//! page fills a text field or sends the path to the local service route as usual.
//!
//! Only the bundled app's main window may ask (the same check as `crew_presence`). The dialog plugin is used from Rust
//! only: no capability hands its commands to a page, so these commands are the only way a page opens a picker dialog.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, FilePath};

/// The stable strings the page can see.
const FORBIDDEN: &str = "forbidden";
const UNAVAILABLE: &str = "unavailable";

/// The path as text, or `None` when the dialog was cancelled.
fn chosen_text(path: Option<&Path>) -> Option<String> {
    path.map(|path| path.to_string_lossy().into_owned())
}

/// Converts a dialog answer into an optional path, preserving `None` for cancel
/// and returning `Err(UNAVAILABLE)` when a chosen handle cannot be converted to a path.
fn resolve_chosen_path(chosen: Option<FilePath>) -> Result<Option<PathBuf>, &'static str> {
    chosen
        .map(|file| file.into_path().map_err(|_| UNAVAILABLE))
        .transpose()
}

/// Collapses channel and path-conversion outcomes into the IPC return contract:
/// `Ok(Some(path))` on selection, `Ok(None)` on cancel, `Err(UNAVAILABLE)` on failure.
fn finish_pick_reply(
    received: Result<Result<Option<PathBuf>, &'static str>, mpsc::RecvError>,
) -> Result<Option<String>, &'static str> {
    let chosen = received.map_err(|_| UNAVAILABLE)??;
    Ok(chosen_text(chosen.as_deref()))
}

/// Only an absolute path is useful as the OS dialog's initial-directory hint.
/// No filesystem probe: a removed drive or unavailable share is left to the picker.
fn initial_directory(path: Option<&str>) -> Option<&Path> {
    path.filter(|path| {
        path.len() <= 4096 && !path.chars().any(char::is_control) && Path::new(path).is_absolute()
    })
    .map(Path::new)
}

/// Opens the folder dialog and returns the chosen path, or `None` on cancel.
#[tauri::command]
pub async fn pick_folder(
    app: AppHandle,
    window: WebviewWindow,
    initial_path: Option<String>,
) -> Result<Option<String>, &'static str> {
    crate::presence::require_caller(&window).map_err(|_| FORBIDDEN)?;
    // The dialog opens through its callback form, so no thread waits inside the event loop; the single answer comes
    // back over a one-shot channel and the wait is off the async runtime's own threads.
    let (answer, reply) = mpsc::sync_channel(1);
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Choose a folder")
        .set_parent(&window);
    if let Some(path) = initial_directory(initial_path.as_deref()) {
        dialog = dialog.set_directory(path);
    }
    dialog.pick_folder(move |folder| {
        let _ = answer.send(resolve_chosen_path(folder));
    });
    let received = tauri::async_runtime::spawn_blocking(move || reply.recv())
        .await
        .map_err(|_| UNAVAILABLE)?;
    finish_pick_reply(received)
}

/// Opens the single-file dialog and returns the chosen path, or `None` on cancel.
#[tauri::command]
pub async fn pick_local_file(
    app: AppHandle,
    window: WebviewWindow,
    initial_path: Option<String>,
) -> Result<Option<String>, String> {
    crate::presence::require_caller(&window).map_err(|_| FORBIDDEN.to_owned())?;
    let (answer, reply) = mpsc::sync_channel(1);
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Choose a file")
        .set_parent(&window);
    if let Some(path) = initial_directory(initial_path.as_deref()) {
        dialog = dialog.set_directory(path);
    }
    dialog.pick_file(move |file| {
        let _ = answer.send(resolve_chosen_path(file));
    });
    let received = tauri::async_runtime::spawn_blocking(move || reply.recv())
        .await
        .map_err(|_| UNAVAILABLE.to_owned())?;
    finish_pick_reply(received).map_err(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_chosen_path_distinguishes_cancel_from_conversion_error() {
        assert_eq!(resolve_chosen_path(None), Ok(None));
        let path = std::env::temp_dir().join("chosen-folder");
        assert_eq!(
            resolve_chosen_path(Some(FilePath::Path(path.clone()))),
            Ok(Some(path))
        );
        let non_file_url = tauri::Url::parse("content://provider/folder").expect("valid URL");
        assert_eq!(
            resolve_chosen_path(Some(FilePath::Url(non_file_url))),
            Err(UNAVAILABLE)
        );
    }

    #[test]
    fn finish_pick_reply_preserves_selection_cancel_and_failures() {
        let path = std::env::temp_dir().join("artifact.bin");
        assert_eq!(
            finish_pick_reply(Ok(Ok(Some(path.clone())))),
            Ok(Some(path.to_string_lossy().into_owned()))
        );
        assert_eq!(finish_pick_reply(Ok(Ok(None))), Ok(None));
        assert_eq!(finish_pick_reply(Ok(Err(UNAVAILABLE))), Err(UNAVAILABLE));
        let (tx, rx) = mpsc::sync_channel::<Result<Option<PathBuf>, &'static str>>(1);
        drop(tx);
        assert_eq!(finish_pick_reply(rx.recv()), Err(UNAVAILABLE));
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
