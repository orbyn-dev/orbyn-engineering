//! Tauri IPC commands for the macOS Drag-to-Grant TCC Companion and Awake/Asleep preview emitter.

use super::drag_companion::{
    HELPER_APP_NAME, OpenCompanionArgs, TccCompanionStatus, is_helper_bundle_str,
};
use super::permissions_guide::{PermissionChecker, PermissionPane};
use super::preview_emitter::PreviewEmitterStatus;
use super::{ComputerSafety, parse_optional_body, require_caller};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{AppHandle, Manager, State, WebviewWindow, ipc::Request};

type Safety<'a> = State<'a, ComputerSafety>;
type TccRes = Result<TccCompanionStatus, &'static str>;
type PrevRes = Result<PreviewEmitterStatus, &'static str>;

pub(super) fn helper_bundle_candidates(
    home: Option<&Path>,
    exe: Option<&Path>,
) -> Vec<(PathBuf, bool)> {
    let mut cands = Vec::new();
    if let Some(h) = home.filter(|h| h.is_absolute()) {
        for dir in [
            "Library/Application Support/Orbyn Engineering/Computer Use",
            "Library/Application Support/Orbyn",
        ] {
            cands.push((h.join(dir).join(HELPER_APP_NAME), true));
        }
    }
    if let Some(exe) = exe.filter(|e| e.is_absolute()) {
        if let Some(c) = exe.parent().and_then(Path::parent) {
            cands.push((c.join("Helpers").join(HELPER_APP_NAME), true));
            cands.push((c.join("Resources/helpers").join(HELPER_APP_NAME), true));
        }
        if let Some(a) = exe
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")))
        {
            cands.push((a.to_path_buf(), false));
        }
    }
    cands
}

pub fn bundle_pill_label(path: &str) -> String {
    Path::new(path.trim())
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Orbyn Engineering")
        .to_owned()
}

pub(super) fn apply_helper_probe_result(
    last_grants: &mut (bool, bool),
    probe: Option<(bool, bool)>,
) -> Option<(bool, bool)> {
    *last_grants = probe.unwrap_or((false, false));
    probe
}

pub(super) fn resolve_tcc_grants<F: FnOnce(&str) -> Option<(bool, bool)>>(
    path: Option<&str>,
    c: &dyn PermissionChecker,
    probe: F,
) -> (bool, bool) {
    if let Some(p) = path.filter(|p| is_helper_bundle_str(p)) {
        return probe(p).unwrap_or((false, false));
    }
    (
        c.is_granted(PermissionPane::Accessibility),
        c.is_granted(PermissionPane::ScreenRecording),
    )
}

fn decode_chunked(mut raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let i = raw.windows(2).position(|w| w == b"\r\n")?;
        let hex = std::str::from_utf8(&raw[..i])
            .ok()?
            .split(';')
            .next()?
            .trim();
        let n = usize::from_str_radix(hex, 16).ok()?;
        raw = &raw[i + 2..];
        if n == 0 {
            return Some(out);
        }
        if raw.len() < n + 2 || &raw[n..n + 2] != b"\r\n" {
            return None;
        }
        out.extend_from_slice(&raw[..n]);
        raw = &raw[n + 2..];
    }
}

pub(super) fn fetch_daemon_helper_permissions(core_url: &url::Url) -> Option<(bool, bool)> {
    if core_url.scheme() != "http" {
        return None;
    }
    let (host, port) = (core_url.host_str()?, core_url.port_or_known_default()?);
    let addr = core_url
        .socket_addrs(|| None)
        .ok()?
        .into_iter()
        .find(|a| a.ip().is_loopback())?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(400)).ok()?;
    let _ = s.set_read_timeout(Some(Duration::from_millis(1200)));
    let _ = s.set_write_timeout(Some(Duration::from_millis(400)));
    let auth = core_url
        .query_pairs()
        .find(|(k, _)| k == "token")
        .map(|(_, v)| v.into_owned())
        .filter(|t| !t.is_empty() && !t.contains(['\r', '\n']))
        .map_or_else(String::new, |t| format!("Authorization: Bearer {t}\r\n"));
    let req = format!(
        "GET /api/computer/permissions HTTP/1.1\r\nHost: {host}:{port}\r\n{auth}Accept: application/json\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::new();
    s.take(65_536).read_to_end(&mut buf).ok()?;
    let sep = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&buf[..sep]).ok()?;
    let first = head.lines().next()?;
    if !(first == "HTTP/1.1 200"
        || first.starts_with("HTTP/1.1 200 ")
        || first == "HTTP/1.0 200"
        || first.starts_with("HTTP/1.0 200 "))
    {
        return None;
    }
    let chunked = head.lines().skip(1).any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
        })
    });
    let body = if chunked {
        decode_chunked(&buf[sep + 4..])?
    } else {
        buf[sep + 4..].to_vec()
    };
    let v: serde_json::Value = serde_json::from_slice(&body).ok()?;
    if v.get("helper_installed")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
        || v.get("helper_running").and_then(serde_json::Value::as_bool) != Some(true)
    {
        return None;
    }
    Some((
        v.get("accessibility")?.as_bool()?,
        v.get("screen_recording")?.as_bool()?,
    ))
}

pub(super) fn probe_daemon_helper_permissions(app: &AppHandle) -> Option<(bool, bool)> {
    fetch_daemon_helper_permissions(&crate::core_app_url(app)?)
}

#[tauri::command]
pub async fn open_computer_use_grant_companion(
    app: AppHandle,
    w: WebviewWindow,
    req: Request<'_>,
) -> Result<TccCompanionStatus, String> {
    require_caller(&w).map_err(str::to_owned)?;
    let args: OpenCompanionArgs = parse_optional_body(req.body()).map_err(str::to_owned)?;
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<ComputerSafety>()
            .drag_companion()
            .open(app.clone(), args.helper_bundle_path)
    })
    .await
    .map_err(|e| format!("drag companion failed: {e}"))?
}

#[tauri::command]
pub async fn close_computer_use_grant_companion(app: AppHandle, w: WebviewWindow) -> TccRes {
    require_caller(&w)?;
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<ComputerSafety>()
            .drag_companion()
            .close(Some(&app))
    })
    .await
    .map_err(|_| "internal_error")
}

#[tauri::command]
pub async fn computer_use_tcc_status(app: AppHandle, w: WebviewWindow) -> TccRes {
    require_caller(&w)?;
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<ComputerSafety>()
            .drag_companion()
            .status_for_app(&app)
    })
    .await
    .map_err(|_| "internal_error")
}

#[tauri::command]
pub fn computer_preview_acquire(app: AppHandle, w: WebviewWindow, s: Safety<'_>) -> PrevRes {
    require_caller(&w)?;
    Ok(s.preview().acquire(app))
}

#[tauri::command]
pub fn computer_preview_release(app: AppHandle, w: WebviewWindow, s: Safety<'_>) -> PrevRes {
    require_caller(&w)?;
    Ok(s.preview().release(Some(&app)))
}

#[tauri::command]
pub fn computer_preview_status(w: WebviewWindow, s: Safety<'_>) -> PrevRes {
    require_caller(&w)?;
    Ok(s.preview().status())
}
