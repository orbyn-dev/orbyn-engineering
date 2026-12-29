//! The native menu bar. Items that act on the window are handled here; the rest go
//! to the service as commands, the same ones the app's keys run. `Cmd+W`, `Cmd+N` and
//! the like belong to the page, which has its own rules for them, so no item takes them.

mod code_menu;
mod point_and_chat;
pub(crate) use point_and_chat::sync_point_and_chat;

use crate::core_process::ShellAction;
use crate::window_actions::{self, Target, ViewerZoom};
// `generate_handler!` resolves commands through these generated macros at this module's path.
#[allow(unused_imports)]
pub use code_menu::{
    __cmd__set_code_menu_state, __tauri_command_name_set_code_menu_state, CodeMenuItems,
    apply_code_menu_state, set_code_menu_state,
};
use std::sync::Mutex;

/// The line under the version in the native About panel. The holder matches LICENSE; the text lives here only.
#[cfg(target_os = "macos")]
const ABOUT_COPYRIGHT: &str = "© 2026 Anh Dang";
// The native About panel is built only in the macOS app submenu, so the import is gated with it.
#[cfg(target_os = "macos")]
use tauri::menu::AboutMetadata;
use tauri::menu::{
    Menu, MenuBuilder, MenuEvent, MenuItem, PredefinedMenuItem, Submenu, SubmenuBuilder,
};
use tauri::{AppHandle, Manager, WebviewWindow};

const ZOOM_MIN: f64 = 0.5;
const ZOOM_MAX: f64 = 3.0;
const ZOOM_STEP: f64 = 0.1;

/// The window's zoom, kept with its size and place.
#[derive(Default)]
pub struct Zoom(pub Mutex<f64>, pub Mutex<ViewerZoom>);

pub fn next_zoom(current: f64, step: f64) -> f64 {
    let value = (current + step).clamp(ZOOM_MIN, ZOOM_MAX);
    (value * 100.0).round() / 100.0
}

fn focused_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.webview_windows()
        .into_values()
        .find(|window| window.is_focused().unwrap_or(false))
}

fn set_zoom(app: &AppHandle, window: &WebviewWindow, value: f64) {
    let _ = window.set_zoom(value);
    if window.label() == "main" {
        *app.state::<Zoom>().0.lock().expect("zoom") = value;
        crate::shell_state::save(app);
    } else {
        app.state::<Zoom>()
            .1
            .lock()
            .expect("viewer zoom")
            .set(window.label(), value);
    }
}

fn step_zoom(app: &AppHandle, window: &WebviewWindow, step: f64) {
    let current = if window.label() == "main" {
        *app.state::<Zoom>().0.lock().expect("zoom")
    } else {
        app.state::<Zoom>()
            .1
            .lock()
            .expect("viewer zoom")
            .get(window.label())
    };
    set_zoom(app, window, next_zoom(current, step));
}

/// Pastes the clipboard's text, so a page sees typing and no formatting comes along.
/// The text is encoded as a JSON string, which is a safe script literal.
fn paste_as_text(window: &WebviewWindow, text: Option<String>) {
    let Some(text) = text.and_then(|text| serde_json::to_string(&text).ok()) else {
        return;
    };
    let _ = window.eval(format!("document.execCommand('insertText', false, {text})"));
}

#[cfg(target_os = "macos")]
fn speech(start: bool) {
    use objc2::sel;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::MainThreadMarker;
    // Menu events arrive on the main thread.
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main);
    let action = if start {
        sel!(startSpeaking:)
    } else {
        sel!(stopSpeaking:)
    };
    // SAFETY: nil target and sender follow the responder chain, as a menu item does.
    unsafe { app.sendAction_to_from(action, None, None) };
}

/// A window asking for what its keys can't reach through the menu, like the keypad.
pub fn on_action(app: &AppHandle, action: ShellAction) {
    match action {
        ShellAction::ZoomIn | ShellAction::ZoomOut | ShellAction::ZoomReset => {
            let Some(window) = focused_window(app) else {
                return;
            };
            match action {
                ShellAction::ZoomIn => step_zoom(app, &window, ZOOM_STEP),
                ShellAction::ZoomOut => step_zoom(app, &window, -ZOOM_STEP),
                _ => set_zoom(app, &window, 1.0),
            }
        }
        ShellAction::InstallCli
        | ShellAction::RemoveCli
        | ShellAction::OpenAccessibilitySettings
        | ShellAction::OpenScreenRecordingSettings => crate::system::on_action(app, action),
        ShellAction::Quit => app.exit(0),
        ShellAction::RestartService => crate::restart_service(app),
        ShellAction::ShowLog => crate::show_service_log(app),
    }
}

/// The app menu's Quit item, whose `Cmd+Q` follows the quit confirmation setting.
#[derive(Default)]
pub struct QuitItem(pub Mutex<Option<MenuItem<tauri::Wry>>>);

pub fn set_quit_confirmation(app: &AppHandle, mode: crate::core_process::QuitConfirmation) {
    if let Some(item) = app
        .state::<QuitItem>()
        .0
        .lock()
        .expect("quit item")
        .as_ref()
    {
        let _ = item.set_accelerator(mode.accelerator());
    }
}

pub fn on_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref();
    if id == point_and_chat::ID {
        crate::snapshot::shortcut::request(app);
        return;
    }
    if id == "quit" {
        app.exit(0);
        return;
    }
    run(app, id);
}

/// Runs one menu item by id, for the native menu and the web Menu button.
pub fn run(app: &AppHandle, id: &str) {
    let focused = focused_window(app);
    let window = match window_actions::target(id, focused.as_ref().map(|window| window.label())) {
        Target::MainCommand(command) => {
            crate::reveal(app);
            crate::tell_core(
                app,
                serde_json::json!({ "type": "menu_command", "command": command }),
            );
            return;
        }
        Target::Window(_) => {
            let Some(window) = focused else { return };
            window
        }
        Target::Responder => {
            #[cfg(target_os = "macos")]
            speech(id == "speech-start");
            return;
        }
        Target::None => return,
    };
    match id {
        "reload" => window_actions::quit::request_reload(app, &window, false),
        "force-reload" => window_actions::quit::request_reload(app, &window, true),
        #[cfg(any(debug_assertions, feature = "devtools"))]
        "devtools" => {
            if window.is_devtools_open() {
                window.close_devtools();
            } else {
                window.open_devtools();
            }
        }
        "zoom-in" => step_zoom(app, &window, ZOOM_STEP),
        "zoom-out" => step_zoom(app, &window, -ZOOM_STEP),
        "zoom-reset" => set_zoom(app, &window, 1.0),
        "paste-text" => {
            use tauri_plugin_clipboard_manager::ClipboardExt;
            paste_as_text(&window, app.clipboard().read_text().ok());
        }
        "close-window" => {
            let _ = window.close();
        }
        _ => {}
    }
}

/// One line of a menu, as data: the tests compare what each platform declares, and `realize`
/// turns it into the native item. The accelerators are the ones the page does not take.
#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Item {
        id: &'static str,
        label: &'static str,
        keys: Option<&'static str>,
    },
    Separator,
    Sub(&'static str, Vec<Entry>),
    /// The system's own items, named by what they are.
    System(&'static str),
}

const fn item_at(id: &'static str, label: &'static str, keys: Option<&'static str>) -> Entry {
    Entry::Item { id, label, keys }
}

/// The platform whose menu is declared; `Os::CURRENT` is the one this build runs on.
// `Mac` is only built on macOS; the tests declare both bars on every OS.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Os {
    Mac,
    Other,
}

impl Os {
    const CURRENT: Os = if cfg!(target_os = "macos") {
        Os::Mac
    } else {
        Os::Other
    };
}

fn app_entries() -> Vec<Entry> {
    vec![
        Entry::System("about"),
        item_at("check-updates", "Check for Updates...", None),
        Entry::Separator,
        item_at("settings", "Settings...", Some("CmdOrCtrl+,")),
        Entry::Separator,
        Entry::System("services"),
        Entry::Separator,
        Entry::System("hide"),
        Entry::System("hide_others"),
        Entry::System("show_all"),
        Entry::Separator,
        // Its own item rather than the predefined one, so `Cmd+Q` can move to the page.
        item_at("quit", "Quit Orbyn Engineering", Some("Cmd+Q")),
    ]
}

fn file_entries(os: Os) -> Vec<Entry> {
    let reveal_label = if os == Os::Mac {
        "Reveal in Finder"
    } else {
        "Reveal in File Explorer"
    };
    let mut entries = vec![
        item_at("new-thread", "New Thread", None),
        item_at("ide-open-folder", "Open Folder...", None),
        Entry::Separator,
        item_at("ide-save", "Save", None),
        item_at("ide-save-all", "Save All", None),
        item_at("ide-close-tab", "Close Tab", None),
        item_at("ide-reveal", reveal_label, None),
    ];
    if os == Os::Mac {
        entries.insert(1, item_at(point_and_chat::ID, "Point and Chat", None));
    }
    if os == Os::Other {
        entries.push(Entry::Separator);
        entries.push(item_at("settings", "Settings...", Some("CmdOrCtrl+,")));
        entries.push(item_at("check-updates", "Check for Updates...", None));
    }
    entries.push(Entry::Separator);
    entries.push(item_at("close-window", "Close Window", None));
    entries
}

fn edit_entries(os: Os) -> Vec<Entry> {
    let mut entries = vec![
        Entry::System("undo"),
        Entry::System("redo"),
        Entry::Separator,
        Entry::System("cut"),
        Entry::System("copy"),
        Entry::System("paste"),
        item_at("paste-text", "Paste as Text", Some("CmdOrCtrl+Shift+V")),
        Entry::Separator,
        Entry::System("select_all"),
        Entry::Separator,
        item_at("ide-find", "Find", None),
        item_at("ide-replace", "Replace", None),
    ];
    if os == Os::Mac {
        entries.push(Entry::Separator);
        entries.push(Entry::Sub(
            "Speech",
            vec![
                item_at("speech-start", "Start Speaking", None),
                item_at("speech-stop", "Stop Speaking", None),
            ],
        ));
    }
    entries
}

fn view_entries(os: Os, devtools: bool) -> Vec<Entry> {
    let mut entries = vec![
        item_at("toggle-sidebar", "Toggle Sidebar", None),
        item_at("toggle-focus", "Toggle Focus View", None),
        item_at("palette", "Command Palette", None),
        Entry::Separator,
        item_at("ide-toggle-explorer", "Toggle Explorer", None),
        item_at("ide-toggle-terminal", "Toggle Terminal", None),
        item_at("ide-toggle-chat", "Toggle Chat", None),
        item_at("ide-split-editor", "Split Editor", None),
        Entry::Separator,
        item_at("nav-back", "Back", Some("CmdOrCtrl+[")),
        item_at("nav-forward", "Forward", Some("CmdOrCtrl+]")),
        Entry::Separator,
        item_at("reload", "Reload", Some("CmdOrCtrl+R")),
        item_at("force-reload", "Force Reload", Some("CmdOrCtrl+Shift+R")),
    ];
    if devtools {
        let keys = if os == Os::Mac {
            "Alt+Cmd+I"
        } else {
            "Ctrl+Shift+I"
        };
        entries.push(item_at("devtools", "Toggle Developer Tools", Some(keys)));
    }
    entries.extend([
        Entry::Separator,
        item_at("zoom-reset", "Actual Size", Some("CmdOrCtrl+0")),
        item_at("zoom-in", "Zoom In", Some("CmdOrCtrl+=")),
        item_at("zoom-out", "Zoom Out", Some("CmdOrCtrl+-")),
        Entry::Separator,
        Entry::System("fullscreen"),
    ]);
    entries
}

fn go_entries() -> Vec<Entry> {
    vec![
        item_at("ide-go-to-file", "Go to File...", None),
        item_at("ide-go-to-line", "Go to Line...", None),
    ]
}

fn window_entries() -> Vec<Entry> {
    vec![Entry::System("minimize"), Entry::System("maximize")]
}

/// The whole bar: `(title, entries)` per top-level menu, in order.
fn bar(os: Os, devtools: bool) -> Vec<(&'static str, Vec<Entry>)> {
    let mut bar = Vec::new();
    if os == Os::Mac {
        bar.push(("Orbyn Engineering", app_entries()));
    }
    bar.push(("File", file_entries(os)));
    bar.push(("Edit", edit_entries(os)));
    bar.push(("View", view_entries(os, devtools)));
    bar.push(("Go", go_entries()));
    bar.push(("Window", window_entries()));
    bar
}

const DEVTOOLS: bool = cfg!(any(debug_assertions, feature = "devtools"));

/// Builds one submenu from its entries. Mac-only system items are no-ops elsewhere, where
/// `bar` never declares them.
fn realize(app: &AppHandle, title: &str, entries: &[Entry]) -> tauri::Result<Submenu<tauri::Wry>> {
    let mut menu = SubmenuBuilder::new(app, title);
    for entry in entries {
        menu = match entry {
            Entry::Separator => menu.separator(),
            Entry::Item { id, label, keys } => {
                let made =
                    MenuItem::with_id(app, id, label, code_menu::initial_enabled(id), *keys)?;
                if *id == "quit"
                    && let Some(slot) = app.try_state::<QuitItem>()
                {
                    *slot.0.lock().expect("quit item") = Some(made.clone());
                }
                if *id == point_and_chat::ID {
                    point_and_chat::register(app, &made);
                }
                code_menu::register(app, id, &made);
                menu.item(&made)
            }
            Entry::Sub(name, inner) => menu.item(&realize(app, name, inner)?),
            Entry::System(name) => match *name {
                "undo" => menu.undo(),
                "redo" => menu.redo(),
                "cut" => menu.cut(),
                "copy" => menu.copy(),
                "paste" => menu.paste(),
                "select_all" => menu.select_all(),
                "fullscreen" => menu.item(&PredefinedMenuItem::fullscreen(app, None)?),
                "minimize" => menu.minimize(),
                "maximize" => menu.maximize(),
                #[cfg(target_os = "macos")]
                "about" => menu.about(Some(AboutMetadata {
                    name: Some(app.package_info().name.clone()),
                    version: Some(app.package_info().version.to_string()),
                    // The mark, the name, the version and one copyright line; Licences and orbyn.dev live in Settings > About.
                    icon: Some(tauri::include_image!("icons/icon.png")),
                    copyright: Some(ABOUT_COPYRIGHT.into()),
                    ..AboutMetadata::default()
                })),
                #[cfg(target_os = "macos")]
                "services" => menu.services(),
                #[cfg(target_os = "macos")]
                "hide" => menu.hide(),
                #[cfg(target_os = "macos")]
                "hide_others" => menu.hide_others(),
                #[cfg(target_os = "macos")]
                "show_all" => menu.show_all(),
                _ => menu,
            },
        };
    }
    menu.build()
}

pub fn build(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let mut submenus = Vec::new();
    for (title, entries) in bar(Os::CURRENT, DEVTOOLS) {
        submenus.push(realize(app, title, &entries)?);
    }
    let refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = submenus
        .iter()
        .map(|submenu| submenu as &dyn tauri::menu::IsMenuItem<tauri::Wry>)
        .collect();
    MenuBuilder::new(app).items(&refs).build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_stays_in_range_and_keeps_round_steps() {
        assert_eq!(next_zoom(1.0, ZOOM_STEP), 1.1);
        assert_eq!(next_zoom(1.1, -ZOOM_STEP), 1.0);
        assert_eq!(next_zoom(3.0, ZOOM_STEP), ZOOM_MAX);
        assert_eq!(next_zoom(0.5, -ZOOM_STEP), ZOOM_MIN);
    }

    /// One line per entry, `Menu > id | label | accelerator` (`-` for none), `Menu > -` for a
    /// separator and `Menu > [system] name` for the system's own items.
    fn lines(os: Os, devtools: bool) -> Vec<String> {
        fn walk(path: &str, entries: &[Entry], out: &mut Vec<String>) {
            for entry in entries {
                match entry {
                    Entry::Separator => out.push(format!("{path} > -")),
                    Entry::Item { id, label, keys } => {
                        out.push(format!("{path} > {id} | {label} | {}", keys.unwrap_or("-")))
                    }
                    Entry::System(name) => out.push(format!("{path} > [system] {name}")),
                    Entry::Sub(name, inner) => walk(&format!("{path} > {name}"), inner, out),
                }
            }
        }
        let mut out = Vec::new();
        for (title, entries) in bar(os, devtools) {
            walk(title, &entries, &mut out);
        }
        out
    }

    #[test]
    fn a_build_without_devtools_drops_only_that_item() {
        for os in [Os::Other, Os::Mac] {
            let with_devtools = lines(os, true);
            assert!(
                with_devtools
                    .iter()
                    .any(|line| line.contains("> devtools |")),
                "{os:?} should declare devtools when enabled"
            );
            let expected: Vec<String> = with_devtools
                .into_iter()
                .filter(|line| !line.contains("> devtools |"))
                .collect();
            assert_eq!(lines(os, false), expected);
        }
    }

    #[test]
    fn item_ids_are_unique_per_menu_so_a_click_runs_one_thing() {
        for os in [Os::Mac, Os::Other] {
            let mut seen = std::collections::HashSet::new();
            fn ids(entries: &[Entry], out: &mut Vec<&'static str>) {
                for entry in entries {
                    match entry {
                        Entry::Item { id, .. } => out.push(id),
                        Entry::Sub(_, inner) => ids(inner, out),
                        _ => {}
                    }
                }
            }
            let mut all = Vec::new();
            for (_, entries) in bar(os, true) {
                ids(&entries, &mut all);
            }
            for id in all {
                assert!(seen.insert(id), "{os:?} declares {id} twice");
            }
        }
    }

    #[test]
    fn focus_view_follows_sidebar_without_a_second_accelerator() {
        for os in [Os::Mac, Os::Other] {
            let entries = lines(os, false);
            assert!(entries.windows(3).any(|items| {
                items[0] == "View > toggle-sidebar | Toggle Sidebar | -"
                    && items[1] == "View > toggle-focus | Toggle Focus View | -"
                    && items[2] == "View > palette | Command Palette | -"
            }));
        }
    }

    #[test]
    fn view_menu_declares_back_and_forward_navigation_items() {
        for os in [Os::Mac, Os::Other] {
            let entries = lines(os, false);
            assert!(
                entries
                    .iter()
                    .any(|line| line == "View > nav-back | Back | CmdOrCtrl+["),
                "{os:?} should declare Back in View menu"
            );
            assert!(
                entries
                    .iter()
                    .any(|line| line == "View > nav-forward | Forward | CmdOrCtrl+]"),
                "{os:?} should declare Forward in View menu"
            );
        }
    }

    #[test]
    fn code_mode_items_live_in_file_edit_view_and_go_with_platform_reveal_labels() {
        for os in [Os::Mac, Os::Other] {
            let entries = lines(os, false);
            let reveal = if os == Os::Mac {
                "File > ide-reveal | Reveal in Finder | -"
            } else {
                "File > ide-reveal | Reveal in File Explorer | -"
            };
            for expected in [
                "File > ide-open-folder | Open Folder... | -",
                "File > ide-save | Save | -",
                "File > ide-save-all | Save All | -",
                "File > ide-close-tab | Close Tab | -",
                reveal,
                "Edit > ide-find | Find | -",
                "Edit > ide-replace | Replace | -",
                "View > ide-toggle-explorer | Toggle Explorer | -",
                "View > ide-toggle-terminal | Toggle Terminal | -",
                "View > ide-toggle-chat | Toggle Chat | -",
                "View > ide-split-editor | Split Editor | -",
                "Go > ide-go-to-file | Go to File... | -",
                "Go > ide-go-to-line | Go to Line... | -",
            ] {
                assert!(entries.iter().any(|l| l == expected), "{os:?}: {expected}");
            }
        }
    }
}
