//! Alacritty terminal emulator wrapper and PTY adapters for Orbyn Native (`#3391`).

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, CursorShape, Handler, Processor, StdSyncHandler};
use orbyn_native_theme::{RgbaColor, ThemeMode};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use thiserror::Error;

pub use super::terminal_palette::TerminalPalette;
use super::terminal_palette::resolve_cell_pair;

const MAX_PTY_QUEUE_BYTES: usize = 2 * 1024 * 1024;

/// Connection lifecycle state for a terminal PTY backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtyConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
    Closed,
}

/// Errors returned by [`PtyAdapter`] operations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PtyError {
    #[error("failed to spawn pty: {0}")]
    SpawnFailed(String),
    #[error("pty i/o error: {0}")]
    Io(String),
    #[error("pty disconnected")]
    Disconnected,
    #[error("failed to resize pty: {0}")]
    ResizeFailed(String),
}

/// Snapshot of a single visible terminal cell with resolved final paint colors.
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalCellSnapshot {
    pub ch: char,
    pub fg: RgbaColor,
    pub bg: RgbaColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

/// Immutable snapshot of the visible terminal grid for GPUI rendering.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TerminalSnapshot {
    pub cols: u16,
    pub rows: u16,
    pub cursor: Option<(usize, usize)>,
    pub display_offset: usize,
    pub history_size: usize,
    pub bracketed_paste: bool,
    pub lines: Vec<Vec<TerminalCellSnapshot>>,
}

/// Headless terminal state machine backed by `alacritty_terminal`.
pub struct TerminalEmulator {
    term: Term<VoidListener>,
    processor: Processor<StdSyncHandler>,
}

impl TerminalEmulator {
    pub fn new(cols: u16, rows: u16, scrollback_lines: usize) -> Self {
        let size = TermSize::new(cols.max(1) as usize, rows.max(1) as usize);
        let cfg = Config {
            scrolling_history: scrollback_lines,
            ..Config::default()
        };
        Self {
            term: Term::new(cfg, &size, VoidListener),
            processor: Processor::new(),
        }
    }
    pub fn cols(&self) -> u16 {
        self.term.columns() as u16
    }
    pub fn rows(&self) -> u16 {
        self.term.screen_lines() as u16
    }
    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        self.processor.advance(&mut self.term, bytes);
    }
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term
            .resize(TermSize::new(cols.max(1) as usize, rows.max(1) as usize));
    }
    pub fn scroll_display(&mut self, delta_lines: i32) {
        self.term.scroll_display(Scroll::Delta(delta_lines));
    }
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn clear_screen_and_scrollback(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
        Handler::clear_screen(&mut self.term, ClearMode::All);
        Handler::clear_screen(&mut self.term, ClearMode::Saved);
        Handler::goto(&mut self.term, 0, 0);
    }

    /// Captures a theme-resolved snapshot of the currently visible viewport.
    pub fn snapshot(&self, mode: ThemeMode) -> TerminalSnapshot {
        let pal = TerminalPalette::for_mode(mode);
        let (cols, rows) = (self.term.columns(), self.term.screen_lines());
        let history_size = self.term.grid().history_size();
        let content = self.term.renderable_content();
        let offset = content.display_offset;
        let bracketed_paste = content.mode.contains(TermMode::BRACKETED_PASTE);
        let blank = TerminalCellSnapshot {
            ch: ' ',
            fg: pal.fg,
            bg: pal.bg,
            bold: false,
            italic: false,
            underline: false,
            inverse: false,
        };
        let mut lines = vec![vec![blank; cols]; rows];
        let hidden = Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;

        for indexed in content.display_iter {
            let (r, c) = (indexed.point.line.0 + offset as i32, indexed.point.column.0);
            if r < 0 || (r as usize) >= rows || c >= cols {
                continue;
            }
            let (cell, flags) = (indexed.cell, indexed.cell.flags);
            let (fg, bg) = resolve_cell_pair(content.colors, &pal, cell.fg, cell.bg, flags);
            lines[r as usize][c] = TerminalCellSnapshot {
                ch: if flags.intersects(hidden) {
                    ' '
                } else {
                    cell.c
                },
                fg,
                bg,
                bold: flags.contains(Flags::BOLD),
                italic: flags.contains(Flags::ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                inverse: flags.contains(Flags::INVERSE),
            };
        }

        let cr = content.cursor.point.line.0 + offset as i32;
        let cc = content.cursor.point.column.0;
        let cursor = (content.cursor.shape != CursorShape::Hidden
            && cr >= 0
            && (cr as usize) < rows
            && cc < cols)
            .then_some((cr as usize, cc));
        TerminalSnapshot {
            cols: cols as u16,
            rows: rows as u16,
            cursor,
            display_offset: offset,
            history_size,
            bracketed_paste,
            lines,
        }
    }

    /// Extracts visible text between two viewport coordinates, trimming trailing spaces per line.
    pub fn copy_range(&self, r0: usize, c0: usize, r1: usize, c1: usize) -> String {
        let (cols, rows) = (self.term.columns(), self.term.screen_lines());
        if cols == 0 || rows == 0 {
            return String::new();
        }
        let ((r0, c0), (r1, c1)) = if (r0, c0) <= (r1, c1) {
            ((r0, c0), (r1, c1))
        } else {
            ((r1, c1), (r0, c0))
        };
        let (r0, r1) = (r0.min(rows - 1), r1.min(rows - 1));
        let content = self.term.renderable_content();
        let offset = content.display_offset as i32;
        let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
        let mut grid = vec![vec![Some(' '); cols]; r1 - r0 + 1];
        for idx in content.display_iter {
            let (r, c) = (idx.point.line.0 + offset, idx.point.column.0);
            if r >= r0 as i32 && r <= r1 as i32 && c < cols {
                grid[r as usize - r0][c] =
                    (!idx.cell.flags.intersects(spacer)).then_some(idx.cell.c);
            }
        }
        (r0..=r1)
            .map(|row| {
                let (s, e) = (
                    if row == r0 { c0.min(cols) } else { 0 },
                    if row == r1 { (c1 + 1).min(cols) } else { cols },
                );
                grid[row - r0][s..e]
                    .iter()
                    .flatten()
                    .copied()
                    .collect::<String>()
                    .trim_end_matches(' ')
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Copies all visible text from the viewport, trimming trailing blank lines and spaces.
    pub fn copy_visible_text(&self) -> String {
        let (rows, cols) = (self.term.screen_lines(), self.term.columns());
        if rows == 0 || cols == 0 {
            return String::new();
        }
        self.copy_range(0, 0, rows - 1, cols - 1)
            .trim_end_matches('\n')
            .to_owned()
    }

    /// Sanitizes nested bracketed-paste sequences and wraps paste payload when active.
    pub fn format_paste(&self, text: &str) -> Vec<u8> {
        let mut cleaned = text.to_owned();
        while cleaned.contains("\x1b[200~") || cleaned.contains("\x1b[201~") {
            cleaned = cleaned.replace("\x1b[200~", "").replace("\x1b[201~", "");
        }
        if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            [b"\x1b[200~", cleaned.as_bytes(), b"\x1b[201~"].concat()
        } else {
            cleaned.into_bytes()
        }
    }
}

/// Abstract byte-stream transport for local or remote `orbynd` PTYs.
pub trait PtyAdapter: Send + Sync {
    fn status(&self) -> PtyConnectionStatus;
    fn write_input(&self, bytes: &[u8]) -> Result<(), PtyError>;
    fn resize(&self, cols: u16, rows: u16) -> Result<(), PtyError>;
    fn drain_output(&self) -> Vec<u8>;
    fn close(&self);
}

/// Local OS PTY adapter backed by `portable_pty`.
pub struct LocalPtyAdapter {
    status: Arc<Mutex<PtyConnectionStatus>>,
    rx_queue: Arc<Mutex<VecDeque<u8>>>,
    stop_flag: Arc<AtomicBool>,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    child: Mutex<Option<Box<dyn Child + Send + Sync>>>,
    reader_handle: Mutex<Option<JoinHandle<()>>>,
}

impl LocalPtyAdapter {
    pub fn spawn_default_shell() -> Result<Self, PtyError> {
        Self::spawn(None, None, 100, 24)
    }

    pub fn spawn(
        shell: Option<&str>,
        cwd: Option<&Path>,
        cols: u16,
        rows: u16,
    ) -> Result<Self, PtyError> {
        let pair = native_pty_system()
            .openpty(pty_size(cols, rows))
            .map_err(spawn_err)?;
        let prog = shell
            .map(str::to_owned)
            .or_else(|| std::env::var("SHELL").ok())
            .unwrap_or_else(|| if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }.to_owned());
        let mut cmd = CommandBuilder::new(prog);
        let _ = cwd.map(|dir| cmd.cwd(dir));
        cmd.env("TERM", "xterm-256color");

        let child = pair.slave.spawn_command(cmd).map_err(spawn_err)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(spawn_err)?;
        let writer = pair.master.take_writer().map_err(spawn_err)?;

        let status = Arc::new(Mutex::new(PtyConnectionStatus::Connected));
        let rx_queue = Arc::new(Mutex::new(VecDeque::new()));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let (st_bg, rx_bg, stop_bg) = (status.clone(), rx_queue.clone(), stop_flag.clone());
        let handle = thread::Builder::new()
            .name("orbyn-pty-reader".into())
            .spawn(move || {
                let mut buf = [0u8; 8192];
                while !stop_bg.load(Ordering::Acquire) {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if let Ok(mut q) = rx_bg.lock() {
                                push_bounded(&mut q, &buf[..n]);
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                set_closed(&st_bg);
            })
            .map_err(spawn_err)?;

        Ok(Self {
            status,
            rx_queue,
            stop_flag,
            writer: Mutex::new(Some(writer)),
            master: Mutex::new(Some(pair.master)),
            child: Mutex::new(Some(child)),
            reader_handle: Mutex::new(Some(handle)),
        })
    }
}

impl PtyAdapter for LocalPtyAdapter {
    fn status(&self) -> PtyConnectionStatus {
        read_status(&self.status)
    }

    fn write_input(&self, bytes: &[u8]) -> Result<(), PtyError> {
        ensure_connected(self.status())?;
        let mut guard = self
            .writer
            .lock()
            .map_err(|_| PtyError::Io("pty writer lock poisoned".into()))?;
        let writer = guard.as_mut().ok_or(PtyError::Disconnected)?;
        writer
            .write_all(bytes)
            .map_err(|e| PtyError::Io(e.to_string()))?;
        writer.flush().map_err(|e| PtyError::Io(e.to_string()))
    }

    fn resize(&self, cols: u16, rows: u16) -> Result<(), PtyError> {
        let guard = self
            .master
            .lock()
            .map_err(|_| PtyError::ResizeFailed("pty master lock poisoned".into()))?;
        let master = guard.as_ref().ok_or(PtyError::Disconnected)?;
        master
            .resize(pty_size(cols, rows))
            .map_err(|e| PtyError::ResizeFailed(e.to_string()))
    }

    fn drain_output(&self) -> Vec<u8> {
        drain_queue(&self.rx_queue)
    }

    fn close(&self) {
        self.stop_flag.store(true, Ordering::Release);
        set_closed(&self.status);
        let _ = self.writer.lock().map(|mut w| w.take());
        if let Some(mut child) = self.child.lock().ok().and_then(|mut c| c.take()) {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = self.master.lock().map(|mut m| m.take());
        if let Some(join) = self.reader_handle.lock().ok().and_then(|mut h| h.take()) {
            let _ = join.join();
        }
    }
}

impl Drop for LocalPtyAdapter {
    fn drop(&mut self) {
        self.close();
    }
}

/// Deterministic in-memory PTY stream adapter for tests and future `orbynd` WS/stream bridging.
pub struct DaemonPtyStreamAdapter {
    status: Mutex<PtyConnectionStatus>,
    tx_queue: Mutex<VecDeque<u8>>,
    rx_queue: Mutex<VecDeque<u8>>,
    last_size: Mutex<(u16, u16)>,
    echo_mode: bool,
}

impl Default for DaemonPtyStreamAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl DaemonPtyStreamAdapter {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(PtyConnectionStatus::Connected),
            tx_queue: Mutex::new(VecDeque::new()),
            rx_queue: Mutex::new(VecDeque::new()),
            last_size: Mutex::new((80, 24)),
            echo_mode: false,
        }
    }

    pub fn new_connected_echo() -> Self {
        Self {
            echo_mode: true,
            ..Self::new()
        }
    }

    pub fn push_remote_output(&self, bytes: &[u8]) {
        if let Ok(mut rx) = self.rx_queue.lock() {
            push_bounded(&mut rx, bytes);
        }
    }
    pub fn take_pending_input(&self) -> Vec<u8> {
        drain_queue(&self.tx_queue)
    }
    pub fn last_size(&self) -> (u16, u16) {
        self.last_size.lock().map(|s| *s).unwrap_or((80, 24))
    }
}

impl PtyAdapter for DaemonPtyStreamAdapter {
    fn status(&self) -> PtyConnectionStatus {
        read_status(&self.status)
    }

    fn write_input(&self, bytes: &[u8]) -> Result<(), PtyError> {
        ensure_connected(self.status())?;
        {
            let mut tx = self
                .tx_queue
                .lock()
                .map_err(|_| PtyError::Io("tx queue lock poisoned".into()))?;
            push_bounded(&mut tx, bytes);
        }
        if self.echo_mode {
            let echoed = super::terminal_input::echo_input_bytes(bytes);
            if !echoed.is_empty() {
                self.push_remote_output(&echoed);
            }
        }
        Ok(())
    }

    fn resize(&self, cols: u16, rows: u16) -> Result<(), PtyError> {
        ensure_connected(self.status())?;
        let mut sz = self
            .last_size
            .lock()
            .map_err(|_| PtyError::ResizeFailed("size lock poisoned".into()))?;
        *sz = (cols.max(1), rows.max(1));
        Ok(())
    }

    fn drain_output(&self) -> Vec<u8> {
        drain_queue(&self.rx_queue)
    }
    fn close(&self) {
        set_closed(&self.status);
    }
}

fn set_closed(lock: &Mutex<PtyConnectionStatus>) {
    if let Ok(mut st) = lock.lock() {
        *st = PtyConnectionStatus::Closed;
    }
}

fn spawn_err<E: std::fmt::Display>(e: E) -> PtyError {
    PtyError::SpawnFailed(e.to_string())
}

fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.max(1),
        cols: cols.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn ensure_connected(status: PtyConnectionStatus) -> Result<(), PtyError> {
    (status == PtyConnectionStatus::Connected)
        .then_some(())
        .ok_or(PtyError::Disconnected)
}

fn read_status(lock: &Mutex<PtyConnectionStatus>) -> PtyConnectionStatus {
    lock.lock()
        .map(|s| *s)
        .unwrap_or(PtyConnectionStatus::Disconnected)
}

fn drain_queue(lock: &Mutex<VecDeque<u8>>) -> Vec<u8> {
    lock.lock()
        .map(|mut q| q.drain(..).collect())
        .unwrap_or_default()
}

fn push_bounded(queue: &mut VecDeque<u8>, bytes: &[u8]) {
    if bytes.len() >= MAX_PTY_QUEUE_BYTES {
        queue.clear();
        queue.extend(&bytes[bytes.len() - MAX_PTY_QUEUE_BYTES..]);
        return;
    }
    let overflow = (queue.len() + bytes.len()).saturating_sub(MAX_PTY_QUEUE_BYTES);
    if overflow > 0 {
        queue.drain(..overflow);
    }
    queue.extend(bytes);
}
