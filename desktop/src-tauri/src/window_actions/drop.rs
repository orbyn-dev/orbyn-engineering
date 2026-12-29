//! Native OS file drag-and-drop bridge for the main window (`orbyn:native-file-drop`).
//!
//! Sanitizes dropped filesystem paths and serializes them strictly as JSON so paths
//! containing quotes, backslashes or JS metacharacters can never inject script.

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::{
    fs::File,
    io::Read,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};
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

/// Builds a safe JS evaluation snippet dispatching `orbyn:native-file-drop` with `{ paths, dropId }`.
/// Returns `None` when no valid paths remain.
pub fn dispatch_script(paths: &[PathBuf], id: Option<&str>) -> Option<String> {
    let clean = sanitize_paths(paths);
    if clean.is_empty() {
        return None;
    }
    let payload = serde_json::to_string(&serde_json::json!({ "paths": clean, "dropId":id }))
        .ok()?
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    Some(format!(
        "window.dispatchEvent(new CustomEvent('orbyn:native-file-drop',{{detail:{payload}}}))"
    ))
}

struct DropGrant {
    id: String,
    issued: Instant,
    paths: Vec<String>,
}

static PENDING: Mutex<Option<DropGrant>> = Mutex::new(None);
const UNAVAILABLE: &str = "unavailable";
const LIMIT: u64 = 16 * 1024 * 1024;

fn claim(pending: &mut Option<DropGrant>, id: &str) -> Result<Vec<String>, &'static str> {
    if pending.as_ref().is_none_or(|grant| grant.id != id) {
        return Err(UNAVAILABLE);
    }
    let grant = pending.take().ok_or(UNAVAILABLE)?;
    if grant.issued.elapsed() >= Duration::from_secs(15) {
        return Err(UNAVAILABLE);
    }
    Ok(grant.paths)
}

#[derive(serde::Serialize)]
pub struct Attachment {
    name: String,
    data: String,
}

#[tauri::command]
pub async fn take_chat_drop(
    window: tauri::WebviewWindow,
    drop_id: String,
) -> Result<Vec<Attachment>, &'static str> {
    crate::presence::require_caller(&window).map_err(|_| UNAVAILABLE)?;
    let paths = claim(&mut *PENDING.lock().map_err(|_| UNAVAILABLE)?, &drop_id)?;
    tauri::async_runtime::spawn_blocking(move || read_files(paths, LIMIT))
        .await
        .map_err(|_| UNAVAILABLE)?
}

fn read_files(paths: Vec<String>, mut remaining: u64) -> Result<Vec<Attachment>, &'static str> {
    let mut result = Vec::new();
    for raw in paths {
        let path = Path::new(&raw);
        if !path.is_absolute() || raw.starts_with("//") || raw.starts_with(r"\\") {
            return Err(UNAVAILABLE);
        }
        let file = open_local(path)?;
        let meta = file.metadata().map_err(|_| UNAVAILABLE)?;
        if meta.is_dir() {
            return Err("folder");
        }
        if !meta.is_file() {
            return Err(UNAVAILABLE);
        }
        if meta.len() > remaining {
            return Err("too_large");
        }
        let mut bytes = Vec::new();
        file.take(remaining + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| UNAVAILABLE)?;
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .ok_or("too_large")?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(UNAVAILABLE)?
            .to_owned();
        result.push(Attachment {
            name,
            data: STANDARD.encode(bytes),
        });
    }
    Ok(result)
}

#[cfg(unix)]
fn open_local(path: &Path) -> Result<File, &'static str> {
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(target_os = "macos")]
    let (path, flags) = {
        // macOS exposes /tmp and /var through system links into /private.
        let path = if path.starts_with("/tmp") || path.starts_with("/var") {
            Path::new("/private").join(path.strip_prefix("/").map_err(|_| UNAVAILABLE)?)
        } else {
            path.to_owned()
        };
        (path, libc::O_NOFOLLOW_ANY)
    };
    #[cfg(not(target_os = "macos"))]
    let flags = libc::O_NOFOLLOW;
    let file = File::options()
        .read(true)
        .custom_flags(flags | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|_| UNAVAILABLE)?;
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: file owns this descriptor. fstatfs initializes the buffer on success.
        if unsafe {
            libc::fstatfs(file.as_raw_fd(), fs.as_mut_ptr()) != 0
                || fs.assume_init().f_flags & libc::MNT_LOCAL as u32 == 0
        } {
            return Err(UNAVAILABLE);
        }
    }
    Ok(file)
}

#[cfg(windows)]
fn open_local(path: &Path) -> Result<File, &'static str> {
    use std::os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, GetDriveTypeW,
        GetFinalPathNameByHandleW, GetLongPathNameW,
    };
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else {
        return Err(UNAVAILABLE);
    };
    let std::path::Prefix::Disk(letter) = prefix.kind() else {
        return Err(UNAVAILABLE);
    };
    let drive = [letter as u16, 58, 92, 0];
    // SAFETY: drive is a NUL-terminated drive root. Only removable and fixed disks qualify.
    if !matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3) {
        return Err(UNAVAILABLE);
    }
    for ancestor in path.ancestors() {
        let meta = ancestor.symlink_metadata().map_err(|_| UNAVAILABLE)?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(UNAVAILABLE);
        }
        if ancestor == path && meta.is_dir() {
            return Err("folder");
        }
    }
    // Explorer and the runner's TEMP may use an 8.3 alias. Expand it without
    // resolving links so the opened handle must still match the original route.
    let input: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut expanded = vec![0u16; 32768];
    // SAFETY: input is NUL-terminated. The output size is in UTF-16 units.
    let written =
        unsafe { GetLongPathNameW(input.as_ptr(), expanded.as_mut_ptr(), expanded.len() as u32) }
            as usize;
    if written == 0 || written >= expanded.len() {
        return Err(UNAVAILABLE);
    }
    let expected = String::from_utf16(&expanded[..written]).map_err(|_| UNAVAILABLE)?;
    let file = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| UNAVAILABLE)?;
    let mut buf = vec![0u16; 32768];
    // SAFETY: file stays open and the buffer holds the passed number of UTF-16 units.
    let len = unsafe {
        GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
    } as usize;
    if len == 0
        || len >= buf.len()
        || file.metadata().map_err(|_| UNAVAILABLE)?.file_attributes()
            & FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        || String::from_utf16(&buf[..len])
            .map_err(|_| UNAVAILABLE)?
            .strip_prefix(r"\\?\")
            .is_none_or(|actual| !actual.eq_ignore_ascii_case(&expected))
    {
        return Err(UNAVAILABLE);
    }
    Ok(file)
}

pub fn dispatch(app: &AppHandle, event: &tauri::DragDropEvent) {
    use tauri::DragDropEvent::*;
    if matches!(event, Over { .. }) {
        return;
    }
    let Some(window) = crate::main_window(app) else {
        return;
    };
    if crate::presence::require_caller(&window).is_err() {
        return;
    }
    let count = match event {
        Enter { paths, .. } => paths.len(),
        _ => 0,
    };
    let _ = window.eval(format!(
        "window.dispatchEvent(new CustomEvent('orbyn:chat-drag',{{detail:{{count:{count}}}}}))"
    ));
    let Drop { paths, .. } = event else { return };
    let mut random = [0; 16];
    let id = getrandom::fill(&mut random)
        .ok()
        .map(|_| URL_SAFE_NO_PAD.encode(random));
    if let Ok(mut pending) = PENDING.lock() {
        *pending = id
            .as_ref()
            .filter(|_| paths.len() <= MAX_DROPPED_PATHS)
            .map(|id| DropGrant {
                id: id.clone(),
                issued: Instant::now(),
                paths: sanitize_paths(paths),
            });
    }
    if let Some(script) = dispatch_script(paths, id.as_deref()) {
        let _ = window.eval(script);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_matching_fresh_drop_can_be_claimed_once() {
        let pending = |issued| {
            Some(DropGrant {
                id: "proof".into(),
                issued,
                paths: vec!["example".into()],
            })
        };
        let mut fresh = pending(Instant::now());
        assert!(claim(&mut fresh, "wrong").is_err());
        assert_eq!(claim(&mut fresh, "proof").unwrap(), ["example"]);
        assert!(claim(&mut fresh, "proof").is_err());
        assert!(
            claim(
                &mut pending(Instant::now() - Duration::from_secs(16)),
                "proof"
            )
            .is_err()
        );
    }

    #[test]
    fn local_files_are_bounded_and_folders_and_links_are_refused() {
        let dir = std::env::temp_dir().join(format!("orbyn-drop-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("chat.txt");
        std::fs::write(&file, b"test").unwrap();
        let path = file.to_str().unwrap().to_owned();
        let out = read_files(vec![path.clone()], 4).unwrap();
        assert_eq!(out[0].name, "chat.txt");
        assert_eq!(out[0].data, "dGVzdA==");
        assert!(matches!(
            read_files(vec![path.clone(), path], 7),
            Err("too_large")
        ));
        assert_eq!(
            read_files(vec![dir.to_str().unwrap().into()], LIMIT).err(),
            Some("folder")
        );
        #[cfg(unix)]
        {
            let link = dir.join("alias");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(open_local(&link).is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn empty_or_invalid_lists_produce_no_script() {
        assert!(sanitize_paths(&[]).is_empty());
        assert!(dispatch_script(&[], None).is_none());
        let bad = vec![
            PathBuf::from(""),
            PathBuf::from("   "),
            PathBuf::from("/tmp/bad\0file.txt"),
        ];
        assert!(sanitize_paths(&bad).is_empty());
        assert!(dispatch_script(&bad, None).is_none());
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
        let script =
            dispatch_script(&[hostile.clone(), win.clone()], Some("token")).expect("script");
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
                "dropId":"token","paths": [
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
