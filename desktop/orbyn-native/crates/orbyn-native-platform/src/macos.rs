//! macOS native platform shell powered by AppKit (`objc2-app-kit`).

use std::path::PathBuf;
use std::sync::Mutex;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSMenu, NSMenuItem, NSModalResponseOK, NSOpenPanel, NSSavePanel, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength, NSWorkspace,
};
use objc2_foundation::{NSString, NSURL};

use crate::chrome::{OsKind, PlatformInfo, WindowChromeMetrics};
use crate::dialog::{FileDialogBridge, OpenFileOptions, SaveFileOptions};
use crate::error::PlatformError;
use crate::menu::{MenuBarSpec, MenuItemSpec};
use crate::motion::detect_reduce_motion;
use crate::shell::PlatformShell;
use crate::tray::{
    TrayBridge, TrayController, TrayMenuItem, TrayPopoverAnchor, TrayPopoverState, TrayStatus,
};

/// Queries macOS `NSWorkspace` for the system Reduce Motion accessibility setting.
pub(crate) fn os_prefers_reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Wrapper around an AppKit `NSStatusItem` whose access is strictly gated by `MainThreadMarker`.
struct MainThreadStatusItem(Option<Retained<NSStatusItem>>);

// SAFETY: Every read, write, and normal drop of the inner `NSStatusItem` is gated
// behind `MainThreadMarker::new()`, guaranteeing AppKit is only touched on the main thread.
unsafe impl Send for MainThreadStatusItem {}

impl MainThreadStatusItem {
    fn new() -> Self {
        Self(None)
    }

    fn is_attached(&self) -> bool {
        self.0.is_some()
    }

    fn get_or_attach(&mut self, mtm: MainThreadMarker) -> &NSStatusItem {
        self.0.get_or_insert_with(|| {
            let status_bar = NSStatusBar::systemStatusBar();
            let status_item = status_bar.statusItemWithLength(NSVariableStatusItemLength);
            if let Some(button) = status_item.button(mtm) {
                button.setTitle(&NSString::from_str("Orbyn"));
            }
            status_item
        })
    }
}

impl Drop for MainThreadStatusItem {
    fn drop(&mut self) {
        if let Some(item) = self.0.take() {
            if MainThreadMarker::new().is_some() {
                NSStatusBar::systemStatusBar().removeStatusItem(&item);
                drop(item);
            } else {
                // Avoid releasing an AppKit UI object off the main thread.
                std::mem::forget(item);
            }
        }
    }
}

struct MacOsTrayState {
    status_item: MainThreadStatusItem,
    popover: TrayPopoverState,
    last_anchor: Option<TrayPopoverAnchor>,
}

/// macOS menu-bar status item and popover controller backed by `NSStatusBar`.
pub struct MacOsTrayController {
    state: Mutex<MacOsTrayState>,
}

impl MacOsTrayController {
    /// Creates a lazily-attached macOS tray controller.
    pub fn new() -> Self {
        Self {
            state: Mutex::new(MacOsTrayState {
                status_item: MainThreadStatusItem::new(),
                popover: TrayPopoverState::Closed,
                last_anchor: None,
            }),
        }
    }
}

impl Default for MacOsTrayController {
    fn default() -> Self {
        Self::new()
    }
}

impl TrayBridge for MacOsTrayController {
    fn set_status(&self, status: TrayStatus) -> Result<(), String> {
        let mtm =
            MainThreadMarker::new().ok_or_else(|| PlatformError::MainThreadRequired.to_string())?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let item = guard.status_item.get_or_attach(mtm);
        let label = match status {
            TrayStatus::Idle => "Orbyn",
            TrayStatus::Working => "Orbyn ●",
            TrayStatus::NeedsAttention => "Orbyn !",
            TrayStatus::Disconnected => "Orbyn ○",
        };
        if let Some(button) = item.button(mtm) {
            button.setTitle(&NSString::from_str(label));
        }
        Ok(())
    }

    fn set_tooltip(&self, tooltip: &str) -> Result<(), String> {
        let mtm =
            MainThreadMarker::new().ok_or_else(|| PlatformError::MainThreadRequired.to_string())?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let item = guard.status_item.get_or_attach(mtm);
        if let Some(button) = item.button(mtm) {
            button.setToolTip(Some(&NSString::from_str(tooltip)));
        }
        Ok(())
    }
}

impl TrayController for MacOsTrayController {
    fn show_popover(
        &self,
        anchor: Option<TrayPopoverAnchor>,
    ) -> Result<TrayPopoverState, PlatformError> {
        let mtm = MainThreadMarker::new().ok_or(PlatformError::MainThreadRequired)?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = guard.status_item.get_or_attach(mtm);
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
        let _mtm = MainThreadMarker::new().ok_or(PlatformError::MainThreadRequired)?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.popover = TrayPopoverState::Closed;
        Ok(TrayPopoverState::Closed)
    }

    fn toggle_popover(&self) -> Result<TrayPopoverState, PlatformError> {
        let mtm = MainThreadMarker::new().ok_or(PlatformError::MainThreadRequired)?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = guard.status_item.get_or_attach(mtm);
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
        let mtm = MainThreadMarker::new().ok_or(PlatformError::MainThreadRequired)?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let status_item = guard.status_item.get_or_attach(mtm);
        let menu = NSMenu::initWithTitle(mtm.alloc::<NSMenu>(), &NSString::from_str("Orbyn"));
        menu.setAutoenablesItems(false);
        let empty_key = NSString::from_str("");

        for entry in items {
            let title = NSString::from_str(&entry.label);
            // SAFETY: `initWithTitle_action_keyEquivalent` is called on the main thread
            // with valid `NSString` instances and a `None` selector.
            let menu_item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    mtm.alloc::<NSMenuItem>(),
                    &title,
                    None,
                    &empty_key,
                )
            };
            menu_item.setEnabled(entry.enabled);
            menu.addItem(&menu_item);
        }
        status_item.setMenu(Some(&menu));
        Ok(())
    }

    fn is_attached(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .status_item
            .is_attached()
    }
}

/// macOS native file dialog bridge backed by `NSOpenPanel` and `NSSavePanel`.
#[derive(Debug, Default, Clone, Copy)]
pub struct MacOsFileDialogBridge;

impl FileDialogBridge for MacOsFileDialogBridge {
    fn open_files(&self, options: &OpenFileOptions) -> Result<Vec<PathBuf>, String> {
        let mtm =
            MainThreadMarker::new().ok_or_else(|| PlatformError::MainThreadRequired.to_string())?;
        let panel = NSOpenPanel::openPanel(mtm);

        if let Some(title) = &options.title {
            panel.setTitle(Some(&NSString::from_str(title)));
        }
        if let Some(dir) = &options.starting_directory {
            let dir_str = dir.to_string_lossy();
            let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&dir_str), true);
            panel.setDirectoryURL(Some(&url));
        }

        panel.setAllowsMultipleSelection(options.allow_multiple);
        panel.setCanChooseDirectories(options.can_choose_directories);
        panel.setCanChooseFiles(true);

        if panel.runModal() != NSModalResponseOK {
            return Ok(Vec::new());
        }

        let urls = panel.URLs();
        let mut paths = Vec::with_capacity(urls.len());
        for url in urls.iter() {
            if let Some(path) = url.path() {
                paths.push(PathBuf::from(path.to_string()));
            }
        }
        Ok(paths)
    }

    fn save_file(&self, options: &SaveFileOptions) -> Result<Option<PathBuf>, String> {
        let mtm =
            MainThreadMarker::new().ok_or_else(|| PlatformError::MainThreadRequired.to_string())?;
        let panel = NSSavePanel::savePanel(mtm);

        if let Some(title) = &options.title {
            panel.setTitle(Some(&NSString::from_str(title)));
        }
        if let Some(dir) = &options.starting_directory {
            let dir_str = dir.to_string_lossy();
            let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&dir_str), true);
            panel.setDirectoryURL(Some(&url));
        }
        if let Some(default_name) = &options.default_name {
            panel.setNameFieldStringValue(&NSString::from_str(default_name));
        }

        if panel.runModal() != NSModalResponseOK {
            return Ok(None);
        }

        let chosen = panel
            .URL()
            .and_then(|url| url.path())
            .map(|path| PathBuf::from(path.to_string()));
        Ok(chosen)
    }
}

/// Native macOS [`PlatformShell`] implementation.
pub struct MacOsPlatformShell {
    tray: MacOsTrayController,
    dialogs: MacOsFileDialogBridge,
}

impl MacOsPlatformShell {
    /// Creates a new macOS platform shell instance.
    pub fn new() -> Self {
        Self {
            tray: MacOsTrayController::new(),
            dialogs: MacOsFileDialogBridge,
        }
    }
}

impl Default for MacOsPlatformShell {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformShell for MacOsPlatformShell {
    fn os_kind(&self) -> OsKind {
        OsKind::MacOs
    }

    fn info(&self) -> PlatformInfo {
        PlatformInfo::for_os(OsKind::MacOs, self.reduce_motion())
    }

    fn chrome_metrics(&self) -> WindowChromeMetrics {
        WindowChromeMetrics::for_os(OsKind::MacOs)
    }

    fn menu_bar_spec(&self) -> MenuBarSpec {
        MenuBarSpec::default_orbyn(OsKind::MacOs)
    }

    fn install_menu_bar(&self, spec: &MenuBarSpec) -> Result<(), PlatformError> {
        let mtm = MainThreadMarker::new().ok_or(PlatformError::MainThreadRequired)?;
        let main_menu =
            NSMenu::initWithTitle(mtm.alloc::<NSMenu>(), &NSString::from_str("MainMenu"));
        main_menu.setAutoenablesItems(false);
        let empty_key = NSString::from_str("");

        for menu_spec in &spec.menus {
            let title = NSString::from_str(&menu_spec.title);
            // SAFETY: Main thread verified via `mtm`; strings are valid and selector is `None`.
            let top_item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    mtm.alloc::<NSMenuItem>(),
                    &title,
                    None,
                    &empty_key,
                )
            };
            let submenu = NSMenu::initWithTitle(mtm.alloc::<NSMenu>(), &title);
            submenu.setAutoenablesItems(false);
            populate_ns_menu(mtm, &submenu, &menu_spec.items);
            top_item.setSubmenu(Some(&submenu));
            main_menu.addItem(&top_item);
        }

        let app = NSApplication::sharedApplication(mtm);
        app.setMainMenu(Some(&main_menu));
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

fn populate_ns_menu(mtm: MainThreadMarker, menu: &NSMenu, items: &[MenuItemSpec]) {
    for item in items {
        match item {
            MenuItemSpec::Separator => {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            MenuItemSpec::Action {
                label,
                shortcut,
                enabled,
                ..
            } => {
                let title = NSString::from_str(label);
                let key_equiv = shortcut
                    .as_deref()
                    .map(extract_macos_key_equivalent)
                    .unwrap_or_default();
                let key = NSString::from_str(&key_equiv);
                // SAFETY: Main thread verified via `mtm`; strings are valid and selector is `None`.
                let ns_item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        mtm.alloc::<NSMenuItem>(),
                        &title,
                        None,
                        &key,
                    )
                };
                ns_item.setEnabled(*enabled);
                menu.addItem(&ns_item);
            }
            MenuItemSpec::Submenu { label, items } => {
                let title = NSString::from_str(label);
                let empty_key = NSString::from_str("");
                // SAFETY: Main thread verified via `mtm`; strings are valid and selector is `None`.
                let ns_item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        mtm.alloc::<NSMenuItem>(),
                        &title,
                        None,
                        &empty_key,
                    )
                };
                let submenu = NSMenu::initWithTitle(mtm.alloc::<NSMenu>(), &title);
                submenu.setAutoenablesItems(false);
                populate_ns_menu(mtm, &submenu, items);
                ns_item.setSubmenu(Some(&submenu));
                menu.addItem(&ns_item);
            }
        }
    }
}

fn extract_macos_key_equivalent(shortcut: &str) -> String {
    let trimmed = shortcut.trim_start_matches(['⌘', '⇧', '⌥', '⌃']);
    if shortcut.contains('⇧') {
        trimmed.to_uppercase()
    } else {
        trimmed.to_lowercase()
    }
}
