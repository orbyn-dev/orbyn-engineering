use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{MasterPty, PtySize};
use tokio::sync::{broadcast, watch};

use crate::blocks::TerminalBlocks;
use crate::process::ProcessTree;
use orbyn_util::error::{CoreError, Result};
use orbyn_util::util::primitives::EnvSecret;
use orbyn_util::util::primitives::literal_masker::LiteralMasker;

pub(super) const SCROLLBACK_BYTES: usize = 8 * 1024 * 1024;
pub(super) const SCROLLBACK_LINES: usize = 5_000;

/// How long after a resize the pty can still be redrawing that resize. ConPTY rewrites the
/// screen when its pseudo console is resized, and the repaint comes back through the reader
/// as ordinary output: no byte says it is a repaint and not the program printing. The
/// service asked for the resize, so it knows when one happened, and output that follows one
/// inside this window is taken for its repaint (measured on Windows 11: a ConPTY repaint
/// arrives 2 ms after the resize, in one read). It is a window and not an identity: a program
/// that prints this soon after a resize is read as a repaint too. The window is read once, by
/// the reader, when it takes the bytes: the answer travels with them as [`PtyChunk::repaint`].
pub const REPAINT_WINDOW: Duration = Duration::from_millis(250);

/// Recent output, cut at whichever of the byte and line limits comes first.
#[derive(Default)]
pub(super) struct Scrollback {
    pub(super) bytes: VecDeque<u8>,
    pub(super) lines: usize,
}

impl Scrollback {
    pub(super) fn push(&mut self, chunk: &[u8], max_bytes: usize, max_lines: usize) {
        self.bytes.extend(chunk.iter().copied());
        self.lines += chunk.iter().filter(|byte| **byte == b'\n').count();
        let overflow = self.bytes.len().saturating_sub(max_bytes);
        if overflow > 0 {
            let cut = match self
                .bytes
                .iter()
                .skip(overflow)
                .position(|byte| *byte == b'\n')
            {
                // Advance past the next newline so scrollback starts cleanly on a complete
                // line (never mid-ANSI escape or mid-UTF-8), unless it is the final byte.
                Some(rel) if overflow + rel + 1 < self.bytes.len() => overflow + rel + 1,
                _ => {
                    let mut cut = overflow;
                    while cut < self.bytes.len() && (self.bytes[cut] & 0xC0) == 0x80 {
                        cut += 1;
                    }
                    cut
                }
            };
            let drained_lines = self
                .bytes
                .drain(..cut)
                .filter(|byte| *byte == b'\n')
                .count();
            self.lines -= drained_lines;
        }
        while self.lines > max_lines {
            let Some(end) = self.bytes.iter().position(|byte| *byte == b'\n') else {
                break;
            };
            self.bytes.drain(..=end);
            self.lines -= 1;
        }
    }
}

#[derive(Clone, Debug)]
pub struct PtySpec {
    pub program: PathBuf,
    pub args: Vec<std::ffi::OsString>,
    pub cwd: PathBuf,
    pub cols: u16,
    pub rows: u16,
    /// Runs a coding engine, so the engine's login preference applies.
    pub engine: bool,
}

/// What a workflow run adds to its terminal (docs/execution-profiles-and-library.md): the values of the environment sets it lists, for
/// the child's environment only, and the mask its output passes through before a frame or the saved output holds a byte of it.
/// It prints nothing in `Debug`. Never given to an engine's terminal.
pub struct RunSecrets {
    pub env: Vec<EnvSecret>,
    pub mask: LiteralMasker,
}

impl std::fmt::Debug for RunSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunSecrets")
            .field(
                "keys",
                &self
                    .env
                    .iter()
                    .map(|one| one.key.as_str())
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PtyOutputState {
    Reading,
    Ended,
    Closed,
}

/// One read of a pty as the reader hands it on: the bytes, and whether the pty was redrawing a
/// resize when it read them. The attribution is fixed at the read and travels with the bytes, so
/// a watcher that gets to the chunk later reads what the chunk was, not what the session is
/// doing by then: a resize landing between the two used to reclassify the chunk either way,
/// which could lose an item no repaint dismissed or keep one a real print should have cleared.
#[derive(Clone, Debug)]
pub struct PtyChunk {
    pub(super) bytes: Vec<u8>,
    repaint: bool,
}

impl PtyChunk {
    /// One read under one attribution. The reader builds these from what it read and what the
    /// session recorded at that moment; transport tests build them to feed a fake receiver.
    pub fn new(bytes: Vec<u8>, repaint: bool) -> Self {
        Self { bytes, repaint }
    }

    /// The pty output itself, after the workflow mask when the terminal has one.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Whether these bytes are the pty redrawing the screen after a resize the service asked
    /// for, judged when the reader took them.
    pub fn repaint(&self) -> bool {
        self.repaint
    }

    /// The output, consumed.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// These bytes under the attribution already recorded for the read: a mask rewrites the
    /// output, never the moment it was taken.
    pub(super) fn with_bytes(self, bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            repaint: self.repaint,
        }
    }
}

pub struct PtySession {
    pub(super) browser: Option<super::browser::Bridge>,
    pub(super) writer: Mutex<Box<dyn Write + Send>>,
    pub(super) master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    pub(super) output: broadcast::Sender<PtyChunk>,
    pub(super) scrollback: Mutex<Scrollback>,
    pub(super) exit: watch::Sender<Option<i32>>,
    pub(super) output_state: watch::Sender<PtyOutputState>,
    pub(super) blocks: Option<Arc<TerminalBlocks>>,
    /// The spec ran a coding engine, never a plain shell. W10 reads this so only an
    /// engine console can report a wait.
    pub(super) engine: bool,
    /// Counts writes to the child, never the bytes. A watcher uses it as the only
    /// signal that the person wrote something, without reading what was written.
    pub(super) writes: watch::Sender<u64>,
    /// When the service last resized this pty, so a watcher can tell the screen repaint a
    /// resize causes from the program's own output.
    pub(super) resized: Mutex<Option<Instant>>,
    pub(super) tree: ProcessTree,
}

impl PtySession {
    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        self.write_raw(bytes)?;
        self.writes
            .send_modify(|count| *count = count.wrapping_add(1));
        Ok(())
    }

    /// Writes without telling the write watchers. `write` counts the person's input;
    /// the cursor reply to ConPTY must not read as the person answering a prompt.
    pub(super) fn write_raw(&self, bytes: &[u8]) -> Result<()> {
        let mut writer = lock(&self.writer);
        writer.write_all(bytes)?;
        writer.flush()?;
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        // The window, the native call and the rollback all sit under the control lock. The pty
        // must find its window already open when it starts redrawing, which this call makes it
        // do; no other resize may publish between this window and its rollback, which is what
        // makes the rollback exact; and the rollback puts back what was there, because an older
        // resize's window can still be live and its repaint still unread. The reader takes only
        // the short `resized` lock, so a call in flight never holds up the output it causes.
        let control = lock(&self.master);
        let previous = lock(&self.resized).replace(Instant::now());
        let resized = control
            .as_ref()
            .ok_or_else(|| CoreError::NotFound("terminal".into()))
            .and_then(|control| {
                control
                    .resize(PtySize {
                        rows: rows.clamp(1, 1000),
                        cols: cols.clamp(1, 1000),
                        pixel_width: 0,
                        pixel_height: 0,
                    })
                    .map_err(|error| CoreError::Internal(format!("resize failed: {error}")))
            });
        if resized.is_err() {
            // A call that failed asked the pty for nothing, so its window closes and whatever was
            // open before it comes back: clearing unconditionally would drop another resize's
            // live window and read its repaint as the program printing.
            *lock(&self.resized) = previous;
        }
        resized
    }

    /// Whether the pty may still be redrawing the screen after a resize the service asked for.
    /// Output carries its own answer ([`PtyChunk::repaint`]), taken when the reader read it, so a
    /// watcher does not ask here: this is the session's state now, not the chunk's then.
    pub fn repainting(&self) -> bool {
        lock(&self.resized).is_some_and(|at| at.elapsed() < REPAINT_WINDOW)
    }

    /// One read of the pty, attributed now. The attribution travels with the bytes to every
    /// watcher instead of being asked again when one gets to them.
    pub fn read_chunk(&self, bytes: Vec<u8>) -> PtyChunk {
        PtyChunk {
            bytes,
            repaint: self.repainting(),
        }
    }

    /// The resize record itself. The window is a clock, so a test that pins the record reads it
    /// here rather than through [`PtySession::repainting`].
    #[cfg(test)]
    pub(super) fn resized_at(&self) -> Option<Instant> {
        *lock(&self.resized)
    }

    /// Recent output plus a receiver for everything after it. Taken under the
    /// scrollback lock so nothing falls between the two.
    pub fn attach(&self) -> (Vec<u8>, broadcast::Receiver<PtyChunk>) {
        let scrollback = lock(&self.scrollback);
        let receiver = self.output.subscribe();
        (scrollback.bytes.iter().copied().collect(), receiver)
    }

    pub fn scrollback(&self) -> Vec<u8> {
        lock(&self.scrollback).bytes.iter().copied().collect()
    }

    /// This terminal's command blocks, or `None` when the service keeps none.
    pub fn blocks(&self) -> Option<Arc<TerminalBlocks>> {
        self.blocks.clone()
    }

    /// The last `max` bytes of the scrollback, without copying the rest.
    pub fn scrollback_tail(&self, max: usize) -> Vec<u8> {
        let scrollback = lock(&self.scrollback);
        let start = scrollback.bytes.len().saturating_sub(max);
        scrollback.bytes.range(start..).copied().collect()
    }

    pub fn clear(&self) {
        *lock(&self.scrollback) = Scrollback::default();
    }

    pub fn exit_code(&self) -> Option<i32> {
        *self.exit.borrow()
    }

    pub fn exited(&self) -> watch::Receiver<Option<i32>> {
        self.exit.subscribe()
    }

    /// Child exit and PTY output completion are independent. An explicit owner
    /// close may stop observation without waiting for inherited descriptors.
    pub fn output_state(&self) -> watch::Receiver<PtyOutputState> {
        self.output_state.subscribe()
    }

    /// Whether this terminal runs a coding engine, not a plain shell.
    pub fn engine(&self) -> bool {
        self.engine
    }

    /// Changes when `write` is called. It carries a count, not the bytes.
    pub fn writes(&self) -> watch::Receiver<u64> {
        self.writes.subscribe()
    }

    /// Whether the pty's termios has `ECHO` off, so a prompt is in no-echo mode. Only
    /// unix has the mode to read; a ConPTY has none, so Windows never reports a secret.
    #[cfg(unix)]
    pub fn echo_off(&self) -> bool {
        let master = lock(&self.master);
        let Some(master) = master.as_ref() else {
            return false;
        };
        let Some(fd) = master.as_raw_fd() else {
            return false;
        };
        let mut termios: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut termios) } != 0 {
            return false;
        }
        termios.c_lflag & libc::ECHO == 0
    }

    /// ConPTY has no echo flag, so no pty on Windows is in a no-echo mode.
    #[cfg(not(unix))]
    pub fn echo_off(&self) -> bool {
        false
    }

    pub fn attached_clients(&self) -> usize {
        self.output.receiver_count()
    }

    pub fn is_alive(&self) -> bool {
        self.exit.borrow().is_none()
    }

    pub fn kill(&self) {
        self.output_state.send_replace(PtyOutputState::Closed);
        self.tree.kill();
    }
}

/// The tree goes first: this runs before the fields drop, and closing a pseudo console
/// can block on a survivor still holding its output pipe.
impl Drop for PtySession {
    fn drop(&mut self) {
        self.tree.kill();
    }
}

pub(super) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Take ownership under the lock, then run the potentially blocking control
/// destructor after unlocking. The reader must keep draining during ConPTY close.
#[cfg(any(windows, test))]
pub(super) fn retire_control<T>(slot: &Mutex<Option<T>>) {
    let control = lock(slot).take();
    drop(control);
}
