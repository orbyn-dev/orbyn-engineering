//! Native menu ownership, independent of the platform event loop.

pub mod drop;
pub mod quit;

#[derive(Debug, PartialEq)]
pub enum Target<'a> {
    MainCommand(&'static str),
    Window(&'a str),
    Responder,
    None,
}

pub fn target<'a>(id: &str, focused: Option<&'a str>) -> Target<'a> {
    match id {
        "settings" => Target::MainCommand("settings.open"),
        "new-thread" => Target::MainCommand("chat.new"),
        "check-updates" => Target::MainCommand("updates.check"),
        "toggle-sidebar" => Target::MainCommand("sidebar.toggle"),
        // A viewer has no chat panes. Never reveal and change a background chat.
        "toggle-focus" if focused == Some("main") => Target::MainCommand("focus.toggle"),
        "palette" => Target::MainCommand("commandPalette.toggle"),
        "nav-back" => Target::MainCommand("navigation.back"),
        "nav-forward" => Target::MainCommand("navigation.forward"),
        "ide-open-folder" => Target::MainCommand("ide.openFolder"),
        "ide-save" => Target::MainCommand("ide.save"),
        "ide-save-all" => Target::MainCommand("ide.saveAll"),
        "ide-close-tab" => Target::MainCommand("ide.closeTab"),
        "ide-reveal" => Target::MainCommand("ide.reveal"),
        "ide-find" => Target::MainCommand("ide.find"),
        "ide-replace" => Target::MainCommand("ide.replace"),
        "ide-toggle-explorer" => Target::MainCommand("ide.toggleExplorer"),
        "ide-toggle-terminal" => Target::MainCommand("ide.toggleTerminal"),
        "ide-toggle-chat" => Target::MainCommand("ide.toggleChat"),
        "ide-split-editor" => Target::MainCommand("ide.splitEditor"),
        "ide-go-to-file" => Target::MainCommand("ide.goToFile"),
        "ide-go-to-line" => Target::MainCommand("ide.goToLine"),
        "speech-start" | "speech-stop" => Target::Responder,
        #[cfg(any(debug_assertions, feature = "devtools"))]
        "devtools" => focused.map_or(Target::None, Target::Window),
        "reload" | "force-reload" | "zoom-in" | "zoom-out" | "zoom-reset" | "paste-text"
        | "close-window" => focused.map_or(Target::None, Target::Window),
        _ => Target::None,
    }
}

/// The main window stays alive for the tray and service; viewers close normally.
pub fn hide_on_close(label: &str) -> bool {
    label == "main"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_actions_never_fall_back_to_an_unfocused_main() {
        for action in [
            "close-window",
            "reload",
            "force-reload",
            "zoom-in",
            "zoom-out",
            "zoom-reset",
            "paste-text",
        ] {
            assert_eq!(
                target(action, Some("preview-61-62")),
                Target::Window("preview-61-62")
            );
            assert_eq!(target(action, Some("main")), Target::Window("main"));
            assert_eq!(target(action, None), Target::None);
        }
    }

    #[test]
    fn focus_view_only_changes_the_foreground_chat_window() {
        assert_eq!(
            target("toggle-focus", Some("main")),
            Target::MainCommand("focus.toggle")
        );
        assert_eq!(target("toggle-focus", Some("preview-61-62")), Target::None);
        assert_eq!(target("toggle-focus", None), Target::None);
    }

    #[test]
    fn devtools_require_debug_or_an_explicit_tester_build() {
        let enabled = cfg!(any(debug_assertions, feature = "devtools"));
        for label in ["main", "preview-61-62"] {
            assert_eq!(
                target("devtools", Some(label)),
                if enabled {
                    Target::Window(label)
                } else {
                    Target::None
                },
            );
        }
        assert_eq!(target("devtools", None), Target::None);
    }
    #[test]
    fn global_commands_belong_to_main_even_with_a_viewer_or_no_focus() {
        for focused in [Some("preview-61-62"), Some("main"), None] {
            for (id, command) in [
                ("settings", "settings.open"),
                ("new-thread", "chat.new"),
                ("check-updates", "updates.check"),
                ("toggle-sidebar", "sidebar.toggle"),
                ("palette", "commandPalette.toggle"),
                ("nav-back", "navigation.back"),
                ("nav-forward", "navigation.forward"),
                ("ide-open-folder", "ide.openFolder"),
                ("ide-save", "ide.save"),
                ("ide-save-all", "ide.saveAll"),
                ("ide-close-tab", "ide.closeTab"),
                ("ide-reveal", "ide.reveal"),
                ("ide-find", "ide.find"),
                ("ide-replace", "ide.replace"),
                ("ide-toggle-explorer", "ide.toggleExplorer"),
                ("ide-toggle-terminal", "ide.toggleTerminal"),
                ("ide-toggle-chat", "ide.toggleChat"),
                ("ide-split-editor", "ide.splitEditor"),
                ("ide-go-to-file", "ide.goToFile"),
                ("ide-go-to-line", "ide.goToLine"),
            ] {
                assert_eq!(target(id, focused), Target::MainCommand(command));
            }
            assert_eq!(target("speech-start", focused), Target::Responder);
            assert_eq!(target("unknown", focused), Target::None);
        }
    }

    #[test]
    fn closing_a_viewer_does_not_take_the_main_hide_policy() {
        assert!(hide_on_close("main"));
        assert!(!hide_on_close("preview-61-62"));
    }
}

/// Only the main window persists zoom. Viewer state ends when that viewer closes.
#[derive(Default)]
pub struct ViewerZoom(std::collections::HashMap<String, f64>);

impl ViewerZoom {
    pub fn get(&self, label: &str) -> f64 {
        self.0.get(label).copied().unwrap_or(1.0)
    }

    pub fn set(&mut self, label: &str, value: f64) {
        self.0.insert(label.to_owned(), value);
    }

    pub fn forget(&mut self, label: &str) {
        self.0.remove(label);
    }
}

#[cfg(test)]
mod zoom_tests {
    use super::*;

    #[test]
    fn viewers_have_independent_transient_zoom() {
        let mut zoom = ViewerZoom::default();
        zoom.set("preview-a", 1.2);
        assert_eq!(zoom.get("preview-a"), 1.2);
        assert_eq!(zoom.get("preview-b"), 1.0);
        zoom.forget("preview-a");
        assert_eq!(zoom.get("preview-a"), 1.0);
    }
}
