//! Native OS file drag-and-drop bridge for the main window (`orbyn:native-file-drop`).
//!
//! Sanitizes dropped filesystem paths and serializes them strictly as JSON so paths
//! containing quotes, backslashes or JS metacharacters can never inject script.

use std::collections::HashSet;
use std::path::PathBuf;
use tauri::AppHandle;

/// Caps a single OS drop payload so an accidental drop of thousands of files cannot stall IPC.
pub const MAX_DROPPED_PATHS: usize = 64;

/// Filters dropped paths to valid, non-empty, NUL-free UTF-8 strings, deduplicated in order.
pub fn sanitize_paths(paths: &[PathBuf]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for path in paths {
        let Some(raw) = path.to_str() else {
            continue;
        };
        if raw.trim().is_empty() || raw.contains('\0') {
            continue;
        }
        if seen.insert(raw) {
            out.push(raw.to_owned());
            if out.len() >= MAX_DROPPED_PATHS {
                break;
            }
        }
    }
    out
}

/// Builds a safe JS evaluation snippet dispatching `orbyn:native-file-drop` with `{ paths }`.
/// Returns `None` when no valid paths remain.
pub fn dispatch_script(paths: &[PathBuf]) -> Option<String> {
    let clean = sanitize_paths(paths);
    if clean.is_empty() {
        return None;
    }
    let payload = serde_json::to_string(&serde_json::json!({ "paths": clean }))
        .ok()?
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    Some(format!(
        "window.dispatchEvent(new CustomEvent('orbyn:native-file-drop',{{detail:{payload}}}))"
    ))
}

/// Forwards an OS Finder / File Explorer drop on `"main"` to the bundled product document.
pub fn dispatch(app: &AppHandle, paths: &[PathBuf]) {
    let Some(window) = crate::main_window(app) else {
        return;
    };
    if crate::presence::require_caller(&window).is_err() {
        return;
    }
    if let Some(script) = dispatch_script(paths) {
        let _ = window.eval(script);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_invalid_lists_produce_no_script() {
        assert!(sanitize_paths(&[]).is_empty());
        assert!(dispatch_script(&[]).is_none());
        let bad = vec![
            PathBuf::from(""),
            PathBuf::from("   "),
            PathBuf::from("/tmp/bad\0file.txt"),
        ];
        assert!(sanitize_paths(&bad).is_empty());
        assert!(dispatch_script(&bad).is_none());
    }

    #[test]
    fn deduplicates_preserves_order_and_caps_payload_size() {
        let mut many: Vec<PathBuf> = (0..80)
            .map(|i| PathBuf::from(format!("/repo/file-{i}.ts")))
            .collect();
        many.insert(1, PathBuf::from("/repo/file-0.ts"));
        let clean = sanitize_paths(&many);
        assert_eq!(clean.len(), MAX_DROPPED_PATHS);
        assert_eq!(clean[0], "/repo/file-0.ts");
        assert_eq!(clean[1], "/repo/file-1.ts");
        assert_eq!(clean[MAX_DROPPED_PATHS - 1], "/repo/file-63.ts");
    }

    #[test]
    fn serializes_special_and_hostile_paths_as_valid_json_without_injection() {
        let hostile = PathBuf::from("/tmp/a');alert(1);//\"\\'\u{2028}\u{2029}file.ts");
        let win = PathBuf::from(r"C:\Users\dev\repo\src\main.rs");
        let script = dispatch_script(&[hostile.clone(), win.clone()]).expect("script");
        let prefix = "window.dispatchEvent(new CustomEvent('orbyn:native-file-drop',{detail:";
        let suffix = "}))";
        assert!(script.starts_with(prefix));
        assert!(script.ends_with(suffix));
        let json_str = &script[prefix.len()..script.len() - suffix.len()];
        assert!(!json_str.contains('\u{2028}'));
        assert!(!json_str.contains('\u{2029}'));
        let parsed: serde_json::Value = serde_json::from_str(json_str).expect("valid JSON");
        assert_eq!(
            parsed,
            serde_json::json!({
                "paths": [
                    hostile.to_str().unwrap(),
                    win.to_str().unwrap(),
                ]
            })
        );
    }

    #[cfg(unix)]
    #[test]
    fn drops_non_utf8_paths_cleanly() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let bad = PathBuf::from(OsStr::from_bytes(b"/tmp/\xff/bad.ts"));
        let good = PathBuf::from("/tmp/good.ts");
        assert_eq!(sanitize_paths(&[bad, good]), vec!["/tmp/good.ts"]);
    }
}
