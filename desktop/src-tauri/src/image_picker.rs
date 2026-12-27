//! The native dialog for a project image outside the project. The shell only shows
//! it and hands the chosen path back; the service decides what the file may become
//! and copies it into its own data directory.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, FilePath};

/// The extensions the service accepts for a project image.
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "ico", "icns", "svg", "heic", "heif",
    "tif", "tiff",
];

/// Converts a dialog answer into an optional path, preserving `None` for cancel
/// and returning `Err` when a chosen handle cannot be converted to a path.
fn resolve_chosen_path(chosen: Option<FilePath>) -> Result<Option<PathBuf>, &'static str> {
    chosen
        .map(|file| file.into_path().map_err(|_| "unavailable"))
        .transpose()
}

/// The answer line for one request: the path, or `null` when the dialog was cancelled.
pub fn chosen_line(request_id: &str, path: Option<&Path>) -> Value {
    json!({
        "type": "project_image_chosen",
        "request_id": request_id,
        "path": path.map(|path| path.to_string_lossy().into_owned()),
    })
}

/// Opens the dialog without blocking the event loop; the answer goes to the service.
pub fn choose(app: &AppHandle, request_id: String) {
    let reply = app.clone();
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Choose a project icon")
        .add_filter("Images", IMAGE_EXTENSIONS);
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_file(move |file| {
        let path = match resolve_chosen_path(file) {
            Ok(path) => path,
            Err(error) => {
                tracing::warn!(
                    target: "image_picker",
                    error,
                    "chosen project image could not be converted to a filesystem path"
                );
                None
            }
        };
        crate::tell_core(&reply, chosen_line(&request_id, path.as_deref()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_chosen_path_distinguishes_cancel_from_conversion_error() {
        assert_eq!(resolve_chosen_path(None), Ok(None));
        let path = std::env::temp_dir().join("icon.png");
        assert_eq!(
            resolve_chosen_path(Some(FilePath::Path(path.clone()))),
            Ok(Some(path))
        );
        let non_file_url = tauri::Url::parse("content://provider/icon.png").expect("valid URL");
        assert_eq!(
            resolve_chosen_path(Some(FilePath::Url(non_file_url))),
            Err("unavailable")
        );
    }

    #[test]
    fn the_filter_offers_the_service_image_kinds() {
        for extension in ["png", "svg", "icns", "jpeg", "tiff"] {
            assert!(IMAGE_EXTENSIONS.contains(&extension));
        }
        assert!(!IMAGE_EXTENSIONS.contains(&"exe"));
    }
}
