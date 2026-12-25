//! Shell integration events, actions and status.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::ide::{IdeOpenFileRequest, IdeSelectionHandoff, IdeStatus};

wire! {
/// What the desktop shell tells the windows. A link or menu item only ever moves
/// the UI; nothing here can start work.
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShellEvent {
    /// Go to this route, a `#/...` address.
    Navigate { href: String },
    /// Run this keybinding command, as if its keys were pressed.
    Command { command: String },
    /// `ShellStatus` has changed.
    Changed,
    /// Data the service answers from its last known value has changed, so a window
    /// showing it reads it again. `what` names the data: `pulls`, `pull:<project>:<number>`,
    /// `models:<engine>`, `workspace`, `updates`, and so on. A window ignores a name it
    /// does not show.
    DataChanged { what: String },
    /// Something a window asked for could not be done.
    Failed { message: String },
    /// Show this preview tab, which the service opened for a web link from another app.
    ShowPreview { thread_id: String, tab_id: String },
    /// A thread's event log gained an event a window may need while it is not looking
    /// at that thread. It names the thread and the new `seq`; the window reads the log
    /// itself when it follows it. No event content travels here.
    ThreadEvent {
        thread_id: String,
        #[ts(type = "number")]
        seq: i64,
    },
    /// ADE ↔ IDE mode or dock state changed.
    IdeModeChanged { status: IdeStatus },
    /// The service asked the IDE shell to open a file location.
    IdeOpenFile { request: IdeOpenFileRequest },
    /// The IDE handed off a code selection or diagnostic to ADE.
    IdeSelectionHandoff { handoff: IdeSelectionHandoff },
}
}

wire_enum! {
/// What a window may ask the desktop shell to do. The list is closed: no path, URL
/// or command comes through here.
pub enum ShellAction {
    ZoomIn,
    ZoomOut,
    ZoomReset,
    InstallCli,
    RemoveCli,
    OpenAccessibilitySettings,
    OpenScreenRecordingSettings,
    /// Quits the app, which stops its service and runs; sent once a window's quit
    /// confirmation is met.
    Quit,
    /// Starts the local service again, as the startup page's Try again does. Runs it
    /// held are interrupted and picked up as after any restart.
    RestartService,
    /// Shows the service's log file in the file manager.
    ShowLog,
}
}

wire_enum! {
/// Why background work is paused right now.
pub enum BackgroundPauseRule {
    /// The screen is locked, which pauses every profile.
    ScreenLocked,
    /// The Saver profile is on battery.
    OnBattery,
    /// The Saver profile is in low power mode.
    LowPower,
}
}

wire! {
/// Whether background work is paused right now, by which rule, and the profile it
/// follows.
#[serde(default)]
pub struct BackgroundPause {
    /// True while background passes are skipped.
    pub paused: bool,
    /// The rule that holds now; none when background work runs.
    pub rule: Option<BackgroundPauseRule>,
    /// `balanced`, `saver` or `performance`.
    pub profile: String,
}
}

impl Default for BackgroundPause {
    fn default() -> Self {
        Self {
            paused: false,
            rule: None,
            profile: "balanced".into(),
        }
    }
}

wire! {
pub struct ShellCli {
    /// Where the `orbyn` command goes, or is.
    pub path: String,
    pub installed: bool,
    /// The folder that holds the command. Absent from an older shell.
    #[serde(default)]
    pub folder: Option<String>,
    /// Whether that folder is on the person's `PATH`. Absent when unknown, and when
    /// the command is not installed.
    #[serde(default)]
    pub on_path: Option<bool>,
}
}

wire! {
pub struct ShellPermission {
    /// `accessibility`, `screen_recording`, or `microphone`.
    pub id: String,
    pub granted: bool,
}
}

wire! {
/// What only the shell can see. Empty until it has said.
#[derive(Default)]
pub struct ShellFacts {
    #[serde(default)]
    pub cli: Option<ShellCli>,
    #[serde(default)]
    pub permissions: Vec<ShellPermission>,
}
}

wire! {
pub struct ShellRequest {
    pub action: ShellAction,
}
}

wire! {
pub struct ShellStatus {
    /// True when a desktop shell started this service.
    pub attached: bool,
    /// How many windows are following shell events.
    pub windows: usize,
    pub facts: ShellFacts,
    /// Whether background work is paused now, and the profile it follows.
    #[serde(default)]
    pub background: BackgroundPause,
}
}
