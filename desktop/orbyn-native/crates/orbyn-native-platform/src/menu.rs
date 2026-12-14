//! Declarative native application menu bar specifications.

use serde::{Deserialize, Serialize};

use crate::chrome::OsKind;

/// Single entry inside a native application menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuItemSpec {
    /// Actionable menu item with an optional keyboard shortcut label.
    Action {
        id: String,
        label: String,
        shortcut: Option<String>,
        enabled: bool,
    },
    /// Horizontal visual divider between menu groups.
    Separator,
    /// Nested submenu containing child items.
    Submenu {
        label: String,
        items: Vec<MenuItemSpec>,
    },
}

impl MenuItemSpec {
    /// Convenience constructor for an enabled actionable menu item.
    pub fn action(
        id: impl Into<String>,
        label: impl Into<String>,
        shortcut: Option<String>,
    ) -> Self {
        Self::Action {
            id: id.into(),
            label: label.into(),
            shortcut,
            enabled: true,
        }
    }
}

/// Top-level menu pull-down in an application menu bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuSpec {
    pub title: String,
    pub items: Vec<MenuItemSpec>,
}

/// Full native menu bar specification for Orbyn Native.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuBarSpec {
    pub menus: Vec<MenuSpec>,
}

impl MenuBarSpec {
    /// Builds the canonical Orbyn Native menu bar tailored for the target OS.
    pub fn default_orbyn(os: OsKind) -> Self {
        let shortcut = |key: &str| Some(format_os_shortcut(os, key));

        Self {
            menus: vec![
                MenuSpec {
                    title: "Orbyn".to_owned(),
                    items: vec![
                        MenuItemSpec::action("app.about", "About Orbyn", None),
                        MenuItemSpec::Separator,
                        MenuItemSpec::action("app.settings", "Settings...", shortcut(",")),
                        MenuItemSpec::Separator,
                        MenuItemSpec::action("app.hide", "Hide Orbyn", shortcut("H")),
                        MenuItemSpec::action("app.quit", "Quit Orbyn", shortcut("Q")),
                    ],
                },
                MenuSpec {
                    title: "File".to_owned(),
                    items: vec![
                        MenuItemSpec::action("file.new_session", "New Session", shortcut("N")),
                        MenuItemSpec::action(
                            "file.open_workspace",
                            "Open Workspace...",
                            shortcut("O"),
                        ),
                        MenuItemSpec::Separator,
                        MenuItemSpec::action(
                            "file.export_transcript",
                            "Export Transcript...",
                            shortcut("S"),
                        ),
                        MenuItemSpec::Separator,
                        MenuItemSpec::action("file.close_window", "Close Window", shortcut("W")),
                    ],
                },
                MenuSpec {
                    title: "Edit".to_owned(),
                    items: vec![
                        MenuItemSpec::action("edit.undo", "Undo", shortcut("Z")),
                        MenuItemSpec::action(
                            "edit.redo",
                            "Redo",
                            Some(match os {
                                OsKind::MacOs => "⇧⌘Z".to_owned(),
                                OsKind::Windows | OsKind::Linux | OsKind::Other => {
                                    "Ctrl+Y".to_owned()
                                }
                            }),
                        ),
                        MenuItemSpec::Separator,
                        MenuItemSpec::action("edit.cut", "Cut", shortcut("X")),
                        MenuItemSpec::action("edit.copy", "Copy", shortcut("C")),
                        MenuItemSpec::action("edit.paste", "Paste", shortcut("V")),
                        MenuItemSpec::action("edit.select_all", "Select All", shortcut("A")),
                    ],
                },
                MenuSpec {
                    title: "View".to_owned(),
                    items: vec![
                        MenuItemSpec::action(
                            "view.command_palette",
                            "Command Palette",
                            shortcut("K"),
                        ),
                        MenuItemSpec::action(
                            "view.toggle_sidebar",
                            "Toggle Sidebar",
                            shortcut("B"),
                        ),
                        MenuItemSpec::Separator,
                        MenuItemSpec::action("view.zoom_in", "Zoom In", shortcut("+")),
                        MenuItemSpec::action("view.zoom_out", "Zoom Out", shortcut("-")),
                        MenuItemSpec::action("view.reset_zoom", "Actual Size", shortcut("0")),
                    ],
                },
                MenuSpec {
                    title: "Window".to_owned(),
                    items: vec![
                        MenuItemSpec::action("window.minimize", "Minimize", shortcut("M")),
                        MenuItemSpec::action("window.zoom", "Zoom", None),
                        MenuItemSpec::Separator,
                        MenuItemSpec::action(
                            "window.bring_all_to_front",
                            "Bring All to Front",
                            None,
                        ),
                    ],
                },
                MenuSpec {
                    title: "Help".to_owned(),
                    items: vec![
                        MenuItemSpec::action("help.docs", "Orbyn Documentation", None),
                        MenuItemSpec::action("help.shortcuts", "Keyboard Shortcuts", shortcut("/")),
                        MenuItemSpec::Separator,
                        MenuItemSpec::action("help.report_issue", "Report an Issue...", None),
                    ],
                },
            ],
        }
    }
}

fn format_os_shortcut(os: OsKind, key: &str) -> String {
    match os {
        OsKind::MacOs => format!("⌘{key}"),
        OsKind::Windows | OsKind::Linux | OsKind::Other => format!("Ctrl+{key}"),
    }
}
