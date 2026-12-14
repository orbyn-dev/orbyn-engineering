//! OS-native platform abstractions for Orbyn Native (backdrop, window chrome,
//! menu bar, reduced motion preference, system tray popover, and native file dialogs).

pub mod chrome;
pub mod dialog;
pub mod error;
pub mod fallback;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod menu;
pub mod motion;
pub mod shell;
pub mod tray;
#[cfg(target_os = "windows")]
pub mod windows;

pub use chrome::{BackdropMaterial, OsKind, PlatformInfo, WindowBackdrop, WindowChromeMetrics};
pub use dialog::{
    FileDialogBridge, FileFilter, NoopFileDialogBridge, OpenFileOptions, SaveFileOptions,
};
pub use error::PlatformError;
pub use fallback::FallbackPlatformShell;
#[cfg(target_os = "macos")]
pub use macos::{MacOsFileDialogBridge, MacOsPlatformShell, MacOsTrayController};
pub use menu::{MenuBarSpec, MenuItemSpec, MenuSpec};
pub use motion::{detect_reduce_motion, os_prefers_reduce_motion};
pub use shell::{PlatformShell, create_platform_shell};
pub use tray::{
    NoopTrayBridge, NoopTrayController, TrayBridge, TrayController, TrayMenuItem,
    TrayPopoverAnchor, TrayPopoverState, TrayStatus,
};
#[cfg(target_os = "windows")]
pub use windows::{WindowsFileDialogBridge, WindowsPlatformShell, WindowsTrayController};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_platform_info_matches_host_target_os() {
        let info = PlatformInfo::current();

        #[cfg(target_os = "macos")]
        {
            assert_eq!(info.os_name, "macos");
            assert_eq!(info.shortcut_modifier, "⌘");
            assert!(info.uses_leading_traffic_lights);
            assert_eq!(info.default_backdrop, WindowBackdrop::MacOsVibrancy);
            assert_eq!(info.format_shortcut("K"), "⌘K");
            assert!((info.titlebar_leading_inset_px() - 76.0).abs() < f32::EPSILON);
            assert!((info.titlebar_height_px() - 38.0).abs() < f32::EPSILON);
            assert_eq!(
                info.chrome_metrics(),
                WindowChromeMetrics::for_os(OsKind::MacOs)
            );
        }

        #[cfg(target_os = "windows")]
        {
            assert_eq!(info.os_name, "windows");
            assert_eq!(info.shortcut_modifier, "Ctrl");
            assert!(!info.uses_leading_traffic_lights);
            assert_eq!(info.default_backdrop, WindowBackdrop::WindowsMica);
            assert_eq!(info.format_shortcut("K"), "Ctrl+K");
            assert!((info.titlebar_height_px() - 40.0).abs() < f32::EPSILON);
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            assert_eq!(info.shortcut_modifier, "Ctrl");
            assert!(!info.uses_leading_traffic_lights);
            assert_eq!(info.default_backdrop, WindowBackdrop::Solid);
            assert_eq!(info.format_shortcut("K"), "Ctrl+K");
            assert!((info.titlebar_height_px() - 40.0).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn chrome_metrics_match_canonical_os_specs() {
        let mac = WindowChromeMetrics::for_os(OsKind::MacOs);
        assert!((mac.titlebar_height_px - 38.0).abs() < f32::EPSILON);
        assert!((mac.leading_inset_px - 76.0).abs() < f32::EPSILON);
        assert!((mac.trailing_caption_width_px - 0.0).abs() < f32::EPSILON);
        assert_eq!(mac.backdrop, BackdropMaterial::MacOsVibrancySidebar);
        assert_eq!(mac.shortcut_glyph, "⌘");
        assert!(mac.uses_native_menu_bar);

        let win = WindowChromeMetrics::for_os(OsKind::Windows);
        assert!((win.titlebar_height_px - 40.0).abs() < f32::EPSILON);
        assert!((win.leading_inset_px - 12.0).abs() < f32::EPSILON);
        assert!((win.trailing_caption_width_px - 138.0).abs() < f32::EPSILON);
        assert_eq!(win.backdrop, BackdropMaterial::WindowsMica);
        assert_eq!(win.shortcut_glyph, "Ctrl");
        assert!(!win.uses_native_menu_bar);

        let linux = WindowChromeMetrics::for_os(OsKind::Linux);
        assert!((linux.titlebar_height_px - 40.0).abs() < f32::EPSILON);
        assert!((linux.leading_inset_px - 12.0).abs() < f32::EPSILON);
        assert!((linux.trailing_caption_width_px - 0.0).abs() < f32::EPSILON);
        assert_eq!(linux.backdrop, BackdropMaterial::Solid);
        assert_eq!(linux.shortcut_glyph, "Ctrl");
        assert!(!linux.uses_native_menu_bar);

        let other = WindowChromeMetrics::for_os(OsKind::Other);
        assert_eq!(other, linux);
    }

    #[test]
    fn default_orbyn_menu_bar_spec_matches_os_conventions() {
        let expected_titles = ["Orbyn", "File", "Edit", "View", "Window", "Help"];

        let mac_bar = MenuBarSpec::default_orbyn(OsKind::MacOs);
        let mac_titles: Vec<&str> = mac_bar.menus.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(mac_titles, expected_titles);
        assert!(mac_bar.menus.iter().any(|menu| {
            menu.items.iter().any(|item| {
                matches!(
                    item,
                    MenuItemSpec::Action {
                        id,
                        shortcut: Some(shortcut),
                        enabled: true,
                        ..
                    } if id == "view.command_palette" && shortcut == "⌘K"
                )
            })
        }));

        let win_bar = MenuBarSpec::default_orbyn(OsKind::Windows);
        let win_titles: Vec<&str> = win_bar.menus.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(win_titles, expected_titles);
        assert!(win_bar.menus.iter().any(|menu| {
            menu.items.iter().any(|item| {
                matches!(
                    item,
                    MenuItemSpec::Action {
                        id,
                        shortcut: Some(shortcut),
                        enabled: true,
                        ..
                    } if id == "view.command_palette" && shortcut == "Ctrl+K"
                )
            })
        }));
    }

    #[test]
    fn noop_tray_controller_state_machine_is_deterministic() {
        let controller = NoopTrayController::new();
        assert!(!controller.is_attached());
        assert_eq!(controller.popover_state(), TrayPopoverState::Closed);

        let anchor = TrayPopoverAnchor {
            x: 1200.0,
            y: 28.0,
            width: 32.0,
            height: 22.0,
        };
        let opened = controller.show_popover(Some(anchor));
        assert_eq!(
            opened,
            Ok(TrayPopoverState::Open {
                anchor: Some(anchor)
            })
        );
        assert_eq!(
            controller.popover_state(),
            TrayPopoverState::Open {
                anchor: Some(anchor)
            }
        );

        let closed = controller.toggle_popover();
        assert_eq!(closed, Ok(TrayPopoverState::Closed));
        assert_eq!(controller.popover_state(), TrayPopoverState::Closed);

        let reopened = controller.toggle_popover();
        assert_eq!(
            reopened,
            Ok(TrayPopoverState::Open {
                anchor: Some(anchor)
            })
        );

        let hidden = controller.hide_popover();
        assert_eq!(hidden, Ok(TrayPopoverState::Closed));

        assert!(controller.set_status(TrayStatus::NeedsAttention).is_ok());
        assert_eq!(controller.status(), TrayStatus::NeedsAttention);

        assert!(controller.set_tooltip("Orbyn — 1 approval waiting").is_ok());
        assert_eq!(controller.tooltip(), "Orbyn — 1 approval waiting");

        let items = vec![
            TrayMenuItem {
                id: "tray.open".to_owned(),
                label: "Open Orbyn".to_owned(),
                enabled: true,
            },
            TrayMenuItem {
                id: "tray.quit".to_owned(),
                label: "Quit".to_owned(),
                enabled: true,
            },
        ];
        assert_eq!(controller.set_menu_items(&items), Ok(()));
        assert_eq!(controller.menu_items(), items);
    }

    #[test]
    fn noop_bridges_succeed_without_side_effects() {
        let tray = NoopTrayBridge;
        assert!(tray.set_status(TrayStatus::Working).is_ok());
        assert!(tray.set_tooltip("Orbyn Native").is_ok());

        let dialogs = NoopFileDialogBridge;
        assert_eq!(dialogs.open_files(&OpenFileOptions::default()), Ok(vec![]));
        assert_eq!(dialogs.save_file(&SaveFileOptions::default()), Ok(None));
    }

    #[test]
    fn backdrop_labels_and_mappings_are_consistent() {
        for backdrop in [
            WindowBackdrop::MacOsVibrancy,
            WindowBackdrop::WindowsMica,
            WindowBackdrop::Solid,
        ] {
            assert!(!backdrop.label().is_empty());
        }

        assert_eq!(
            BackdropMaterial::MacOsVibrancySidebar.to_window_backdrop(),
            WindowBackdrop::MacOsVibrancy
        );
        assert_eq!(
            BackdropMaterial::WindowsMica.to_window_backdrop(),
            WindowBackdrop::WindowsMica
        );
        assert_eq!(
            BackdropMaterial::WindowsAcrylic.to_window_backdrop(),
            WindowBackdrop::WindowsMica
        );
        assert_eq!(
            BackdropMaterial::Solid.to_window_backdrop(),
            WindowBackdrop::Solid
        );
        for material in [
            BackdropMaterial::MacOsVibrancySidebar,
            BackdropMaterial::WindowsMica,
            BackdropMaterial::WindowsAcrylic,
            BackdropMaterial::Solid,
        ] {
            assert!(!material.label().is_empty());
        }
    }

    #[test]
    fn reduce_motion_env_parser_handles_truthy_falsy_and_unknown() {
        use crate::motion::parse_reduce_motion_env;

        for truthy in ["1", "true", "TRUE", " yes "] {
            assert_eq!(parse_reduce_motion_env(truthy), Some(true));
        }
        for falsy in ["0", "false", "FALSE", " no "] {
            assert_eq!(parse_reduce_motion_env(falsy), Some(false));
        }
        for unknown in ["", "auto", "maybe"] {
            assert_eq!(parse_reduce_motion_env(unknown), None);
        }
    }

    #[test]
    fn fallback_platform_shell_provides_complete_contract() {
        let shell = FallbackPlatformShell::new(OsKind::Linux);
        assert_eq!(shell.os_kind(), OsKind::Linux);
        assert_eq!(
            shell.chrome_metrics(),
            WindowChromeMetrics::for_os(OsKind::Linux)
        );
        assert_eq!(shell.menu_bar_spec().menus.len(), 6);
        assert_eq!(shell.install_menu_bar(&shell.menu_bar_spec()), Ok(()));
        assert!(!shell.tray().is_attached());
        assert_eq!(
            shell.file_dialogs().open_files(&OpenFileOptions::default()),
            Ok(vec![])
        );
    }

    #[test]
    fn create_platform_shell_works_on_current_host_and_guards_main_thread() {
        let shell = create_platform_shell();
        assert_eq!(shell.os_kind(), OsKind::current());
        assert_eq!(shell.chrome_metrics(), WindowChromeMetrics::current());
        assert_eq!(shell.menu_bar_spec().menus.len(), 6);

        // Exercises live OS accessibility API (e.g. NSWorkspace on macOS) without crashing.
        let _reduce_motion = shell.reduce_motion();
        let _os_reduce_motion = os_prefers_reduce_motion();
        let info = shell.info();
        assert_eq!(info.chrome_metrics(), WindowChromeMetrics::current());

        // Worker threads on macOS must cleanly return MainThreadRequired without panicking.
        #[cfg(target_os = "macos")]
        {
            let result = std::thread::spawn(|| {
                let worker_shell = create_platform_shell();
                let menu_err = worker_shell.install_menu_bar(&worker_shell.menu_bar_spec());
                let tray_err = worker_shell.tray().show_popover(None);
                let dialog_err = worker_shell
                    .file_dialogs()
                    .open_files(&OpenFileOptions::default());
                (menu_err, tray_err, dialog_err)
            })
            .join();

            let Ok((menu_err, tray_err, dialog_err)) = result else {
                panic!("worker thread must not panic when calling macOS shell APIs");
            };
            assert_eq!(menu_err, Err(PlatformError::MainThreadRequired));
            assert_eq!(tray_err, Err(PlatformError::MainThreadRequired));
            assert!(dialog_err.is_err());
        }
    }
}
