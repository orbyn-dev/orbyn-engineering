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
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, ipc::Request};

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
        let end = n.checked_add(2)?;
        if raw.len() < end || &raw[n..end] != b"\r\n" {
            return None;
        }
        out.extend_from_slice(&raw[..n]);
        raw = &raw[end..];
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

#[derive(Default)]
pub(super) struct FocusRefreshGate(std::sync::Mutex<(bool, bool, Option<Instant>)>);

impl FocusRefreshGate {
    fn lock(&self) -> std::sync::MutexGuard<'_, (bool, bool, Option<Instant>)> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn try_acquire(&self, now: Instant, iv: Duration) -> Option<Duration> {
        let mut s = self.lock();
        if s.0 {
            s.1 = true;
            return None;
        }
        let delay = s.2.map_or(Duration::ZERO, |t| {
            iv.saturating_sub(now.saturating_duration_since(t))
        });
        *s = (true, false, Some(now + delay));
        Some(delay)
    }

    fn finish(&self, now: Instant, iv: Duration) -> Option<Duration> {
        let mut s = self.lock();
        if s.1 {
            let delay =
                s.2.map_or(iv, |t| iv.saturating_sub(now.saturating_duration_since(t)));
            (s.1, s.2) = (false, Some(now + delay));
            return Some(delay);
        }
        (s.0, s.2) = (false, Some(now));
        None
    }
}

struct GateGuard<'a>(&'a FocusRefreshGate, bool);
impl Drop for GateGuard<'_> {
    fn drop(&mut self) {
        if !self.1 {
            *self.0.lock() = (false, false, Some(Instant::now()));
        }
    }
}

struct SnapshotChecker([bool; 3]);
impl PermissionChecker for SnapshotChecker {
    fn is_granted(&self, p: PermissionPane) -> bool {
        self.0[match p {
            PermissionPane::Accessibility => 0,
            PermissionPane::ScreenRecording => 1,
            PermissionPane::Microphone => 2,
        }]
    }
    fn open_pane(&self, p: PermissionPane) -> Result<(), String> {
        super::permissions_guide::PlatformPermissionChecker.open_pane(p)
    }
}

pub(super) fn schedule_on_focus(app: &AppHandle) {
    const DEBOUNCE: Duration = Duration::from_millis(300);
    let Some(safety) = app.try_state::<ComputerSafety>() else {
        return;
    };
    let Some(mut delay) = safety.focus_gate.try_acquire(Instant::now(), DEBOUNCE) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(safety) = app.try_state::<ComputerSafety>() else {
            return;
        };
        let mut guard = GateGuard(&safety.focus_gate, false);
        loop {
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            let p = super::permissions_guide::PlatformPermissionChecker;
            let c = SnapshotChecker([
                p.is_granted(PermissionPane::Accessibility),
                p.is_granted(PermissionPane::ScreenRecording),
                p.is_granted(PermissionPane::Microphone),
            ]);
            let status = safety.permissions().status_with(&c, &PermissionPane::ALL);
            crate::system::report_with_permissions(&app, Some(c.0));
            let _ = app.emit_to(
                "main",
                super::permissions_guide::EVENT_PERMISSIONS_UPDATED,
                &status,
            );
            let tcc = safety
                .drag_companion()
                .status_with_probe(&c, |_| probe_daemon_helper_permissions(&app));
            super::preview_emitter::invalidate_permission_cache();
            let _ = app.emit_to("main", super::drag_companion::EVENT_TCC_UPDATED, &tcc);
            if let Some(next) = safety.focus_gate.finish(Instant::now(), DEBOUNCE) {
                delay = next;
            } else {
                guard.1 = true;
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_gate_coalesces_in_flight_and_cooldown_grants() {
        use PermissionPane as P;
        let g = FocusRefreshGate::default();
        let (t0, ms) = (Instant::now(), Duration::from_millis);
        assert_eq!(g.try_acquire(t0, ms(300)), Some(Duration::ZERO));
        assert_eq!(g.try_acquire(t0 + ms(10), ms(300)), None);
        assert_eq!(g.finish(t0 + ms(20), ms(300)), Some(ms(280)));
        assert_eq!(g.finish(t0 + ms(310), ms(300)), None);
        assert_eq!(g.try_acquire(t0 + ms(400), ms(300)), Some(ms(210)));
        assert_eq!(g.finish(t0 + ms(620), ms(300)), None);
        let c = SnapshotChecker([true, false, true]);
        assert!(c.is_granted(P::Accessibility) && !c.is_granted(P::ScreenRecording));
    }

    #[test]
    fn decode_chunked_rejects_overflowing_chunk_lengths_without_panicking() {
        assert_eq!(
            decode_chunked(b"5\r\nhello\r\n0\r\n\r\n"),
            Some(b"hello".to_vec())
        );
        assert_eq!(decode_chunked(b"ffffffffffffffff\r\n"), None);
        assert_eq!(decode_chunked(b"fffffffffffffffe\r\n"), None);
    }
}
