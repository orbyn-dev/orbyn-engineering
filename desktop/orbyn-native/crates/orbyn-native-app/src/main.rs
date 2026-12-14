#![forbid(unsafe_code)]
//! Orbyn Native desktop entrypoint — handles headless CLI flags (`--version`, `--smoke-exit`,
//! `--help`) before initializing Tokio/GPUI, and otherwise boots the unified native GPUI shell.

use std::sync::{Arc, Mutex};

use gpui::{
    App, AppContext, Bounds, KeyBinding, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, point, px, size,
};
use orbyn_native_app::cli::{
    CliCommand, help_text, parse_cli_args, run_smoke_exit, version_string,
};
use orbyn_native_app::shell::{DismissOverlay, OrbynShellView, ToggleCommandPalette};
use orbyn_native_client::OrbyndSupervisor;
use orbyn_native_platform::{BackdropMaterial, create_platform_shell};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::OrbynThemeContext;
use tracing_subscriber::EnvFilter;

fn window_background(material: BackdropMaterial) -> WindowBackgroundAppearance {
    match material {
        BackdropMaterial::MacOsVibrancySidebar
        | BackdropMaterial::WindowsMica
        | BackdropMaterial::WindowsAcrylic => WindowBackgroundAppearance::Blurred,
        BackdropMaterial::Solid => WindowBackgroundAppearance::Opaque,
    }
}

fn main() {
    match parse_cli_args(std::env::args().skip(1)) {
        Ok(CliCommand::Version) => {
            println!("{}", version_string());
            return;
        }
        Ok(CliCommand::SmokeExit) => {
            let summary = run_smoke_exit();
            match serde_json::to_string(&summary) {
                Ok(json) => {
                    println!("{json}");
                    return;
                }
                Err(err) => {
                    eprintln!("failed to serialize smoke summary: {err}");
                    std::process::exit(1);
                }
            }
        }
        Ok(CliCommand::Help) => {
            println!("{}", help_text());
            return;
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
        Ok(CliCommand::Run) => {}
    }

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("orbyn-native-io")
        .build()
    {
        Ok(rt) => Arc::new(rt),
        Err(err) => {
            eprintln!("failed to initialize tokio runtime: {err}");
            std::process::exit(1);
        }
    };

    let supervisor_slot: Arc<Mutex<Option<OrbyndSupervisor>>> = Arc::new(Mutex::new(None));
    let shutdown_slot = Arc::clone(&supervisor_slot);

    gpui_platform::application()
        .with_assets(orbyn_native_app::assets::OrbynAssets)
        .run(move |cx: &mut App| {
            let _ = orbyn_native_app::assets::load_embedded_fonts(cx);
            let platform = create_platform_shell();
            let info = platform.info();
            let metrics = platform.chrome_metrics();
            let reduce_motion = platform.reduce_motion();

            cx.set_global(OrbynThemeContext::with_reduce_motion(
                ThemeMode::Light,
                reduce_motion,
            ));

            cx.bind_keys([
                KeyBinding::new("cmd-k", ToggleCommandPalette, Some("OrbynShell")),
                KeyBinding::new("ctrl-k", ToggleCommandPalette, Some("OrbynShell")),
                KeyBinding::new("escape", DismissOverlay, Some("OrbynShell")),
            ]);

            if let Err(err) = platform.install_menu_bar(&platform.menu_bar_spec()) {
                tracing::debug!(%err, "native menu bar installation skipped");
            }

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

            let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
            let titlebar = TitlebarOptions {
                title: Some("Orbyn Native".into()),
                appears_transparent: true,
                traffic_light_position: if info.uses_leading_traffic_lights {
                    Some(point(px(14.0), px(12.0)))
                } else {
                    None
                },
            };

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(titlebar),
                window_background: window_background(metrics.backdrop),
                ..Default::default()
            };

            let runtime = Arc::clone(&runtime);
            let supervisor_slot = Arc::clone(&supervisor_slot);

            cx.open_window(options, move |window, cx| {
                let view = cx.new(|cx| OrbynShellView::new(runtime, supervisor_slot, platform, cx));
                let handle = view.read(cx).focus_handle().clone();
                window.focus(&handle, cx);
                view
            })
            .detach();

            cx.activate(true);
        });
}
