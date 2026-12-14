//! Terminal dock state, splitter geometry, multi-tab management, and command bar state (`#3391`).

use std::sync::Arc;

use super::terminal_pty::{PtyAdapter, PtyConnectionStatus, PtyError, TerminalEmulator};
pub use super::terminal_view::TerminalDockView;

pub const TERMINAL_SPLITTER_HIT_PX: f32 = 5.0;
pub const TERMINAL_HEADER_HEIGHT_PX: f32 = 36.0;
pub const DEFAULT_TERMINAL_HEIGHT_PX: f32 = 240.0;
pub const MIN_TERMINAL_HEIGHT_PX: f32 = 120.0;
pub const MAX_TERMINAL_RATIO: f32 = 0.72;
pub const KEYBOARD_RESIZE_STEP_PX: f32 = 24.0;
const KEYBOARD_FINE_STEP_PX: f32 = 8.0;
const DEFAULT_COLS: u16 = 100;
const DEFAULT_ROWS: u16 = 24;
const DEFAULT_SCROLLBACK: usize = 5000;

/// Vertical dock splitter state with pointer-drag and keyboard-nudge support.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerminalSplitter {
    pub height_px: f32,
    pub container_height_px: f32,
    pub dragging: bool,
    pub drag_start_y: f32,
    pub drag_start_height: f32,
}

impl TerminalSplitter {
    pub fn new(container_height_px: f32) -> Self {
        let mut s = Self {
            height_px: DEFAULT_TERMINAL_HEIGHT_PX,
            container_height_px,
            dragging: false,
            drag_start_y: 0.0,
            drag_start_height: DEFAULT_TERMINAL_HEIGHT_PX,
        };
        s.set_height(DEFAULT_TERMINAL_HEIGHT_PX);
        s
    }

    pub fn max_height_px(&self) -> f32 {
        (self.container_height_px * MAX_TERMINAL_RATIO).max(MIN_TERMINAL_HEIGHT_PX)
    }

    pub fn set_height(&mut self, px: f32) -> f32 {
        self.height_px = px.clamp(MIN_TERMINAL_HEIGHT_PX, self.max_height_px());
        self.height_px
    }

    pub fn begin_drag(&mut self, pointer_y: f32) {
        self.dragging = true;
        self.drag_start_y = pointer_y;
        self.drag_start_height = self.height_px;
    }

    pub fn drag_to(&mut self, pointer_y: f32) -> f32 {
        if !self.dragging {
            return self.height_px;
        }
        self.set_height(self.drag_start_height + (self.drag_start_y - pointer_y))
    }

    pub fn end_drag(&mut self) {
        self.dragging = false;
    }

    pub fn nudge_up(&mut self, fine: bool) -> f32 {
        let step = if fine {
            KEYBOARD_FINE_STEP_PX
        } else {
            KEYBOARD_RESIZE_STEP_PX
        };
        self.set_height(self.height_px + step)
    }

    pub fn nudge_down(&mut self, fine: bool) -> f32 {
        let step = if fine {
            KEYBOARD_FINE_STEP_PX
        } else {
            KEYBOARD_RESIZE_STEP_PX
        };
        self.set_height(self.height_px - step)
    }
}

/// Command bar target mode in the terminal dock footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminalCommandMode {
    #[default]
    Suggest,
    Shell,
    Engine,
}

impl TerminalCommandMode {
    pub const ALL: [Self; 3] = [Self::Suggest, Self::Shell, Self::Engine];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Suggest => "Suggest",
            Self::Shell => "Shell",
            Self::Engine => "Engine",
        }
    }
}

/// Single terminal session tab with its own emulator, selection range, and split state.
pub struct TerminalTab {
    pub id: u64,
    pub title: String,
    pub emulator: TerminalEmulator,
    pub selection_range: Option<((usize, usize), (usize, usize))>,
    pub split_active: bool,
}

/// Callback invoked when forwarding selected terminal text to the composer.
pub type AddSelectionCallback = Arc<dyn Fn(&str) + Send + Sync>;

/// Pure state container for the bottom terminal dock, tabs, PTY adapter, and splitter.
pub struct TerminalDockState {
    pub tabs: Vec<TerminalTab>,
    pub active_tab_id: u64,
    pub mode: TerminalCommandMode,
    pub input_buffer: String,
    pub splitter: TerminalSplitter,
    pub maximized: bool,
    pub visible: bool,
    pub pty_status: PtyConnectionStatus,
    pub adapter: Option<Arc<dyn PtyAdapter>>,
    pub on_add_selection: Option<AddSelectionCallback>,
    next_tab_id: u64,
}

impl TerminalDockState {
    pub fn new(container_height_px: f32) -> Self {
        let tab = TerminalTab {
            id: 1,
            title: "zsh · main".to_owned(),
            emulator: TerminalEmulator::new(DEFAULT_COLS, DEFAULT_ROWS, DEFAULT_SCROLLBACK),
            selection_range: None,
            split_active: false,
        };
        Self {
            tabs: vec![tab],
            active_tab_id: 1,
            mode: TerminalCommandMode::default(),
            input_buffer: String::new(),
            splitter: TerminalSplitter::new(container_height_px),
            maximized: false,
            visible: true,
            pty_status: PtyConnectionStatus::Disconnected,
            adapter: None,
            on_add_selection: None,
            next_tab_id: 2,
        }
    }

    pub fn set_adapter(&mut self, adapter: Option<Arc<dyn PtyAdapter>>) {
        self.pty_status = adapter
            .as_ref()
            .map(|a| a.status())
            .unwrap_or(PtyConnectionStatus::Disconnected);
        self.adapter = adapter;
    }

    pub fn active_tab(&self) -> Option<&TerminalTab> {
        self.tabs.iter().find(|t| t.id == self.active_tab_id)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TerminalTab> {
        let id = self.active_tab_id;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn new_tab(&mut self, title: impl Into<String>) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(TerminalTab {
            id,
            title: title.into(),
            emulator: TerminalEmulator::new(DEFAULT_COLS, DEFAULT_ROWS, DEFAULT_SCROLLBACK),
            selection_range: None,
            split_active: false,
        });
        self.active_tab_id = id;
        self.visible = true;
        id
    }

    pub fn close_tab(&mut self, id: u64) -> bool {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        self.tabs.remove(pos);
        if self.tabs.is_empty() {
            self.active_tab_id = 0;
            self.visible = false;
        } else if self.active_tab_id == id {
            self.active_tab_id = self.tabs[pos.min(self.tabs.len() - 1)].id;
        }
        true
    }

    pub fn select_tab(&mut self, id: u64) -> bool {
        if self.tabs.iter().any(|t| t.id == id) {
            self.active_tab_id = id;
            true
        } else {
            false
        }
    }

    pub fn clear_active_tab(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            tab.emulator.clear_screen_and_scrollback();
            tab.selection_range = None;
        }
    }

    pub fn toggle_split(&mut self) -> bool {
        self.active_tab_mut()
            .map(|t| {
                t.split_active = !t.split_active;
                t.split_active
            })
            .unwrap_or(false)
    }

    pub fn toggle_maximize(&mut self) -> bool {
        self.maximized = !self.maximized;
        self.maximized
    }

    pub fn selected_text(&self) -> Option<String> {
        let tab = self.active_tab()?;
        let ((r0, c0), (r1, c1)) = tab.selection_range?;
        let text = tab.emulator.copy_range(r0, c0, r1, c1);
        (!text.is_empty()).then_some(text)
    }

    pub fn trigger_add_selection(&self) -> Option<String> {
        let text = self.selected_text()?;
        if let Some(cb) = &self.on_add_selection {
            cb(&text);
        }
        Some(text)
    }

    pub fn submit_command_line(&mut self) -> Result<(), PtyError> {
        let line = std::mem::take(&mut self.input_buffer);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        match self.mode {
            TerminalCommandMode::Shell => {
                let Some(adapter) = &self.adapter else {
                    self.pty_status = PtyConnectionStatus::Disconnected;
                    return Err(PtyError::Disconnected);
                };
                let res = adapter.write_input(format!("{trimmed}\n").as_bytes());
                self.pty_status = adapter.status();
                res
            }
            TerminalCommandMode::Suggest | TerminalCommandMode::Engine => {
                let tag = if self.mode == TerminalCommandMode::Suggest {
                    "\x1b[36m[suggest]"
                } else {
                    "\x1b[35m[engine]"
                };
                if let Some(tab) = self.active_tab_mut() {
                    tab.emulator
                        .feed_bytes(format!("{tag}\x1b[0m {trimmed}\r\n").as_bytes());
                }
                Ok(())
            }
        }
    }

    pub fn pump_pty_output(&mut self) -> usize {
        let Some(adapter) = self.adapter.clone() else {
            self.pty_status = PtyConnectionStatus::Disconnected;
            return 0;
        };
        self.pty_status = adapter.status();
        let bytes = adapter.drain_output();
        if !bytes.is_empty()
            && let Some(tab) = self.active_tab_mut()
        {
            tab.emulator.feed_bytes(&bytes);
        }
        bytes.len()
    }
}

#[derive(Clone, Copy)]
pub(crate) enum HeaderAction {
    NewTab,
    AddSelection,
    Clear,
    Split,
    Maximize,
    Close,
}

impl HeaderAction {
    pub(crate) fn apply(self, state: &mut TerminalDockState) -> bool {
        match self {
            Self::NewTab => {
                state.new_tab(format!("zsh · {}", state.tabs.len() + 1));
            }
            Self::AddSelection => {
                state.trigger_add_selection();
                return false;
            }
            Self::Clear => state.clear_active_tab(),
            Self::Split => {
                state.toggle_split();
            }
            Self::Maximize => {
                state.toggle_maximize();
            }
            Self::Close => state.visible = false,
        }
        true
    }
}

pub(crate) fn selection_contains(
    sel: Option<((usize, usize), (usize, usize))>,
    row: usize,
    col: usize,
) -> bool {
    let Some((a, b)) = sel else {
        return false;
    };
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    (row, col) >= start && (row, col) <= end
}

pub(crate) fn handle_splitter_key(splitter: &mut TerminalSplitter, ks: &gpui::Keystroke) -> bool {
    match ks.key.as_str() {
        "up" => {
            splitter.nudge_up(ks.modifiers.shift);
            true
        }
        "down" => {
            splitter.nudge_down(ks.modifiers.shift);
            true
        }
        _ => false,
    }
}

pub(crate) fn handle_body_scroll(state: &mut TerminalDockState, delta: gpui::ScrollDelta) -> bool {
    let lines = match delta {
        gpui::ScrollDelta::Lines(pt) => pt.y.round() as i32,
        gpui::ScrollDelta::Pixels(pt) => (f32::from(pt.y) / 16.0).round() as i32,
    };
    if lines == 0 {
        return false;
    }
    if let Some(tab) = state.active_tab_mut() {
        tab.emulator.scroll_display(lines);
        return true;
    }
    false
}

pub(crate) fn handle_body_key(state: &mut TerminalDockState, ks: &gpui::Keystroke) -> bool {
    let (Some(bytes), Some(ad)) = (keystroke_to_pty_bytes(ks), &state.adapter) else {
        return false;
    };
    let _ = ad.write_input(&bytes);
    state.pump_pty_output();
    true
}

pub(crate) fn handle_footer_key(state: &mut TerminalDockState, ks: &gpui::Keystroke) {
    if (ks.modifiers.platform || ks.modifiers.control) && ks.key.eq_ignore_ascii_case("k") {
        state.clear_active_tab();
        return;
    }
    match ks.key.as_str() {
        "enter" => {
            let _ = state.submit_command_line();
        }
        "backspace" => {
            state.input_buffer.pop();
        }
        _ if !ks.modifiers.platform && !ks.modifiers.control => {
            if let Some(ch) = &ks.key_char {
                state.input_buffer.push_str(ch);
            }
        }
        _ => {}
    }
}

pub(crate) fn keystroke_to_pty_bytes(ks: &gpui::Keystroke) -> Option<Vec<u8>> {
    if ks.modifiers.control && ks.key.len() == 1 {
        let b = ks.key.as_bytes()[0].to_ascii_lowercase();
        if b.is_ascii_lowercase() {
            return Some(vec![b - b'a' + 1]);
        }
    }
    match ks.key.as_str() {
        "enter" => Some(b"\r".to_vec()),
        "backspace" => Some(b"\x7f".to_vec()),
        "tab" => Some(b"\t".to_vec()),
        "escape" => Some(b"\x1b".to_vec()),
        "up" => Some(b"\x1b[A".to_vec()),
        "down" => Some(b"\x1b[B".to_vec()),
        "right" => Some(b"\x1b[C".to_vec()),
        "left" => Some(b"\x1b[D".to_vec()),
        "space" => Some(b" ".to_vec()),
        _ if !ks.modifiers.platform && !ks.modifiers.control => {
            ks.key_char.as_ref().map(|s| s.as_bytes().to_vec())
        }
        _ => None,
    }
}
