#![forbid(unsafe_code)]
//! Real Metal off-screen screenshot capture harness for Orbyn Native GPUI views.
//!
//! Run on macOS with:
//! `cargo test --manifest-path desktop/orbyn-native/Cargo.toml --features visual-capture --test visual_snapshots -- --nocapture`

#[cfg(not(all(feature = "visual-capture", target_os = "macos")))]
fn main() {
    if std::env::args().any(|arg| arg == "--list") {
        println!("visual_snapshots: test");
    }
}

#[cfg(all(feature = "visual-capture", target_os = "macos"))]
fn main() {
    if std::env::args().any(|arg| arg == "--list") {
        println!("visual_snapshots: test");
        return;
    }
    macos_capture::run_all_captures();
}

#[cfg(all(feature = "visual-capture", target_os = "macos"))]
mod macos_capture {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use gpui::{AnyWindowHandle, AppContext, Entity, VisualTestAppContext, px, size};
    use image::RgbaImage;
    use orbyn_native_app::assets::{OrbynAssets, load_embedded_fonts};
    use orbyn_native_app::shell::{AppRoute, OrbynShellView};
    use orbyn_native_client::OrbyndSupervisor;
    use orbyn_native_platform::create_platform_shell;
    use orbyn_native_theme::ThemeMode;
    use orbyn_native_ui::OrbynThemeContext;

    const WINDOW_WIDTH: f32 = 1280.0;
    const WINDOW_HEIGHT: f32 = 820.0;
    const MIN_PNG_BYTES: u64 = 10 * 1024;
    const MIN_DISTINCT_RGB_COLORS: usize = 11;

    fn output_dir() -> PathBuf {
        std::env::var_os("ORBYN_SCREENSHOT_DIR")
            .filter(|val| !val.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("orbyn-native-visual-snapshots"))
    }

    fn verify_and_save(image: &RgbaImage, path: &Path, label: &str) {
        let (width, height) = image.dimensions();
        assert!(
            width >= WINDOW_WIDTH as u32 && height >= WINDOW_HEIGHT as u32,
            "{label}: expected dimensions >= {}x{}, got {width}x{height}",
            WINDOW_WIDTH as u32,
            WINDOW_HEIGHT as u32
        );

        let mut distinct_rgb: HashSet<(u8, u8, u8)> = HashSet::new();
        let mut min_luma = u16::MAX;
        let mut max_luma = 0u16;

        for pixel in image.pixels() {
            let [r, g, b, _a] = pixel.0;
            if distinct_rgb.len() <= 256 {
                distinct_rgb.insert((r, g, b));
            }
            let luma = u16::from(r) + u16::from(g) + u16::from(b);
            min_luma = min_luma.min(luma);
            max_luma = max_luma.max(luma);
        }

        assert!(
            distinct_rgb.len() >= MIN_DISTINCT_RGB_COLORS,
            "{label}: expected > 10 distinct RGB colors, got {}",
            distinct_rgb.len()
        );
        assert!(
            max_luma > min_luma,
            "{label}: expected non-zero pixel variance, got uniform luma {min_luma}"
        );

        image.save(path).unwrap_or_else(|err| {
            panic!("{label}: failed to save PNG to {}: {err}", path.display())
        });

        let metadata = std::fs::metadata(path).unwrap_or_else(|err| {
            panic!(
                "{label}: failed to stat saved PNG {}: {err}",
                path.display()
            )
        });
        assert!(
            metadata.len() > MIN_PNG_BYTES,
            "{label}: expected PNG size > {MIN_PNG_BYTES} bytes, got {} bytes at {}",
            metadata.len(),
            path.display()
        );

        println!(
            "captured {label}: {} ({width}x{height}, {} bytes, >={} distinct RGB colors, luma range {min_luma}..={max_luma})",
            path.display(),
            metadata.len(),
            distinct_rgb.len()
        );
    }

    fn capture_view(
        cx: &mut VisualTestAppContext,
        window_handle: AnyWindowHandle,
        shell: &Entity<OrbynShellView>,
        route: AppRoute,
        theme: ThemeMode,
        out_path: &Path,
        label: &str,
    ) {
        cx.update(|app| {
            shell.update(app, |view, view_cx| {
                view.apply_theme_mode(theme, view_cx);
                view.state.navigate(route);
                view_cx.notify();
            });
        });
        cx.run_until_parked();

        // Draw twice so any layout/font/theme observer invalidation settles before readback.
        for _ in 0..2 {
            cx.update_window(window_handle, |_, window, app| {
                window.refresh();
                let _ = window.draw(app);
            })
            .unwrap_or_else(|err| panic!("{label}: window draw failed: {err}"));
            cx.run_until_parked();
        }

        let screenshot = cx
            .capture_screenshot(window_handle)
            .unwrap_or_else(|err| panic!("{label}: capture_screenshot failed: {err}"));

        verify_and_save(&screenshot, out_path, label);
    }

    pub fn run_all_captures() {
        let out_dir = output_dir();
        std::fs::create_dir_all(&out_dir).unwrap_or_else(|err| {
            panic!(
                "failed to create screenshot output dir {}: {err}",
                out_dir.display()
            )
        });

        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("orbyn-visual-snapshot")
                .build()
                .expect("failed to build tokio runtime"),
        );
        let supervisor_slot: Arc<Mutex<Option<OrbyndSupervisor>>> = Arc::new(Mutex::new(None));

        {
            let mut cx = VisualTestAppContext::with_asset_source(
                gpui_platform::current_platform(false),
                Arc::new(OrbynAssets),
            );

            cx.update(|app| {
                let loaded_fonts =
                    load_embedded_fonts(app).expect("load_embedded_fonts should succeed");
                println!("embedded fonts registered: {loaded_fonts}");
                app.set_global(OrbynThemeContext::with_reduce_motion(
                    ThemeMode::Light,
                    true,
                ));
            });

            let shell_slot: Arc<Mutex<Option<Entity<OrbynShellView>>>> = Arc::new(Mutex::new(None));
            let shell_slot_init = Arc::clone(&shell_slot);
            let runtime_init = Arc::clone(&runtime);
            let supervisor_init = Arc::clone(&supervisor_slot);

            let window_handle = cx
                .open_offscreen_window(
                    size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)),
                    move |window, app| {
                        let platform = create_platform_shell();
                        let view = app.new(|view_cx| {
                            OrbynShellView::new(runtime_init, supervisor_init, platform, view_cx)
                        });
                        let handle = view.read(app).focus_handle().clone();
                        window.focus(&handle, app);
                        *shell_slot_init.lock().expect("lock shell slot") = Some(view.clone());
                        view
                    },
                )
                .expect("failed to open offscreen GPUI window");

            let shell = shell_slot
                .lock()
                .expect("lock shell slot")
                .clone()
                .expect("shell entity must be initialized");

            let any_window: AnyWindowHandle = window_handle.into();

            let captures = [
                (
                    "main-workspace-light.png",
                    AppRoute::Thread,
                    ThemeMode::Light,
                ),
                ("main-workspace-dark.png", AppRoute::Thread, ThemeMode::Dark),
                ("main-workspace-dim.png", AppRoute::Thread, ThemeMode::Dim),
                ("crew-hub.png", AppRoute::Crew, ThemeMode::Light),
                ("workbench.png", AppRoute::Workbench, ThemeMode::Light),
                (
                    "secondary-settings.png",
                    AppRoute::Settings,
                    ThemeMode::Light,
                ),
                ("prs-issues.png", AppRoute::PrsIssues, ThemeMode::Light),
            ];

            for (filename, route, theme) in captures {
                let path = out_dir.join(filename);
                capture_view(&mut cx, any_window, &shell, route, theme, &path, filename);
            }
        }

        // Drop the Tokio runtime after `cx` and `OrbynShellView` are torn down so background
        // daemon discovery tasks cannot race with supervisor shutdown.
        drop(runtime);

        if let Ok(mut guard) = supervisor_slot.lock()
            && let Some(mut sup) = guard.take()
        {
            sup.shutdown();
        }
    }
}
