//! Orbyn Native desktop entrypoint — boots a real GPUI window, attaches to or supervises
//! `orbynd`, and renders the Phase 0 shell.

mod shell;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::{
    App, AppContext, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, point, px, size,
};
use orbyn_native_client::OrbyndSupervisor;
use orbyn_native_platform::{PlatformInfo, WindowBackdrop};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::OrbynThemeContext;
use tracing_subscriber::EnvFilter;

use crate::shell::OrbynShellView;

fn default_service_file_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(explicit) = std::env::var("ORBYN_SERVICE_FILE")
        && !explicit.trim().is_empty()
    {
        candidates.push(PathBuf::from(explicit));
    }
    if let Ok(data_dir) = std::env::var("ORBYN_DATA_DIR")
        && !data_dir.trim().is_empty()
    {
        candidates.push(PathBuf::from(data_dir).join("service.json"));
    }

    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        let base = PathBuf::from(home).join("Library/Application Support");
        candidates.push(base.join("Orbyn/service.json"));
        candidates.push(base.join("orbyn/service.json"));
    }

    #[cfg(target_os = "windows")]
    if let Ok(local_appdata) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_appdata)
                .join("Orbyn")
                .join("service.json"),
        );
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            candidates.push(PathBuf::from(xdg).join("orbyn/service.json"));
        }
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(PathBuf::from(home).join(".local/share/orbyn/service.json"));
        }
    }

    candidates
}

fn discover_or_spawn_orbynd() -> Result<OrbyndSupervisor, String> {
    for path in default_service_file_candidates() {
        if path.is_file() {
            match OrbyndSupervisor::attach_service_file(&path) {
                Ok(supervisor) => return Ok(supervisor),
                Err(err) => {
                    tracing::warn!(path = %path.display(), %err, "ignoring unreadable service.json");
                }
            }
        }
    }

    if let Ok(bin) = std::env::var("ORBYND_BIN")
        && !bin.trim().is_empty()
    {
        return OrbyndSupervisor::spawn(&PathBuf::from(bin), &["serve"])
            .map_err(|err| format!("failed to spawn orbynd: {err}"));
    }

    Err("No running orbynd service.json found. Start orbynd or set ORBYND_BIN / ORBYN_SERVICE_FILE, then click Reconnect.".into())
}

fn window_background(platform: &PlatformInfo) -> WindowBackgroundAppearance {
    match platform.default_backdrop {
        WindowBackdrop::MacOsVibrancy => WindowBackgroundAppearance::Blurred,
        WindowBackdrop::WindowsMica => WindowBackgroundAppearance::Blurred,
        WindowBackdrop::Solid => WindowBackgroundAppearance::Opaque,
    }
}

fn main() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("orbyn-native-io")
            .build()
            .expect("create tokio runtime"),
    );

    let supervisor_slot: Arc<Mutex<Option<OrbyndSupervisor>>> = Arc::new(Mutex::new(None));
    let shutdown_slot = Arc::clone(&supervisor_slot);
    let platform = PlatformInfo::current();

    gpui_platform::application().run(move |cx: &mut App| {
        OrbynThemeContext::install(cx, ThemeMode::Dark);

        cx.on_app_quit({
            let shutdown_slot = Arc::clone(&shutdown_slot);
            move |_cx| {
                if let Ok(mut guard) = shutdown_slot.lock()
                    && let Some(mut sup) = guard.take()
                {
                    sup.shutdown();
                }
                async {}
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1080.0), px(720.0)), cx);
        let titlebar = TitlebarOptions {
            title: Some("Orbyn Native".into()),
            appears_transparent: true,
            traffic_light_position: if platform.uses_leading_traffic_lights {
                Some(point(px(14.0), px(14.0)))
            } else {
                None
            },
        };

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(titlebar),
            window_background: window_background(&platform),
            ..Default::default()
        };

        let runtime = Arc::clone(&runtime);
        let supervisor_slot = Arc::clone(&supervisor_slot);
        let platform_for_view = platform.clone();

        cx.open_window(options, move |_window, cx| {
            cx.new(|cx| OrbynShellView::new(runtime, supervisor_slot, platform_for_view, cx))
        })
        .detach();

        cx.activate(true);
    });
}
