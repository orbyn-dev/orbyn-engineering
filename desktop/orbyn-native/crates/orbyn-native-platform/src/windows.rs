//! Windows native platform shell powered by Win32 (`windows` crate).

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST,
    OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Shell::{
    NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

use crate::chrome::{OsKind, PlatformInfo, WindowChromeMetrics};
use crate::dialog::{FileDialogBridge, FileFilter, OpenFileOptions, SaveFileOptions};
use crate::error::PlatformError;
use crate::menu::MenuBarSpec;
use crate::motion::detect_reduce_motion;
use crate::shell::PlatformShell;
use crate::tray::{
    TrayBridge, TrayController, TrayMenuItem, TrayPopoverAnchor, TrayPopoverState, TrayStatus,
};

const ORBYN_TRAY_UID: u32 = 0x4F52_4259;

/// Queries Windows `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)` for reduced motion.
///
/// Windows reports whether animations are *enabled*; returning `true` here means animations
/// are disabled (i.e. reduced motion is preferred).
pub(crate) fn os_prefers_reduce_motion() -> bool {
    let mut animations_enabled = BOOL(1);
    // SAFETY: `pvparam` points to a valid `BOOL` out-parameter as required by
    // `SPI_GETCLIENTAREAANIMATION`.
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut animations_enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    result.is_ok() && !animations_enabled.as_bool()
}

struct WindowsTrayState {
    attached: bool,
    popover: TrayPopoverState,
    last_anchor: Option<TrayPopoverAnchor>,
    tooltip: String,
    menu_items: Vec<TrayMenuItem>,
}

/// Windows system tray controller backed by `Shell_NotifyIconW`.
pub struct WindowsTrayController {
    state: Mutex<WindowsTrayState>,
}

impl WindowsTrayController {
    /// Creates a new lazily-attached Windows system tray controller.
    pub fn new() -> Self {
        Self {
            state: Mutex::new(WindowsTrayState {
                attached: false,
                popover: TrayPopoverState::Closed,
                last_anchor: None,
                tooltip: "Orbyn".to_owned(),
                menu_items: Vec::new(),
            }),
        }
    }

    fn sync_notify_icon(attached: &mut bool, tooltip: &str) -> Result<(), PlatformError> {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND::default(),
            uID: ORBYN_TRAY_UID,
            uFlags: NIF_TIP,
            ..Default::default()
        };

        write_wide_buf(&mut nid.szTip, tooltip);

        let message = if *attached { NIM_MODIFY } else { NIM_ADD };
        // SAFETY: `nid` has `cbSize` initialized and valid zero-terminated UTF-16 buffers.
        let ok = unsafe { Shell_NotifyIconW(message, &nid) };
        if !ok.as_bool() {
            return Err(PlatformError::NativeApi(
                "Shell_NotifyIconW failed to update tray icon".to_owned(),
            ));
        }
        *attached = true;
        Ok(())
    }
}

impl Default for WindowsTrayController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WindowsTrayController {
    fn drop(&mut self) {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.attached {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: HWND::default(),
                uID: ORBYN_TRAY_UID,
                ..Default::default()
            };
            // SAFETY: Removes the previously registered tray icon on shutdown.
            let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
        }
    }
}

impl TrayBridge for WindowsTrayController {
    fn set_status(&self, status: TrayStatus) -> Result<(), String> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let suffix = match status {
            TrayStatus::Idle => "Idle",
            TrayStatus::Working => "Working",
            TrayStatus::NeedsAttention => "Needs Attention",
            TrayStatus::Disconnected => "Disconnected",
        };
        guard.tooltip = format!("Orbyn — {suffix}");
        let tooltip = guard.tooltip.clone();
        Self::sync_notify_icon(&mut guard.attached, &tooltip).map_err(|e| e.to_string())
    }

    fn set_tooltip(&self, tooltip: &str) -> Result<(), String> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.tooltip = tooltip.to_owned();
        Self::sync_notify_icon(&mut guard.attached, tooltip).map_err(|e| e.to_string())
    }
}

impl TrayController for WindowsTrayController {
    fn show_popover(
        &self,
        anchor: Option<TrayPopoverAnchor>,
    ) -> Result<TrayPopoverState, PlatformError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(a) = anchor {
            guard.last_anchor = Some(a);
        }
        let next = TrayPopoverState::Open {
            anchor: anchor.or(guard.last_anchor),
        };
        guard.popover = next;
        Ok(next)
    }

    fn hide_popover(&self) -> Result<TrayPopoverState, PlatformError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.popover = TrayPopoverState::Closed;
        Ok(TrayPopoverState::Closed)
    }

    fn toggle_popover(&self) -> Result<TrayPopoverState, PlatformError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let next = match guard.popover {
            TrayPopoverState::Closed => TrayPopoverState::Open {
                anchor: guard.last_anchor,
            },
            TrayPopoverState::Open { .. } => TrayPopoverState::Closed,
        };
        guard.popover = next;
        Ok(next)
    }

    fn popover_state(&self) -> TrayPopoverState {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .popover
    }

    fn set_menu_items(&self, items: &[TrayMenuItem]) -> Result<(), PlatformError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.menu_items = items.to_vec();
        Ok(())
    }

    fn is_attached(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .attached
    }
}

/// Windows native file dialog bridge backed by `GetOpenFileNameW` and `GetSaveFileNameW`.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsFileDialogBridge;

impl FileDialogBridge for WindowsFileDialogBridge {
    fn open_files(&self, options: &OpenFileOptions) -> Result<Vec<PathBuf>, String> {
        let mut file_buf = vec![0u16; 32_768];
        let title_wide = options.title.as_deref().map(to_wide_null);
        let dir_wide = options
            .starting_directory
            .as_ref()
            .map(|p| to_wide_null(&p.to_string_lossy()));
        let filter_wide = encode_win32_filters(&options.filters);

        let mut flags = OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;
        if options.allow_multiple {
            flags |= OFN_ALLOWMULTISELECT;
        }

        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            lpstrFile: PWSTR(file_buf.as_mut_ptr()),
            nMaxFile: file_buf.len() as u32,
            lpstrFilter: filter_wide
                .as_ref()
                .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr())),
            lpstrInitialDir: dir_wide
                .as_ref()
                .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr())),
            lpstrTitle: title_wide
                .as_ref()
                .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr())),
            Flags: flags,
            ..Default::default()
        };

        // SAFETY: All pointers in `ofn` remain valid for the duration of `GetOpenFileNameW`.
        let ok = unsafe { GetOpenFileNameW(&mut ofn) };
        if !ok.as_bool() {
            return Ok(Vec::new());
        }

        Ok(parse_open_file_buffer(&file_buf))
    }

    fn save_file(&self, options: &SaveFileOptions) -> Result<Option<PathBuf>, String> {
        let mut file_buf = vec![0u16; 4096];
        if let Some(default_name) = &options.default_name {
            write_wide_buf(&mut file_buf, default_name);
        }

        let title_wide = options.title.as_deref().map(to_wide_null);
        let dir_wide = options
            .starting_directory
            .as_ref()
            .map(|p| to_wide_null(&p.to_string_lossy()));
        let filter_wide = encode_win32_filters(&options.filters);

        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            lpstrFile: PWSTR(file_buf.as_mut_ptr()),
            nMaxFile: file_buf.len() as u32,
            lpstrFilter: filter_wide
                .as_ref()
                .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr())),
            lpstrInitialDir: dir_wide
                .as_ref()
                .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr())),
            lpstrTitle: title_wide
                .as_ref()
                .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr())),
            Flags: OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
            ..Default::default()
        };

        // SAFETY: All pointers in `ofn` remain valid for the duration of `GetSaveFileNameW`.
        let ok = unsafe { GetSaveFileNameW(&mut ofn) };
        if !ok.as_bool() {
            return Ok(None);
        }

        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
        if end == 0 {
            return Ok(None);
        }
        Ok(Some(PathBuf::from(OsString::from_wide(&file_buf[..end]))))
    }
}

/// Native Windows [`PlatformShell`] implementation.
pub struct WindowsPlatformShell {
    tray: WindowsTrayController,
    dialogs: WindowsFileDialogBridge,
}

impl WindowsPlatformShell {
    /// Creates a new Windows platform shell instance.
    pub fn new() -> Self {
        Self {
            tray: WindowsTrayController::new(),
            dialogs: WindowsFileDialogBridge,
        }
    }
}

impl Default for WindowsPlatformShell {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformShell for WindowsPlatformShell {
    fn os_kind(&self) -> OsKind {
        OsKind::Windows
    }

    fn info(&self) -> PlatformInfo {
        PlatformInfo::for_os(OsKind::Windows, self.reduce_motion())
    }

    fn chrome_metrics(&self) -> WindowChromeMetrics {
        WindowChromeMetrics::for_os(OsKind::Windows)
    }

    fn menu_bar_spec(&self) -> MenuBarSpec {
        MenuBarSpec::default_orbyn(OsKind::Windows)
    }

    fn install_menu_bar(&self, _spec: &MenuBarSpec) -> Result<(), PlatformError> {
        // Windows renders in-window chrome menus rather than a global OS menu bar.
        Ok(())
    }

    fn tray(&self) -> &dyn TrayController {
        &self.tray
    }

    fn file_dialogs(&self) -> &dyn FileDialogBridge {
        &self.dialogs
    }

    fn reduce_motion(&self) -> bool {
        detect_reduce_motion()
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn write_wide_buf(dest: &mut [u16], text: &str) {
    if dest.is_empty() {
        return;
    }
    let max_chars = dest.len() - 1;
    let mut count = 0;
    for unit in std::ffi::OsStr::new(text).encode_wide().take(max_chars) {
        dest[count] = unit;
        count += 1;
    }
    dest[count] = 0;
}

fn encode_win32_filters(filters: &[FileFilter]) -> Option<Vec<u16>> {
    if filters.is_empty() {
        return None;
    }
    let mut wide = Vec::new();
    for filter in filters {
        wide.extend(std::ffi::OsStr::new(&filter.name).encode_wide());
        wide.push(0);
        let pattern = if filter.extensions.is_empty() {
            "*.*".to_owned()
        } else {
            filter
                .extensions
                .iter()
                .map(|ext| format!("*.{}", ext.trim_start_matches('.')))
                .collect::<Vec<_>>()
                .join(";")
        };
        wide.extend(std::ffi::OsStr::new(&pattern).encode_wide());
        wide.push(0);
    }
    wide.push(0);
    Some(wide)
}

fn parse_open_file_buffer(buf: &[u16]) -> Vec<PathBuf> {
    let mut parts = Vec::new();
    let mut start = 0;
    while start < buf.len() {
        let len = buf[start..].iter().position(|&c| c == 0).unwrap_or(0);
        if len == 0 {
            break;
        }
        parts.push(OsString::from_wide(&buf[start..start + len]));
        start += len + 1;
    }

    match parts.as_slice() {
        [] => Vec::new(),
        [single] => vec![PathBuf::from(single)],
        [dir, files @ ..] => {
            let base = PathBuf::from(dir);
            files.iter().map(|name| base.join(name)).collect()
        }
    }
}
