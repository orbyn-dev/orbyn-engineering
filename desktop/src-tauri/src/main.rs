#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod activity;
mod app_update;
mod browser;
mod child_env;
mod chrome;
mod computer_overlay;
mod computer_safety;
mod core_process;
mod desktop_coord;
mod desktop_origin;
mod engine_host;
mod folder_picker;
mod image_picker;
mod links;
mod live_pill;
mod menu;
mod person_key;
mod power;
mod presence;
mod quick_launcher;
mod restart_policy;
mod run_page_save;
mod shell_state;
mod snap_overlay;
mod snapshot;
mod system;
#[cfg(test)]
mod testing;
mod voice;
mod window_actions;
mod window_frame;
use core_process::{CoreProcess, ServiceMessage};
use links::ServicePort;
use menu::Zoom;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::WebviewWindowBuilder;
use tauri::{AppHandle, Manager, RunEvent, WebviewWindow, WindowEvent};
use tauri_plugin_deep_link::DeepLinkExt;
struct Core(Mutex<Option<CoreProcess>>);
/// Fences window requests queued by an earlier service process.
#[derive(Default)]
struct ServiceGeneration(AtomicU64);
/// Whether a crashed service is started again by itself, which happens once.
#[derive(Default)]
struct Restarts(Mutex<restart_policy::RestartPolicy>);
struct WaitingLinks(Mutex<Vec<String>>);
pub(crate) fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}
pub(crate) fn core_app_url(app: &AppHandle) -> Option<url::Url> {
    app.state::<Core>()
        .0
        .lock()
        .expect("core slot")
        .as_ref()
        .map(CoreProcess::app_url)
}
pub(crate) fn reveal(app: &AppHandle) {
    if let Some(window) = main_window(app) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}
/// Clear the native maximize overlay before replacing a document without React cleanup.
fn navigate(window: &WebviewWindow, url: url::Url) -> tauri::Result<()> {
    snap_overlay::clear(window);
    window.navigate(url)
}
fn show_restarting(app: &AppHandle) {
    activity::reset_idle(app);
    if let Some(window) = main_window(app)
        && !window_actions::quit::armed(app)
    {
        let _ = navigate(&window, desktop_origin::restarting());
    }
}
/// Starts the service again at a person's request, which also gives the next crash
/// its one automatic restart.
pub(crate) fn restart_service(app: &AppHandle) {
    app.state::<Restarts>()
        .0
        .lock()
        .expect("restart policy")
        .reset();
    let app = app.clone();
    std::thread::spawn(move || launch_core(&app));
}
/// Shows the service log in the file manager. The place is the app's own log folder,
/// never one a caller names.
fn reveal_service_log(app: &AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let log = core_process::service_log(app)?;
    let shown = if log.exists() {
        app.opener().reveal_item_in_dir(&log)
    } else {
        // No service has written one yet, so open the folder that will hold it.
        let folder = log.parent().ok_or("Cannot find the log folder.")?;
        // A link could point anywhere, so it is not opened.
        if std::fs::symlink_metadata(folder).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err("The log folder is a link, so it is not opened.".into());
        }
        app.opener()
            .open_path(folder.to_string_lossy(), None::<&str>)
    };
    shown.map_err(|error| format!("Cannot show the log: {error}."))
}
pub(crate) fn show_service_log(app: &AppHandle) {
    if let Err(message) = reveal_service_log(app) {
        tell_core(
            app,
            serde_json::json!({ "type": "shell_failed", "message": message }),
        );
    }
}
fn show_failure(app: &AppHandle, reason: &str, repeated: bool) {
    activity::reset_idle(app);
    let Some(window) = main_window(app) else {
        return;
    };
    window_actions::quit::replace_document(app, &window, desktop_origin::failed(reason, repeated));
}

fn service_gen(app: &AppHandle) -> u64 {
    app.state::<ServiceGeneration>().0.load(Ordering::SeqCst)
}

/// Replaces any running core, then supplies its address to the stable asset page.
fn launch_core(app: &AppHandle) {
    let Some(generation) = app_update::prepare_service(app) else {
        return;
    };
    if let Some(previous) = app.state::<Core>().0.lock().expect("core slot").take() {
        previous.stop();
    }
    if app.webview_windows().keys().any(|label| label != "main")
        && let Err(error) = close_preview_windows(app)
            .and_then(|()| quick_launcher::destroy_overlay_windows(app))
            .and_then(|()| live_pill::destroy_window(app))
            .and_then(|()| desktop_coord::point_chat::destroy_window(app))
    {
        return show_failure(app, &error, false);
    }
    let watcher = app.clone();
    let messages = app.clone();
    let on_message = move |message: ServiceMessage| {
        if service_gen(&messages) != generation {
            return;
        }
        match message {
            ServiceMessage::CheckAppUpdate => app_update::check(&messages, generation),
            ServiceMessage::DownloadAppUpdate {
                release_id,
                operation,
            } => app_update::download(&messages, generation, release_id, operation),
            ServiceMessage::InstallAppUpdate {
                release_id,
                operation,
            } => app_update::install(&messages, generation, release_id, operation),
            ServiceMessage::ShellAction { action } => menu::on_action(&messages, action),
            ServiceMessage::PreviewWindow { thread_id, tab_id } => {
                let dispatch = messages.clone();
                if let Err(error) = messages.run_on_main_thread(move || {
                    if service_gen(&dispatch) != generation {
                        return;
                    }
                    if let Err(error) = open_preview_window(&dispatch, &thread_id, &tab_id) {
                        tell_core(
                            &dispatch,
                            serde_json::json!({ "type": "shell_failed", "message": error }),
                        );
                    }
                }) {
                    tell_core(
                        &messages,
                        serde_json::json!({ "type": "shell_failed", "message": format!("Cannot open the preview window: {error}.") }),
                    );
                }
            }
            ServiceMessage::Activity(now) => activity::apply(&messages, now),
            ServiceMessage::ComputerOverlayDispatch {
                request_id,
                command,
            } => computer_overlay::answer_dispatch(&messages, request_id, command),
            ServiceMessage::ComputerOverlaySetMode { request_id, mode } => {
                computer_overlay::answer_set_mode(&messages, request_id, mode)
            }
            ServiceMessage::PageCheck {
                request_id,
                url,
                viewport,
                screenshot,
                allowed_ms,
                console_ms,
                metrics,
                probe,
            } => browser::on_request(
                &messages,
                browser::Request {
                    request_id,
                    url,
                    viewport,
                    screenshot,
                    allowed_ms,
                    console_ms,
                    metrics,
                    probe,
                },
            ),
            ServiceMessage::ChooseProjectImage { request_id } => {
                image_picker::choose(&messages, request_id)
            }
            ServiceMessage::PresenceHold {
                request_id,
                hold_id,
                thread_id,
                task_id,
                command_shown,
                command_sha256,
                worker_name,
                task_title,
                truncated,
            } => presence::deliver(
                &messages,
                &request_id,
                presence::Answer::Hold(presence::Hold {
                    hold_id,
                    thread_id,
                    task_id,
                    command_shown,
                    command_sha256,
                    worker_name,
                    task_title,
                    truncated,
                }),
            ),
            ServiceMessage::PresenceReady { request_id } => {
                presence::deliver(&messages, &request_id, presence::Answer::Ready)
            }
            ServiceMessage::PresenceRefused { request_id, code } => {
                presence::deliver(&messages, &request_id, presence::Answer::Refused(code))
            }
        }
    };
    let on_exit = move |reason: String| {
        if !app_update::service_exited(&watcher, generation) {
            return;
        }
        {
            let state = watcher.state::<Core>();
            let mut state = state.0.lock().expect("core slot");
            if service_gen(&watcher) != generation + 1 {
                return;
            }
            state.take();
        }
        activity::reset_idle(&watcher);
        let decision = watcher
            .state::<Restarts>()
            .0
            .lock()
            .expect("restart policy")
            .on_crash(std::time::Instant::now());
        match decision {
            restart_policy::Decision::RestartOnce => {
                show_restarting(&watcher);
                let app = watcher.clone();
                // Not on this thread: starting the service waits for it to be ready.
                std::thread::spawn(move || launch_core(&app));
            }
            restart_policy::Decision::Stop => show_failure(&watcher, &reason, true),
        }
    };
    match CoreProcess::start(app, on_message, on_exit) {
        Ok(core) => {
            let target = core.app_url();
            let superseded = {
                let state = app.state::<Core>();
                let mut slot = state.0.lock().expect("core slot");
                if service_gen(app) != generation {
                    Some(core)
                } else {
                    app.state::<ServicePort>().set(target.port().unwrap_or(0));
                    *slot = Some(core);
                    None
                }
            };
            if let Some(core) = superseded {
                return core.stop();
            }
            power::notify_core_ready();
            if let Some(window) = main_window(app) {
                window_actions::quit::replace_document(
                    app,
                    &window,
                    desktop_origin::application(&target),
                );
            }
            let waiting =
                std::mem::take(&mut *app.state::<WaitingLinks>().0.lock().expect("link queue"));
            for url in waiting {
                tell_core(app, serde_json::json!({ "type": "open_link", "url": url }));
            }
            system::report(app);
        }
        Err(error) if service_gen(app) == generation => show_failure(app, &error, false),
        Err(_) => {}
    }
}

/// The main thread serializes cleanup with pending preview-window creation.
fn close_preview_windows(app: &AppHandle) -> Result<(), String> {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let windows = app.clone();
    app.run_on_main_thread(move || {
        let result = windows
            .webview_windows()
            .into_iter()
            .filter(|(label, _)| label.starts_with("preview-"))
            .try_for_each(|(_, window)| window.destroy())
            .map_err(|error| format!("Cannot close an old preview window: {error}."));
        let _ = sender.send(result);
    })
    .map_err(|error| format!("Cannot close old preview windows: {error}."))?;
    receiver
        .recv()
        .map_err(|_| "Cannot close old preview windows: the main thread stopped.".to_owned())?
}

/// Each preview has one separate window. Reopening it brings that window forward.
fn open_preview_window(app: &AppHandle, thread_id: &str, tab_id: &str) -> Result<(), String> {
    let target = core_app_url(app)
        .and_then(|url| desktop_origin::preview(&url, thread_id, tab_id))
        .ok_or("The preview window could not be opened.")?;
    // Hex encoding makes the two identifiers unambiguous in Tauri window labels.
    let encode = |id: &str| {
        id.bytes()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let label = format!("preview-{}-{}", encode(thread_id), encode(tab_id));
    if let Some(window) = app.get_webview_window(&label) {
        window.show().map_err(|error| error.to_string())?;
        window.unminimize().map_err(|error| error.to_string())?;
        return window.set_focus().map_err(|error| error.to_string());
    }
    let builder = WebviewWindowBuilder::new(app, &label, tauri::WebviewUrl::External(target))
        .title("Preview")
        .inner_size(1000.0, 720.0)
        .min_inner_size(320.0, 240.0);
    links::route_links(builder, app, &label)
        .build()
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Check the current document before handling any of the three startup-only commands.
fn require_startup(window: &WebviewWindow) -> Result<(), String> {
    desktop_origin::require_startup(&window.url().map_err(|error| error.to_string())?)
}

#[tauri::command]
fn restart_core(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_startup(&window)?;
    restart_service(&app);
    Ok(())
}

#[tauri::command]
async fn show_core_log(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_startup(&window)?;
    tauri::async_runtime::spawn_blocking(move || reveal_service_log(&app))
        .await
        .map_err(|error| format!("Cannot show the log: {error}."))?
}

/// Closes the app from the startup document, where there may be no service to ask.
#[tauri::command]
fn quit_core(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    require_startup(&window)?;
    app.exit(0);
    Ok(())
}

pub(crate) fn tell_core(app: &AppHandle, message: serde_json::Value) {
    if let Some(core) = app.state::<Core>().0.lock().expect("core slot").as_ref() {
        core.send(&message);
    }
}

/// Queue links before service startup, taking the queue lock first so launch cannot miss them.
fn open_link(app: &AppHandle, url: String) {
    reveal(app);
    let waiting = app.state::<WaitingLinks>();
    let state = app.state::<Core>();
    links::deliver_or_queue_link(&waiting.0, &state.0, url, |core, url| {
        core.send(&serde_json::json!({ "type": "open_link", "url": url }));
    });
}

fn open_window(app: &AppHandle) -> tauri::Result<()> {
    let mut config = app
        .config()
        .app
        .windows
        .first()
        .cloned()
        .ok_or(tauri::Error::WindowNotFound)?;
    config.url = tauri::WebviewUrl::External(desktop_origin::startup());
    let builder = WebviewWindowBuilder::from_config(app, &config)?
        .on_page_load(window_actions::quit::page_load);
    let builder = links::route_links(builder, app, &config.label);
    // One title bar: the web bar, with the native title bar merged into it and the traffic lights over it.
    #[cfg(target_os = "macos")]
    let builder = match chrome::frame_for(std::env::consts::OS) {
        chrome::Frame::Unified { x, y } => builder
            .transparent(true)
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .traffic_light_position(tauri::LogicalPosition::new(x, y)),
        // Only Windows draws the web controls, but the match must name every frame.
        chrome::Frame::Native | chrome::Frame::Drawn => builder,
    };
    // On Windows the web bar draws Minimize, Maximize and Close too, so the window has no native frame.
    #[cfg(target_os = "windows")]
    let builder = match chrome::frame_for(std::env::consts::OS) {
        chrome::Frame::Drawn => builder.decorations(false).shadow(true),
        chrome::Frame::Unified { .. } | chrome::Frame::Native => builder,
    };
    let window = builder.build()?;
    chrome::apply_window_effects(&window);
    // The Menu button runs its items through `window_frame::window_menu_run`; accelerators with a hidden menu are NOT observed.
    #[cfg(target_os = "windows")]
    let _ = window.hide_menu();
    shell_state::load(app);
    let zoom = *app.state::<Zoom>().0.lock().expect("zoom");
    window.set_zoom(zoom)?;
    #[cfg(windows)]
    snap_overlay::install(&window);
    Ok(())
}

fn install_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Orbyn Engineering", true, None::<&str>)?;
    let launcher_id = "open-quick-launcher";
    let launcher = MenuItem::with_id(app, launcher_id, "Open quick launcher", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &launcher, &quit])?;
    let mut tray = TrayIconBuilder::with_id(activity::TRAY)
        .tooltip("Orbyn — idle")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                let app = tray.app_handle().clone();
                let _ = tray.app_handle().run_on_main_thread(move || {
                    quick_launcher::toggle_menubar_popover(&app, Some(rect));
                });
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => reveal(app),
            "open-quick-launcher" => {
                let handle = app.clone();
                let _ =
                    app.run_on_main_thread(move || quick_launcher::open_quick_launcher(&handle));
            }
            "quit" => app.exit(0),
            _ => {}
        });
    // The one-colour mark, never the colour app icon (Engineer Designs, "Menu bar and tray mark").
    // macOS: a template image, so the menu bar tints it for light, dark and a selected bar.
    #[cfg(target_os = "macos")]
    {
        tray = tray
            .icon(tray_mark(tauri::Theme::Light))
            .icon_as_template(true);
    }
    // Elsewhere: Windows reads the taskbar's `SystemUsesLightTheme` (falling back to `"main"`), Linux follows `"main"`.
    #[cfg(not(target_os = "macos"))]
    {
        tray = tray.icon(tray_mark(current_theme(app, None)));
    }
    tray.build(app)?;
    Ok(())
}

fn tray_mark(theme: tauri::Theme) -> tauri::image::Image<'static> {
    match theme {
        tauri::Theme::Dark => tauri::include_image!("icons/tray-template-white@2x.png"),
        _ => tauri::include_image!("icons/tray-template@2x.png"),
    }
}

/// Resolves the non-macOS tray icon theme (Windows taskbar setting first, then `"main"`).
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn current_theme(app: &AppHandle, fallback: Option<tauri::Theme>) -> tauri::Theme {
    let fallback = fallback.or_else(|| main_window(app).and_then(|w| w.theme().ok()));
    chrome::resolve_tray_theme(chrome::taskbar_theme(), fallback)
}

#[cfg(not(target_os = "macos"))]
fn sync_tray(app: &AppHandle, theme: tauri::Theme) {
    if let Some(tray) = app.tray_by_id(activity::TRAY) {
        let _ = tray.set_icon(Some(tray_mark(theme)));
    }
}

fn main() {
    let app = tauri::Builder::default()
        .register_uri_scheme_protocol("orbyn-startup", |_context, request| {
            let valid = request.uri().path() == "/index.html";
            tauri::http::Response::builder()
                .status(if valid { 200 } else { 404 })
                .header("Content-Type", "text/html; charset=utf-8")
                .header("Cache-Control", "no-store")
                .header("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src ipc: http://ipc.localhost; base-uri 'none'; frame-ancestors 'none'")
                .body(if valid { chrome::startup_document_html(chrome::frame_for(std::env::consts::OS) == chrome::Frame::Drawn) } else { Vec::new() })
                .expect("static startup response")
        })
        // First, so a second launch hands over before it starts anything.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _| {
            reveal(app);
            // Elsewhere the plugin passes these to the deep link handler.
            #[cfg(target_os = "macos")]
            for url in links::links_in(&_args) {
                open_link(app, url);
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        // The frame is chosen in `chrome`; a saved decoration state must not bring the native one back.
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::all()
                        - tauri_plugin_window_state::StateFlags::DECORATIONS,
                )
                // Persist only the main window so transient overlays, previews and check windows never grow window-state.json.
                .with_filter(|label| label == "main")
                .build(),
        )
        .manage(Core(Mutex::new(None)))
        .manage(presence::Presence::default())
        .manage(snapshot::SnapShot::default())
        .manage(quick_launcher::QuickLauncher::default())
        .manage(Restarts::default())
        .manage(ServiceGeneration::default())
        .manage(app_update::Updates::default())
        .manage(WaitingLinks(Mutex::new(Vec::new())))
        .manage(ServicePort::default())
        .manage(run_page_save::SavedRunPages::default())
        .manage(Zoom::default())
        .manage(activity::KeepAwake::default())
        .manage(menu::QuitItem::default())
        .manage(menu::CodeMenuItems::default())
        .manage(window_actions::quit::Guard::default())
        .manage(computer_overlay::DesktopDrawingOverlay::default())
        .manage(computer_safety::ComputerSafety::default())
        .manage(voice::DesktopVoiceState::default())
        .manage(live_pill::LivePill::default())
        .manage(desktop_coord::ShortcutCoordinator::default())
        .manage(desktop_coord::point_chat::PanelOwner::default())
        .manage(desktop_coord::AudioArbiter::default())
        .menu(menu::build)
        .on_menu_event(menu::on_event)
        .invoke_handler(tauri::generate_handler![restart_core, show_core_log, quit_core, window_actions::quit::code_quit_guard, window_actions::quit::resolve_code_reload, menu::set_code_menu_state, presence::crew_presence, person_key::person_key, folder_picker::pick_folder, folder_picker::pick_local_file, run_page_save::save_run_page, run_page_save::reveal_saved_run_page, snapshot::snapshot_state, snapshot::snapshot_configure, snapshot::snapshot_capture, snapshot::snapshot_take, snapshot::snapshot_discard, snapshot::snapshot_setup, desktop_coord::point_chat::point_chat_panel, desktop_coord::point_chat::point_chat_action, quick_launcher::quick_launcher_state, quick_launcher::quick_launcher_configure, quick_launcher::quick_launcher_setup, quick_launcher::quick_launcher_open, quick_launcher::quick_launcher_hide, quick_launcher::menubar_action, window_frame::window_menu_run, window_frame::window_set_maximize_rect, chrome::window_set_theme, computer_overlay::computer_overlay_dispatch, computer_overlay::computer_overlay_clear, computer_overlay::computer_overlay_set_mode, computer_overlay::computer_overlay_state, computer_safety::computer_safety_start, computer_safety::computer_safety_configure, computer_safety::computer_safety_stop, computer_safety::computer_safety_status, computer_safety::computer_safety_panic_stop, computer_safety::computer_permissions_status, computer_safety::computer_permissions_open_pane, computer_safety::computer_permissions_start_poll, computer_safety::computer_permissions_stop_poll, computer_safety::open_computer_use_grant_companion, computer_safety::close_computer_use_grant_companion, computer_safety::computer_use_tcc_status, computer_safety::computer_preview_acquire, computer_safety::computer_preview_release, computer_safety::computer_preview_status, voice::voice_status, voice::voice_start, voice::voice_stop, voice::voice_cancel, voice::voice_configure_hotkey, voice::voice_list_models, voice::voice_live_capture_start, voice::voice_live_capture_set_muted, voice::voice_live_capture_set_speaking, voice::voice_live_capture_stop, live_pill::live_pill_show, live_pill::live_pill_hide, live_pill::live_pill_toggle, live_pill::live_pill_set_bounds, live_pill::live_pill_state, live_pill::live_pill_sync, live_pill::live_pill_action])
        .setup(|app| {
            core_process::startup_phase("setup-started");
            let handle = app.handle().clone();
            open_window(&handle)?;
            core_process::startup_phase("window-ready");
            install_tray(&handle)?;
            core_process::startup_phase("tray-ready");
            handle.state::<quick_launcher::QuickLauncher>().apply_shortcut(&handle);
            let links = handle.clone();
            app.deep_link().on_open_url(move |event| {
                for url in event.urls() {
                    open_link(&links, url.to_string());
                }
            });
            // Register configured schemes on portable copies without overriding user handlers.
            #[cfg(windows)]
            let _ = app.deep_link().register_all();
            if let Ok(Some(urls)) = app.deep_link().get_current() {
                for url in urls {
                    open_link(&handle, url.to_string());
                }
            }
            // Report power state, then launch Core (which owns update-check scheduling).
            power::start(&handle);
            std::thread::spawn(move || launch_core(&handle));
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // Closing keeps agents running; Quit in the tray stops them.
            WindowEvent::CloseRequested { api, .. } if window_actions::hide_on_close(window.label()) || matches!(window.label(), quick_launcher::MENUBAR_WINDOW | quick_launcher::LAUNCHER_WINDOW) => {
                api.prevent_close();
                quick_launcher::hide_window(window.app_handle(), window.label());
            }
            WindowEvent::Focused(false) if matches!(window.label(), quick_launcher::MENUBAR_WINDOW | quick_launcher::LAUNCHER_WINDOW) => {
                if window.label() == quick_launcher::MENUBAR_WINDOW { window.app_handle().state::<quick_launcher::QuickLauncher>().note_menubar_blur(); }
                quick_launcher::hide_window(window.app_handle(), window.label());
            }
            WindowEvent::Moved(pos) if window.label() == live_pill::LIVE_PILL_WINDOW => {
                let s = window.scale_factor().ok().filter(|v| *v > 0.0).unwrap_or(1.0);
                live_pill::on_window_moved(window.app_handle(), f64::from(pos.x) / s, f64::from(pos.y) / s);
            }
            WindowEvent::Destroyed => {
                if window.label() == live_pill::LIVE_PILL_WINDOW { live_pill::on_window_destroyed(window.app_handle()); }
                window.app_handle().state::<Zoom>().1.lock().expect("viewer zoom").forget(window.label());
            }
            // Re-sync the tray mark on theme changes (Windows checks taskbar theme first, Linux uses `"main"`).
            #[cfg(not(target_os = "macos"))]
            WindowEvent::ThemeChanged(theme) if window.label() == "main" => sync_tray(window.app_handle(), current_theme(window.app_handle(), Some(*theme))),
            // A permission is granted in System Settings, away from this window.
            WindowEvent::Focused(true) if window.label() == "main" => computer_safety::on_focus(window.app_handle()),
            WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) if window.label() == "main" => window_actions::drop::dispatch(window.app_handle(), paths),
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("build Tauri application");

    app.run(|app, event| match event {
        RunEvent::ExitRequested {
            code: None | Some(0),
            api,
            ..
        } => window_actions::quit::intercept(app, api),
        RunEvent::Exit => {
            live_pill::shutdown(app);
            voice::shutdown(app);
            computer_safety::shutdown(app);
            app_update::shutdown(app);
            browser::shutdown();
            app.state::<activity::KeepAwake>().set(false);
            if let Some(core) = app.state::<Core>().0.lock().expect("core slot").take() {
                core.stop_on_exit();
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => reveal(app),
        _ => {}
    });
}
