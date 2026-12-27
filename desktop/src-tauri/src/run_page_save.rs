//! Saving a Crew run page as a file and showing it in the file manager (docs/crew-run-page.md). The page builds the
//! HTML text; the shell only shows the system save dialog, writes the text where the person chose and answers with
//! that path, or `null` when they cancelled. Nothing is pre-filled except a plain suggested file name.
//!
//! Only the bundled app's main window may ask (the same check as `crew_presence`). The dialog and opener plugins are
//! used from Rust only: no capability hands their commands to a page, so these two commands are the only way a page
//! reaches a save dialog or the file manager. `reveal_saved_run_page` accepts only a path this process returned from
//! `save_run_page` (the last 16), never one a page names.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, mpsc};

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, FilePath};

/// The most text one run page may hold: 8 MiB.
pub const MAX_CONTENTS: usize = 8 * 1024 * 1024;
/// How many saved paths can still be revealed.
const KEPT_PATHS: usize = 16;
/// The longest suggested file name stem, in characters.
const MAX_STEM: usize = 100;
/// The longest reason text sent to the page, in characters.
const MAX_REASON: usize = 200;

/// The stable codes the page can see.
const FORBIDDEN: &str = "forbidden";
const UNAVAILABLE: &str = "unavailable";
const TOO_LARGE: &str = "too_large";
const WRITE_FAILED: &str = "write_failed";
const UNKNOWN_PATH: &str = "unknown_path";
const MISSING: &str = "missing";

/// `{ "code": "forbidden" | "unavailable" | "too_large" | "write_failed", "reason": string }`.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct SaveRunPageError {
    code: &'static str,
    reason: String,
}

impl SaveRunPageError {
    fn new(code: &'static str, reason: impl Into<String>) -> Self {
        Self {
            code,
            reason: reason.into(),
        }
    }
}

/// The paths this process has returned from `save_run_page`, oldest first, at most 16.
#[derive(Default)]
pub struct SavedRunPages(Mutex<VecDeque<PathBuf>>);

impl SavedRunPages {
    fn remember(&self, path: &Path) {
        let mut paths = self.0.lock().unwrap_or_else(|e| e.into_inner());
        paths.retain(|known| known != path);
        paths.push_back(path.to_path_buf());
        while paths.len() > KEPT_PATHS {
            paths.pop_front();
        }
    }

    fn knows(&self, path: &Path) -> bool {
        let paths = self.0.lock().unwrap_or_else(|e| e.into_inner());
        paths.iter().any(|known| known == path)
    }
}

/// A plain file name for the dialog: no separators or control characters, no leading dots, a bounded stem and
/// `.html` forced at the end.
fn suggested_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let mut stem = cleaned.trim().to_string();
    while stem.contains("..") {
        stem = stem.replace("..", ".");
    }
    // A typed extension is replaced, not doubled.
    for suffix in [".html", ".htm"] {
        if stem.len() >= suffix.len() && stem.to_ascii_lowercase().ends_with(suffix) {
            stem.truncate(stem.len() - suffix.len());
            break;
        }
    }
    // `..`, `.` and hidden-file dots at the start or end make no usable name.
    let stem = stem.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let mut stem: String = stem.chars().take(MAX_STEM).collect();
    stem = stem
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if stem.is_empty() {
        stem = "run-page".to_string();
    }
    let upper = stem.to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || ["COM", "LPT"].iter().any(|prefix| {
            upper.strip_prefix(prefix).is_some_and(|rest| {
                rest.len() == 1 && rest.chars().all(|c| c.is_ascii_digit() && c != '0')
            })
        });
    if reserved {
        stem.push_str("-page");
    }
    format!("{stem}.html")
}

/// The OS error text with the chosen path and its folder taken out, one line, bounded.
fn redacted_reason(error: &std::io::Error, path: &Path) -> String {
    let mut text = error.to_string();
    let mut secrets: Vec<String> = vec![path.to_string_lossy().into_owned()];
    if let Some(parent) = path.parent() {
        secrets.push(parent.to_string_lossy().into_owned());
    }
    if let Some(name) = path.file_name() {
        secrets.push(name.to_string_lossy().into_owned());
    }
    secrets.retain(|secret| secret.len() > 1);
    // Longest first, so a folder inside a path is not left half-replaced.
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    for secret in secrets {
        text = text.replace(&secret, "…");
    }
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    text.trim().chars().take(MAX_REASON).collect()
}

/// Writes `contents` to `path` through a temporary file beside it, then renames it into place, so a failure leaves
/// whatever was at `path` as it was and no partial file behind.
fn write_page(path: &Path, contents: &str) -> std::io::Result<()> {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let mut temporary_name = std::ffi::OsString::from(".orbyn-save-");
    temporary_name.push(std::process::id().to_string());
    temporary_name.push("-");
    temporary_name.push(name);
    let temporary = match folder {
        Some(folder) => folder.join(&temporary_name),
        None => PathBuf::from(&temporary_name),
    };
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// The chosen path with `.html` added when the person typed no extension.
fn with_default_extension(mut path: PathBuf) -> PathBuf {
    if path.extension().is_none() {
        path.set_extension("html");
    }
    path
}

/// Converts a save-dialog answer into an optional path, preserving `None` for cancel
/// and returning `Err(UNAVAILABLE)` when a chosen handle cannot be converted to a path.
fn resolve_chosen_path(chosen: Option<FilePath>) -> Result<Option<PathBuf>, SaveRunPageError> {
    chosen
        .map(|file| {
            file.into_path().map_err(|_| {
                SaveRunPageError::new(
                    UNAVAILABLE,
                    "The chosen location cannot be saved to directly.",
                )
            })
        })
        .transpose()
}

/// Opens the save dialog, writes `contents` where the person chose and returns that path, or `None` on cancel.
#[tauri::command]
pub async fn save_run_page(
    app: AppHandle,
    window: WebviewWindow,
    name: String,
    contents: String,
) -> Result<Option<String>, SaveRunPageError> {
    crate::presence::require_caller(&window).map_err(|_| {
        SaveRunPageError::new(FORBIDDEN, "Only the app window can save a run page.")
    })?;
    if contents.len() > MAX_CONTENTS {
        return Err(SaveRunPageError::new(
            TOO_LARGE,
            "The run page is larger than 8 MiB.",
        ));
    }
    let (answer, reply) = mpsc::sync_channel(1);
    app.dialog()
        .file()
        .set_title("Save run page")
        .set_parent(&window)
        .add_filter("HTML page", &["html"])
        .set_file_name(suggested_file_name(&name))
        .save_file(move |file| {
            let _ = answer.send(resolve_chosen_path(file));
        });
    let unavailable = || SaveRunPageError::new(UNAVAILABLE, "The save dialog could not open.");
    let chosen = tauri::async_runtime::spawn_blocking(move || reply.recv())
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())??;
    let Some(path) = chosen.map(with_default_extension) else {
        return Ok(None);
    };
    let target = path.clone();
    tauri::async_runtime::spawn_blocking(move || write_page(&target, &contents))
        .await
        .map_err(|_| SaveRunPageError::new(WRITE_FAILED, "The file could not be written."))?
        .map_err(|error| SaveRunPageError::new(WRITE_FAILED, redacted_reason(&error, &path)))?;
    app.state::<SavedRunPages>().remember(&path);
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Shows a file this process saved in the file manager. Any other path is refused.
#[tauri::command]
pub async fn reveal_saved_run_page(
    app: AppHandle,
    window: WebviewWindow,
    path: String,
) -> Result<(), &'static str> {
    use tauri_plugin_opener::OpenerExt;
    crate::presence::require_caller(&window).map_err(|_| FORBIDDEN)?;
    let path = PathBuf::from(path);
    if !app.state::<SavedRunPages>().knows(&path) {
        return Err(UNKNOWN_PATH);
    }
    if !path.is_file() {
        return Err(MISSING);
    }
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|_| UNAVAILABLE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn resolve_chosen_path_distinguishes_cancel_from_conversion_error() {
        assert!(matches!(resolve_chosen_path(None), Ok(None)));
        let path = std::env::temp_dir().join("run-page.html");
        assert!(matches!(
            resolve_chosen_path(Some(FilePath::Path(path.clone()))),
            Ok(Some(resolved)) if resolved == path
        ));
        let non_file_url =
            tauri::Url::parse("content://provider/run-page.html").expect("valid URL");
        let err = resolve_chosen_path(Some(FilePath::Url(non_file_url)))
            .expect_err("non-file URL must not look like cancel");
        assert_eq!(err.code, UNAVAILABLE);
    }

    #[test]
    fn the_suggested_name_is_a_plain_file_name_ending_in_html() {
        assert_eq!(
            suggested_file_name("login-redirect-142"),
            "login-redirect-142.html"
        );
        assert_eq!(
            suggested_file_name("login-redirect-142.html"),
            "login-redirect-142.html"
        );
        assert_eq!(suggested_file_name("Page.HTM"), "Page.html");
        assert_eq!(suggested_file_name("a/b\\c:d"), "a-b-c-d.html");
        assert_eq!(
            suggested_file_name("../../etc/passwd"),
            "-.-etc-passwd.html"
        );
        assert!(!suggested_file_name("a..b....c").contains(".."));
    }

    #[test]
    fn dots_control_characters_and_empty_names_fall_back() {
        for name in ["", "   ", "..", ".", "...", "\n\t", ".html"] {
            assert_eq!(suggested_file_name(name), "run-page.html", "{name:?}");
        }
        assert_eq!(suggested_file_name("a\nb\0c"), "a b c.html");
        assert_eq!(suggested_file_name(" .hidden "), "hidden.html");
        assert_eq!(suggested_file_name("name..."), "name.html");
    }

    #[test]
    fn the_suggested_name_is_bounded_and_avoids_reserved_names() {
        let long = suggested_file_name(&"x".repeat(5000));
        assert_eq!(long.chars().count(), MAX_STEM + ".html".len());
        assert!(long.ends_with(".html"));
        assert_eq!(
            suggested_file_name(&"é".repeat(300)).chars().count(),
            MAX_STEM + 5
        );
        assert_eq!(suggested_file_name("con"), "con-page.html");
        assert_eq!(suggested_file_name("COM1"), "COM1-page.html");
        assert_eq!(suggested_file_name("com10"), "com10.html");
    }

    #[test]
    fn a_missing_extension_becomes_html_and_a_chosen_one_stays() {
        assert_eq!(
            with_default_extension(PathBuf::from("/x/page")),
            PathBuf::from("/x/page.html")
        );
        assert_eq!(
            with_default_extension(PathBuf::from("/x/page.txt")),
            PathBuf::from("/x/page.txt")
        );
    }

    #[test]
    fn the_size_cap_is_eight_mebibytes() {
        assert_eq!(MAX_CONTENTS, 8_388_608);
    }

    #[test]
    fn only_saved_paths_are_known_and_the_oldest_is_evicted_past_sixteen() {
        let saved = SavedRunPages::default();
        let first = PathBuf::from("/saved/page-0.html");
        assert!(!saved.knows(&first));
        saved.remember(&first);
        assert!(saved.knows(&first));
        assert!(!saved.knows(Path::new("/saved/other.html")));
        assert!(!saved.knows(Path::new("/saved/page-0.html/..")));
        for n in 1..KEPT_PATHS {
            saved.remember(Path::new(&format!("/saved/page-{n}.html")));
        }
        assert!(saved.knows(&first), "16 paths are all kept");
        saved.remember(Path::new("/saved/page-16.html"));
        assert!(!saved.knows(&first), "the 17th evicts the oldest");
        assert!(saved.knows(Path::new("/saved/page-1.html")));
        assert!(saved.knows(Path::new("/saved/page-16.html")));
        assert_eq!(saved.0.lock().unwrap().len(), KEPT_PATHS);
    }

    #[test]
    fn saving_the_same_path_again_keeps_it_once_and_fresh() {
        let saved = SavedRunPages::default();
        let again = PathBuf::from("/saved/again.html");
        saved.remember(&again);
        for n in 0..KEPT_PATHS - 1 {
            saved.remember(Path::new(&format!("/saved/{n}.html")));
        }
        saved.remember(&again);
        saved.remember(Path::new("/saved/last.html"));
        assert!(saved.knows(&again), "saving again refreshed it");
        assert_eq!(
            saved
                .0
                .lock()
                .unwrap()
                .iter()
                .filter(|p| **p == again)
                .count(),
            1
        );
    }

    #[test]
    fn the_error_serialises_as_code_and_reason() {
        let error = SaveRunPageError::new(WRITE_FAILED, "Permission denied (os error 13)");
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            serde_json::json!({ "code": "write_failed", "reason": "Permission denied (os error 13)" })
        );
        for code in [FORBIDDEN, UNAVAILABLE, TOO_LARGE, WRITE_FAILED] {
            let value = serde_json::to_value(SaveRunPageError::new(code, "x")).unwrap();
            assert_eq!(value.as_object().unwrap().len(), 2);
            assert_eq!(value["code"], code);
        }
    }

    #[test]
    fn a_page_is_written_whole_and_replaces_an_older_file() {
        let dir = TempDir::new("run-page-write");
        let path = dir.path().join("page.html");
        write_page(&path, "<p>é one</p>").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "<p>é one</p>");
        write_page(&path, "<p>two</p>").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "<p>two</p>");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            names,
            [std::ffi::OsString::from("page.html")],
            "no temporary file is left"
        );
    }

    #[test]
    fn a_missing_folder_fails_and_reports_nothing_of_the_path() {
        let dir = TempDir::new("run-page-missing");
        let path = dir.path().join("no-such-folder").join("page.html");
        let error = write_page(&path, "x").unwrap_err();
        assert!(!path.exists());
        let reason = redacted_reason(&error, &path);
        assert!(!reason.is_empty());
        assert!(
            !reason.contains(dir.path().to_string_lossy().as_ref()),
            "{reason}"
        );
        assert!(!reason.contains("no-such-folder"), "{reason}");
        assert!(!reason.contains("page.html"), "{reason}");
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_folder_fails_cleanly_and_leaves_an_existing_file_alone() {
        use std::os::unix::fs::PermissionsExt;

        struct RestorePermissions<'a>(&'a Path);
        impl Drop for RestorePermissions<'_> {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o755));
            }
        }

        let dir = TempDir::new("run-page-readonly");
        let path = dir.path().join("page.html");
        std::fs::write(&path, "old").unwrap();
        let _restore = RestorePermissions(dir.path());
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        // A superuser ignores the mode, so the check only holds where the mode is honoured.
        let honoured = std::fs::File::create(dir.path().join("probe")).is_err();
        let result = write_page(&path, "new");
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        if honoured {
            let error = result.unwrap_err();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
            let names: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(
                names,
                [std::ffi::OsString::from("page.html")],
                "no partial file"
            );
            let reason = redacted_reason(&error, &path);
            assert!(reason.contains("denied"), "{reason}");
            assert!(
                !reason.contains(dir.path().to_string_lossy().as_ref()),
                "{reason}"
            );
        }
    }

    #[test]
    fn the_reason_hides_the_path_the_folder_and_control_characters() {
        let path = Path::new("/Users/alice/Secret Project/page.html");
        let error = std::io::Error::other(
            "cannot open /Users/alice/Secret Project/page.html in /Users/alice/Secret Project\nnow page.html",
        );
        let reason = redacted_reason(&error, path);
        assert_eq!(reason, "cannot open … in … now …");
        let long = std::io::Error::other("y".repeat(1000));
        assert_eq!(redacted_reason(&long, path).chars().count(), MAX_REASON);
    }
}
