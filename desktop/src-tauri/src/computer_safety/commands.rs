//! Tauri IPC commands for the macOS Drag-to-Grant TCC Companion and Awake/Asleep preview emitter.

use super::drag_companion::{OpenCompanionArgs, TccCompanionStatus};
use super::preview_emitter::PreviewEmitterStatus;
use super::{ComputerSafety, parse_optional_body, require_caller};
use tauri::{AppHandle, State, WebviewWindow, ipc::Request};

type Safety<'a> = State<'a, ComputerSafety>;
type TccRes = Result<TccCompanionStatus, &'static str>;
type PrevRes = Result<PreviewEmitterStatus, &'static str>;

#[tauri::command]
pub fn open_computer_use_grant_companion(
    app: AppHandle,
    w: WebviewWindow,
    s: Safety<'_>,
    req: Request<'_>,
) -> Result<TccCompanionStatus, String> {
    require_caller(&w).map_err(str::to_owned)?;
    let args: OpenCompanionArgs = parse_optional_body(req.body()).map_err(str::to_owned)?;
    s.drag_companion().open(app, args.helper_bundle_path)
}

#[tauri::command]
pub fn close_computer_use_grant_companion(
    app: AppHandle,
    w: WebviewWindow,
    s: Safety<'_>,
) -> TccRes {
    require_caller(&w)?;
    Ok(s.drag_companion().close(Some(&app)))
}

#[tauri::command]
pub fn computer_use_tcc_status(w: WebviewWindow, s: Safety<'_>) -> TccRes {
    require_caller(&w)?;
    Ok(s.drag_companion().status())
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
