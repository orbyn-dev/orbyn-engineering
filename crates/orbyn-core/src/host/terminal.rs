//! PTY sessions, any number per thread. portable-pty uses ConPTY on Windows.
//! Output is broadcast to any attached client and kept in a bounded scrollback,
//! so a reconnecting client sees recent output. A thread's `main` terminal is the
//! one a plain socket opens; the others are named by the client.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use orbyn_contracts::TerminalInfo;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::{broadcast, watch};

use crate::credentials::EnvSecret;
use crate::error::{CoreError, Result};
use crate::host::blocks::{BlockStore, TerminalBlocks};
use crate::host::process::ProcessTree;
use crate::redaction::LiteralMasker;

const SCROLLBACK_BYTES: usize = 8 * 1024 * 1024;
const SCROLLBACK_LINES: usize = 5_000;
const MAX_TERMINALS: usize = 32;

/// How long after a resize the pty can still be redrawing that resize. ConPTY rewrites the
/// screen when its pseudo console is resized, and the repaint comes back through the reader
/// as ordinary output: no byte says it is a repaint and not the program printing. The
/// service asked for the resize, so it knows when one happened, and output that follows one
/// inside this window is taken for its repaint (measured on Windows 11: a ConPTY repaint
/// arrives 2 ms after the resize, in one read). It is a window and not an identity: a program
/// that prints this soon after a resize is read as a repaint too. The window is read once, by
/// the reader, when it takes the bytes: the answer travels with them as [`PtyChunk::repaint`].
pub(crate) const REPAINT_WINDOW: Duration = Duration::from_millis(250);

/// The terminal a thread's plain socket and a terminal-tier run use.
pub const MAIN_TERMINAL: &str = "main";

/// Recent output, cut at whichever of the byte and line limits comes first.
#[derive(Default)]
struct Scrollback {
    bytes: VecDeque<u8>,
    lines: usize,
}

impl Scrollback {
    fn push(&mut self, chunk: &[u8], max_bytes: usize, max_lines: usize) {
        self.bytes.extend(chunk.iter().copied());
        self.lines += chunk.iter().filter(|byte| **byte == b'\n').count();
        let overflow = self.bytes.len().saturating_sub(max_bytes);
        let cut: Vec<u8> = self.bytes.drain(..overflow).collect();
        self.lines -= cut.iter().filter(|byte| **byte == b'\n').count();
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
    bytes: Vec<u8>,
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
    fn with_bytes(self, bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            repaint: self.repaint,
        }
    }
}

pub struct PtySession {
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    output: broadcast::Sender<PtyChunk>,
    scrollback: Mutex<Scrollback>,
    exit: watch::Sender<Option<i32>>,
    output_state: watch::Sender<PtyOutputState>,
    blocks: Option<Arc<TerminalBlocks>>,
    /// The spec ran a coding engine, never a plain shell. W10 reads this so only an
    /// engine console can report a wait.
    engine: bool,
    /// Counts writes to the child, never the bytes. A watcher uses it as the only
    /// signal that the person wrote something, without reading what was written.
    writes: watch::Sender<u64>,
    /// When the service last resized this pty, so a watcher can tell the screen repaint a
    /// resize causes from the program's own output.
    resized: Mutex<Option<Instant>>,
    tree: ProcessTree,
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
    fn write_raw(&self, bytes: &[u8]) -> Result<()> {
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
                        rows,
                        cols,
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
    pub(crate) fn read_chunk(&self, bytes: Vec<u8>) -> PtyChunk {
        PtyChunk {
            bytes,
            repaint: self.repainting(),
        }
    }

    /// The resize record itself. The window is a clock, so a test that pins the record reads it
    /// here rather than through [`PtySession::repainting`].
    #[cfg(test)]
    fn resized_at(&self) -> Option<Instant> {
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

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Take ownership under the lock, then run the potentially blocking control
/// destructor after unlocking. The reader must keep draining during ConPTY close.
#[cfg(any(windows, test))]
fn retire_control<T>(slot: &Mutex<Option<T>>) {
    let control = lock(slot).take();
    drop(control);
}

struct Entry {
    info: TerminalInfo,
    session: Arc<PtySession>,
}

type Key = (String, String);

#[derive(Default)]
pub struct TerminalManager {
    sessions: Mutex<HashMap<Key, Entry>>,
    /// The command-block store shared by every terminal; `None` in tests that
    /// only exercise PTY output.
    blocks: Option<Arc<BlockStore>>,
}

/// What a new terminal is called and where it sits.
#[derive(Clone, Debug, Default)]
pub struct TerminalLabel {
    pub title: Option<String>,
    pub group: Option<String>,
    pub direction: Option<String>,
    pub script: Option<String>,
}

fn key(thread_id: &str, id: &str) -> Key {
    (thread_id.to_owned(), id.to_owned())
}

fn current(entry: &Entry) -> TerminalInfo {
    TerminalInfo {
        alive: entry.session.is_alive(),
        exit_code: entry.session.exit_code(),
        clients: entry.session.attached_clients(),
        ..entry.info.clone()
    }
}

impl TerminalManager {
    /// A manager whose terminals keep command blocks, redacted by the store's rules.
    pub fn with_blocks(blocks: Arc<BlockStore>) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            blocks: Some(blocks),
        }
    }

    /// Returns the thread's live main terminal, or starts one from `spec`.
    pub fn open(&self, thread_id: &str, spec: PtySpec) -> Result<Arc<PtySession>> {
        let mut sessions = lock(&self.sessions);
        if let Some(existing) = sessions
            .get(&key(thread_id, MAIN_TERMINAL))
            .filter(|entry| entry.session.is_alive())
        {
            return Ok(existing.session.clone());
        }
        let label = TerminalLabel {
            title: Some("Terminal".to_owned()),
            ..TerminalLabel::default()
        };
        let blocks = self
            .blocks
            .as_ref()
            .map(|blocks| blocks.terminal(thread_id, MAIN_TERMINAL));
        let cwd = cwd_of(&spec.cwd);
        let session = spawn(spec, None, blocks)?;
        insert(
            &mut sessions,
            thread_id,
            MAIN_TERMINAL,
            label,
            cwd,
            session.clone(),
        );
        Ok(session)
    }

    /// Starts another terminal on this thread, replacing an ended one of that id.
    pub fn open_named(
        &self,
        thread_id: &str,
        id: &str,
        label: TerminalLabel,
        spec: PtySpec,
    ) -> Result<TerminalInfo> {
        self.open_named_with(thread_id, id, label, spec, None)
    }

    /// `open_named` for a workflow run: with its environment values and the mask over its output. A terminal that runs an engine
    /// never takes these (an environment set attaches to workflow runs only).
    pub fn open_named_with(
        &self,
        thread_id: &str,
        id: &str,
        label: TerminalLabel,
        spec: PtySpec,
        secrets: Option<RunSecrets>,
    ) -> Result<TerminalInfo> {
        if secrets.is_some() && spec.engine {
            return Err(CoreError::Invalid(
                "An environment set attaches to a workflow run, never to an engine.".into(),
            ));
        }
        let mut sessions = lock(&self.sessions);
        let open = sessions
            .keys()
            .filter(|(owner, _)| owner == thread_id)
            .count();
        if open >= MAX_TERMINALS {
            return Err(CoreError::Invalid(format!(
                "A thread can hold {MAX_TERMINALS} terminals."
            )));
        }
        if let Some(entry) = sessions.remove(&key(thread_id, id)) {
            entry.session.kill();
        }
        let blocks = self
            .blocks
            .as_ref()
            .map(|blocks| blocks.terminal(thread_id, id));
        let cwd = cwd_of(&spec.cwd);
        let session = spawn(spec, secrets, blocks)?;
        let info = insert(&mut sessions, thread_id, id, label, cwd, session);
        Ok(info)
    }

    /// The live main terminal for a thread, if any.
    pub fn session(&self, thread_id: &str) -> Option<Arc<PtySession>> {
        self.named(thread_id, MAIN_TERMINAL)
            .filter(|session| session.is_alive())
    }

    /// A terminal by id, ended or not, so its last output can still be read.
    pub fn named(&self, thread_id: &str, id: &str) -> Option<Arc<PtySession>> {
        lock(&self.sessions)
            .get(&key(thread_id, id))
            .map(|entry| entry.session.clone())
    }

    /// The group a terminal belongs to, so a split can join it.
    pub fn group_of(&self, thread_id: &str, id: &str) -> Option<String> {
        lock(&self.sessions)
            .get(&key(thread_id, id))
            .map(|entry| entry.info.group.clone())
    }

    pub fn list(&self, thread_id: &str) -> Vec<TerminalInfo> {
        let sessions = lock(&self.sessions);
        let mut list: Vec<TerminalInfo> = sessions
            .iter()
            .filter(|((owner, _), _)| owner == thread_id)
            .map(|(_, entry)| current(entry))
            .collect();
        list.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        list
    }

    pub fn rename(&self, thread_id: &str, id: &str, title: &str) -> Result<TerminalInfo> {
        let mut sessions = lock(&self.sessions);
        let entry = sessions
            .get_mut(&key(thread_id, id))
            .ok_or_else(|| CoreError::NotFound("terminal".into()))?;
        title.clone_into(&mut entry.info.title);
        Ok(current(entry))
    }

    pub fn close_one(&self, thread_id: &str, id: &str) -> Result<()> {
        let entry = lock(&self.sessions)
            .remove(&key(thread_id, id))
            .ok_or_else(|| CoreError::NotFound("terminal".into()))?;
        entry.session.kill();
        Ok(())
    }

    /// Closes every terminal of a thread.
    pub fn close(&self, thread_id: &str) {
        lock(&self.sessions).retain(|(owner, _), entry| {
            let keep = owner != thread_id;
            if !keep {
                entry.session.kill();
            }
            keep
        });
    }

    /// Terminals still running, on every thread.
    pub fn count(&self) -> usize {
        lock(&self.sessions)
            .values()
            .filter(|entry| entry.session.is_alive())
            .count()
    }

    pub fn close_all(&self) {
        for (_, entry) in lock(&self.sessions).drain() {
            entry.session.kill();
        }
    }
}

fn cwd_of(path: &std::path::Path) -> Option<String> {
    let cwd = path.to_string_lossy();
    (!cwd.is_empty()).then(|| cwd.into_owned())
}

fn insert(
    sessions: &mut HashMap<Key, Entry>,
    thread_id: &str,
    id: &str,
    label: TerminalLabel,
    cwd: Option<String>,
    session: Arc<PtySession>,
) -> TerminalInfo {
    let info = TerminalInfo {
        id: id.to_owned(),
        thread_id: thread_id.to_owned(),
        title: label.title.unwrap_or_else(|| "Terminal".to_owned()),
        group: label.group.unwrap_or_else(|| id.to_owned()),
        direction: label.direction,
        alive: true,
        exit_code: None,
        clients: 0,
        script: label.script,
        created_at: crate::util::now(),
        cwd,
    };
    let entry = Entry { info, session };
    let shown = current(&entry);
    sessions.insert(key(thread_id, id), entry);
    shown
}

/// Fish asks the terminal questions at startup, and waits on the replies.
fn fish_features(program: &std::path::Path) -> Option<String> {
    if program.file_stem().and_then(|name| name.to_str()) != Some("fish") {
        return None;
    }
    Some(std::env::var("fish_features").map_or_else(
        |_| "no-query-term".to_owned(),
        |existing| format!("{existing},no-query-term"),
    ))
}

fn spawn(
    spec: PtySpec,
    secrets: Option<RunSecrets>,
    blocks: Option<Arc<TerminalBlocks>>,
) -> Result<Arc<PtySession>> {
    // A workflow run's env values are masked on the way out, and blocks read the stream before that
    // mask: a terminal that carries run secrets keeps no command blocks, so no value can sit in one.
    let blocks = if secrets.is_some() { None } else { blocks };
    fn failed(error: impl std::fmt::Display) -> CoreError {
        CoreError::Internal(format!("PTY failed: {error}"))
    }
    let pty = native_pty_system()
        .openpty(PtySize {
            rows: spec.rows.max(1),
            cols: spec.cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(failed)?;
    let mut command = CommandBuilder::new(&spec.program);
    command.args(&spec.args);
    command.cwd(&spec.cwd);
    if let Some(features) = fish_features(&spec.program) {
        command.env("fish_features", features);
    }
    let inherited = crate::host::child_env::for_terminal(spec.engine);
    for name in &inherited.remove {
        command.env_remove(name);
    }
    for (name, value) in &inherited.set {
        command.env(name, value);
    }
    let mut masker = None;
    if let Some(secrets) = secrets {
        for secret in &secrets.env {
            command.env(&secret.key, secret.expose());
        }
        masker = Some(secrets.mask);
    }
    let mut child = pty.slave.spawn_command(command).map_err(failed)?;
    drop(pty.slave);
    let pid = child.process_id().unwrap_or(0);
    let mut reader = pty.master.try_clone_reader().map_err(failed)?;
    let writer = pty.master.take_writer().map_err(failed)?;
    let (output, _) = broadcast::channel(256);
    let (exit, _) = watch::channel(None);
    let (output_state, _) = watch::channel(PtyOutputState::Reading);
    let recorder = blocks.clone();
    let (writes, _) = watch::channel(0);
    let session = Arc::new(PtySession {
        writer: Mutex::new(writer),
        master: Mutex::new(Some(pty.master)),
        output,
        scrollback: Mutex::new(Scrollback::default()),
        exit,
        output_state,
        blocks,
        engine: spec.engine,
        writes,
        resized: Mutex::new(None),
        tree: tree_for(pid),
    });
    // PTY reads block, and a blocking thread must not hold a strong reference
    // or the session would never drop.
    let reading = Arc::downgrade(&session);
    std::thread::spawn(move || {
        let mut awaiting_cursor_query = cfg!(windows);
        let mut buffer = [0u8; 8192];
        while let Ok(read) = reader.read(&mut buffer) {
            if read == 0 {
                break;
            }
            let Some(session) = reading.upgrade() else {
                break;
            };
            let mut chunk = session.read_chunk(buffer[..read].to_vec());
            if awaiting_cursor_query && take_cursor_query(&mut chunk.bytes) {
                awaiting_cursor_query = false;
                let _ = session.write_raw(CURSOR_REPLY);
            }
            // The block parser reads the unmasked stream, before the workflow mask below.
            if let Some(recorder) = &recorder {
                recorder.push(chunk.bytes());
            }
            // A workflow run's output passes its mask before any byte reaches the saved output or a frame.
            if let Some(mask) = masker.as_mut() {
                let masked = mask.push(chunk.bytes());
                if masked.is_empty() {
                    continue;
                }
                chunk = chunk.with_bytes(masked);
            }
            let mut scrollback = lock(&session.scrollback);
            scrollback.push(chunk.bytes(), SCROLLBACK_BYTES, SCROLLBACK_LINES);
            let _ = session.output.send(chunk);
        }
        if let Some(recorder) = &recorder {
            recorder.finish();
        }
        // What the mask kept back in case a value was still arriving is shown, masked, now the output has ended.
        if let Some(mask) = masker.as_mut() {
            let tail = mask.finish();
            if !tail.is_empty()
                && let Some(session) = reading.upgrade()
            {
                let mut scrollback = lock(&session.scrollback);
                let tail = session.read_chunk(tail);
                scrollback.push(tail.bytes(), SCROLLBACK_BYTES, SCROLLBACK_LINES);
                let _ = session.output.send(tail);
            }
        }
        if let Some(session) = reading.upgrade() {
            session.output_state.send_if_modified(|state| {
                if *state != PtyOutputState::Reading {
                    return false;
                }
                *state = PtyOutputState::Ended;
                true
            });
        }
    });
    let waiting = Arc::downgrade(&session);
    std::thread::spawn(move || {
        let code = child
            .wait()
            .ok()
            .map_or(-1, |status| status.exit_code() as i32);
        if let Some(session) = waiting.upgrade() {
            session.exit.send_replace(Some(code));
            // On Windows the retained HPCON itself prevents pipe EOF. Close it
            // on this waiter, never on the independent output reader: teardown
            // can emit a final frame and block until that frame is drained.
            // Exit is published first, so draining never extends input authority.
            #[cfg(windows)]
            retire_control(&session.master);
        }
    });
    Ok(session)
}

/// ConPTY asks where the cursor is before it starts the child, and the child gets
/// nothing until it hears back. A person's terminal might answer, but an engine run
/// has no terminal attached, so the session answers and the question goes no further.
const CURSOR_QUERY: &[u8] = b"\x1b[6n";
const CURSOR_REPLY: &[u8] = b"\x1b[1;1R";

fn take_cursor_query(chunk: &mut Vec<u8>) -> bool {
    let found = chunk
        .windows(CURSOR_QUERY.len())
        .position(|part| part == CURSOR_QUERY);
    if let Some(at) = found {
        chunk.drain(at..at + CURSOR_QUERY.len());
    }
    found.is_some()
}

#[cfg(unix)]
fn tree_for(pid: u32) -> ProcessTree {
    // portable-pty runs the child through setsid, so it leads its own group. A terminal keeps the group-only kill (`ProcessTree::kill`):
    // closing a tab must not reap a `nohup make &` or a disowned job that has always outlived it.
    ProcessTree::from_group(pid as i32)
}

#[cfg(windows)]
fn tree_for(pid: u32) -> ProcessTree {
    ProcessTree::from_pid(pid)
}

/// Exposed so transport can pick the shell for a plain terminal.
pub fn default_shell() -> PathBuf {
    #[cfg(windows)]
    {
        let found = |name: &str| crate::host::process::resolve(name).map(|command| command.path);
        windows_shell(found, std::env::var_os("COMSPEC"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("SHELL").map_or_else(|| "/bin/sh".into(), PathBuf::from)
    }
}

/// PowerShell if a native one is installed, then `ComSpec`. `SHELL` plays no part: Git
/// Bash exports a POSIX path there that a pseudo console cannot start.
pub fn windows_shell(
    find: impl Fn(&str) -> Option<PathBuf>,
    comspec: Option<std::ffi::OsString>,
) -> PathBuf {
    let native = |path: &PathBuf| {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com"))
    };
    ["pwsh", "powershell"]
        .iter()
        .find_map(|name| find(name).filter(native))
        .or_else(|| comspec.map(PathBuf::from))
        .unwrap_or_else(|| "cmd.exe".into())
}

/// The shell invocation that runs one command line. Windows stays on `cmd /C`, whose
/// rules a project's scripts are written for, whatever a terminal opens in.
///
/// On Windows a command that is only a quoted program path plus plain arguments (the
/// ordinary `"C:\Program Files\tool.exe" --flag` of a script) is returned as that program and
/// its argv, with no shell: the spawn layer re-quotes a `cmd /C` argument as `\"`, which
/// `cmd` does not unescape, so the quoted path could not start (#1847).
pub fn shell_command(command: &str) -> (PathBuf, Vec<std::ffi::OsString>) {
    #[cfg(windows)]
    let (shell, args) = match plain_quoted_invocation(command) {
        Some((program, args)) => (
            PathBuf::from(program),
            args.into_iter().map(Into::into).collect(),
        ),
        None => (
            std::env::var_os("COMSPEC").map_or_else(|| "cmd.exe".into(), PathBuf::from),
            vec!["/C".into(), command.into()],
        ),
    };
    #[cfg(not(windows))]
    let (shell, args) = (default_shell(), vec!["-lc".into(), command.into()]);
    (shell, args)
}

/// Splits a Windows command line that starts with a quoted `.exe`/`.com` path into the program
/// and its arguments, reading quotes as `cmd` does (they group, there is no backslash escape).
/// `None` when the line needs a shell: it does not start with a quoted program, the program is
/// a script, or any `cmd` operator or `%` expansion appears (`& | < > ^ ( ) %`), so the line
/// keeps its `cmd /C` meaning.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn plain_quoted_invocation(command: &str) -> Option<(String, Vec<String>)> {
    let line = command.trim();
    let rest = line.strip_prefix('"')?;
    let end = rest.find('"')?;
    let program = &rest[..end];
    let native = std::path::Path::new(program)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com"));
    if program.is_empty() || !native {
        return None;
    }
    let tail = &rest[end + 1..];
    if tail
        .chars()
        .any(|c| "&|<>^()%".contains(c) || c == '\n' || c == '\r')
    {
        return None;
    }
    // A program glued to its first argument (`"a.exe"b`) is not a plain invocation.
    if tail.chars().next().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let mut args = Vec::new();
    let (mut current, mut quoted, mut open) = (String::new(), false, false);
    for c in tail.chars() {
        match c {
            '"' => {
                open = !open;
                quoted = true;
            }
            c if c.is_whitespace() && !open => {
                if quoted || !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                    quoted = false;
                }
            }
            c => current.push(c),
        }
    }
    if open {
        return None;
    }
    if quoted || !current.is_empty() {
        args.push(current);
    }
    Some((program.to_string(), args))
}

/// The shell invocation for a library workflow run (docs/execution-profiles-and-library.md): a fixed
/// `/bin/sh -lc` on macOS and Linux, never the person's `$SHELL`. The run's values are quoted for a
/// POSIX shell, so a non-POSIX login shell would read them under another grammar; the shell is the
/// app's choice for these runs, as it is not a terminal the person opened. Windows keeps `cmd /C`.
pub fn library_shell_command(command: &str) -> (PathBuf, Vec<std::ffi::OsString>) {
    #[cfg(windows)]
    {
        shell_command(command)
    }
    #[cfg(not(windows))]
    {
        ("/bin/sh".into(), vec!["-lc".into(), command.into()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quoted_program_path_with_plain_arguments_runs_without_a_shell() {
        let plain = |line: &str| plain_quoted_invocation(line);
        assert_eq!(
            plain(r#""C:\Program Files\Tool\tool.exe" --flag "two words" x"#),
            Some((
                r"C:\Program Files\Tool\tool.exe".to_string(),
                vec!["--flag".into(), "two words".into(), "x".into()]
            ))
        );
        assert_eq!(
            plain(r#"  "C:\a b\T.EXE"  "#),
            Some((r"C:\a b\T.EXE".to_string(), vec![]))
        );
        assert_eq!(
            plain(r#""C:\a b\t.exe" "" y"#).map(|(_, args)| args),
            Some(vec![String::new(), "y".into()])
        );
    }

    #[test]
    fn a_line_that_needs_cmd_keeps_its_shell() {
        for line in [
            "npm test",
            r"C:\tools\a.exe --x",
            r#""C:\a b\run.cmd" x"#,
            r#""C:\a b\t.exe" x && echo done"#,
            r#""C:\a b\t.exe" > out.txt"#,
            r#""C:\a b\t.exe" %PATH%"#,
            r#""C:\a b\t.exe"x"#,
            r#""C:\a b\t.exe" "unclosed"#,
            r#""""#,
        ] {
            assert_eq!(plain_quoted_invocation(line), None, "{line}");
        }
    }

    #[test]
    fn retiring_control_drops_once_without_holding_the_slot_lock() {
        struct Probe {
            slot: std::sync::Weak<Mutex<Option<Probe>>>,
            drops: Arc<std::sync::atomic::AtomicUsize>,
        }
        impl Drop for Probe {
            fn drop(&mut self) {
                let slot = self.slot.upgrade().unwrap();
                assert!(
                    slot.try_lock().unwrap().is_none(),
                    "teardown cannot retain the control lock"
                );
                self.drops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let slot = Arc::new(Mutex::new(None));
        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        *lock(&slot) = Some(Probe {
            slot: Arc::downgrade(&slot),
            drops: drops.clone(),
        });
        retire_control(&slot);
        retire_control(&slot);
        assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_terminal_with_run_secrets_keeps_no_command_blocks() {
        let dir = crate::testing::TempDir::new();
        let spec = |engine| PtySpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "true".into()],
            cwd: dir.path().to_owned(),
            cols: 80,
            rows: 24,
            engine,
        };
        let blocks = || Some(Arc::new(TerminalBlocks::new(None, "t", "main")));
        let masker = crate::redaction::LiteralMasker::new(&[("KEY", "value-1")]).unwrap();
        let secrets = RunSecrets {
            env: Vec::new(),
            mask: masker,
        };
        let plain = spawn(spec(false), None, blocks()).unwrap();
        assert!(plain.blocks().is_some());
        let masked = spawn(spec(false), Some(secrets), blocks()).unwrap();
        assert!(masked.blocks().is_none());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn conpty_child_exit_releases_control_and_drains_output_to_eof() {
        let dir = crate::testing::TempDir::new();
        let session = spawn(
            PtySpec {
                program: std::env::var_os("ComSpec")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| "cmd.exe".into()),
                args: ["/D", "/C", "echo conpty-final-output"]
                    .into_iter()
                    .map(Into::into)
                    .collect(),
                cwd: dir.path().to_owned(),
                cols: 80,
                rows: 24,
                engine: false,
            },
            None,
            None,
        )
        .unwrap();
        let mut exit = session.exited();
        let mut output = session.output_state();
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while exit.borrow().is_none() {
                exit.changed().await.unwrap();
            }
            while *output.borrow() == PtyOutputState::Reading {
                output.changed().await.unwrap();
            }
        })
        .await
        .expect("direct-child exit must retire ConPTY while its reader drains to EOF");
        assert_eq!(session.exit_code(), Some(0));
        assert_eq!(*output.borrow(), PtyOutputState::Ended);
        assert!(lock(&session.master).is_none());
        let (replay, _) = session.attach();
        assert!(String::from_utf8_lossy(&replay).contains("conpty-final-output"));
        assert!(!session.is_alive());
    }

    /// A command that starts a console and stays in it, so a resize has a live pty to act on.
    fn keep_alive_command() -> &'static str {
        #[cfg(windows)]
        {
            "ping -n 30 127.0.0.1 >nul"
        }
        #[cfg(not(windows))]
        {
            "sleep 30"
        }
    }

    /// The repaint window is published under the terminal's control, not before taking it: a call
    /// that is still queued for the control must not have a window open, or another resize's
    /// rollback could find and close a window that call had not opened yet.
    #[tokio::test]
    async fn a_resize_publishes_its_window_under_the_control() {
        let dir = crate::testing::TempDir::new();
        let (program, args) = shell_command(keep_alive_command());
        let session = spawn(
            PtySpec {
                program,
                args,
                cwd: dir.path().to_owned(),
                cols: 80,
                rows: 24,
                engine: false,
            },
            None,
            None,
        )
        .unwrap();
        assert!(!session.repainting(), "nothing has been resized yet");
        // Held from the test, so the spawned resize cannot reach its native call.
        let control = lock(&session.master);
        let resizing = {
            let session = session.clone();
            std::thread::spawn(move || session.resize(80, 6))
        };
        // The resize is queued for the control, so its window stays unpublished: on the other
        // order it publishes before taking the control, and this sees it open.
        let deadline = Instant::now() + Duration::from_millis(250);
        while Instant::now() < deadline {
            assert!(
                session.resized_at().is_none(),
                "the window is published under the control, not before taking it"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(control);
        resizing.join().unwrap().unwrap();
        assert!(
            session.repainting(),
            "the call returns inside the window it opened"
        );
        assert!(session.resized_at().is_some());
    }

    /// A failed resize restores the record it found instead of clearing it. An older resize's
    /// window can still be live with its repaint unread: clearing it would read that repaint as
    /// the program printing and clear the item it was keeping.
    #[tokio::test]
    async fn a_failed_resize_puts_back_the_window_that_was_open() {
        let dir = crate::testing::TempDir::new();
        let (program, args) = shell_command(keep_alive_command());
        let session = spawn(
            PtySpec {
                program,
                args,
                cwd: dir.path().to_owned(),
                cols: 80,
                rows: 24,
                engine: false,
            },
            None,
            None,
        )
        .unwrap();
        session.resize(80, 6).unwrap();
        let first = session
            .resized_at()
            .expect("a resize that worked opens its window");
        // Teardown nulls the control, so the next call has nothing to resize and fails.
        retire_control(&session.master);
        let failed = session.resize(80, 8);
        assert!(failed.is_err(), "a resize with no control cannot run");
        assert_eq!(
            session.resized_at(),
            Some(first),
            "a failed call puts back the window it found, it does not clear it"
        );
        assert!(session.repainting(), "the older window is still live");
    }

    /// With no earlier window, the rollback leaves none: a failed resize must not leave a window
    /// of its own either.
    #[tokio::test]
    async fn a_failed_resize_leaves_no_window_when_none_was_open() {
        let dir = crate::testing::TempDir::new();
        let (program, args) = shell_command(keep_alive_command());
        let session = spawn(
            PtySpec {
                program,
                args,
                cwd: dir.path().to_owned(),
                cols: 80,
                rows: 24,
                engine: false,
            },
            None,
            None,
        )
        .unwrap();
        retire_control(&session.master);
        let failed = session.resize(80, 8);
        assert!(failed.is_err(), "a resize with no control cannot run");
        assert!(
            session.resized_at().is_none(),
            "a failed resize opens no window and has none to restore"
        );
        assert!(!session.repainting());
    }

    #[test]
    fn a_cursor_query_is_taken_once_and_the_rest_of_the_output_stays() {
        let mut chunk = b"\x1b[?9001h\x1b[6nready".to_vec();
        assert!(take_cursor_query(&mut chunk));
        assert_eq!(chunk, b"\x1b[?9001hready");
        assert!(!take_cursor_query(&mut chunk));
        assert_eq!(chunk, b"\x1b[?9001hready");
    }

    #[test]
    fn windows_prefers_a_native_powershell_and_never_a_script_or_posix_path() {
        let comspec = || Some("C:\\Windows\\cmd.exe".into());
        let installed = |pwsh: Option<&str>, windows: Option<&str>| {
            let (pwsh, windows) = (pwsh.map(PathBuf::from), windows.map(PathBuf::from));
            move |name: &str| {
                if name == "pwsh" {
                    pwsh.clone()
                } else {
                    windows.clone()
                }
            }
        };
        assert_eq!(
            windows_shell(
                installed(Some("C:/p/pwsh.exe"), Some("C:/w/powershell.exe")),
                comspec()
            ),
            PathBuf::from("C:/p/pwsh.exe")
        );
        assert_eq!(
            windows_shell(
                installed(Some("C:/p/pwsh.cmd"), Some("C:/w/powershell.exe")),
                comspec()
            ),
            PathBuf::from("C:/w/powershell.exe"),
            "a shim is not a shell"
        );
        assert_eq!(
            windows_shell(installed(None, None), comspec()),
            PathBuf::from("C:\\Windows\\cmd.exe")
        );
        assert_eq!(
            windows_shell(installed(None, None), None),
            PathBuf::from("cmd.exe")
        );
    }

    #[test]
    fn scrollback_is_cut_at_lines_and_at_bytes() {
        let mut back = Scrollback::default();
        back.push(b"one\ntwo\nthree\n", 100, 2);
        assert_eq!(
            back.bytes.iter().copied().collect::<Vec<u8>>(),
            b"two\nthree\n"
        );
        assert_eq!(back.lines, 2);
        let mut back = Scrollback::default();
        back.push(b"aaaa\nbbbb\n", 6, 100);
        assert_eq!(back.bytes.iter().copied().collect::<Vec<u8>>(), b"\nbbbb\n");
        assert_eq!(back.lines, 2);
    }

    #[test]
    fn only_fish_gets_the_startup_flag() {
        assert!(fish_features(std::path::Path::new("/bin/zsh")).is_none());
        let flag = fish_features(std::path::Path::new("/usr/bin/fish")).unwrap();
        assert!(flag.ends_with("no-query-term"));
    }

    #[tokio::test]
    async fn terminal_info_records_starting_cwd_for_each_terminal() {
        let dir_a = crate::testing::TempDir::new();
        let dir_b = crate::testing::TempDir::new();
        let manager = TerminalManager::default();
        let make_spec = |cwd: PathBuf| {
            let (program, args) = shell_command(keep_alive_command());
            PtySpec {
                program,
                args,
                cwd,
                cols: 80,
                rows: 24,
                engine: false,
            }
        };
        let label = |title: &str| TerminalLabel {
            title: Some(title.to_owned()),
            group: Some("g1".to_owned()),
            direction: None,
            script: None,
        };
        let first = manager
            .open_named(
                "th",
                "t1",
                label("dev"),
                make_spec(dir_a.path().to_owned()),
            )
            .unwrap();
        let second = manager
            .open_named(
                "th",
                "t2",
                label("dev"),
                make_spec(dir_b.path().to_owned()),
            )
            .unwrap();
        let expected_a = Some(dir_a.path().to_string_lossy().into_owned());
        let expected_b = Some(dir_b.path().to_string_lossy().into_owned());
        assert_eq!(first.cwd, expected_a);
        assert_eq!(second.cwd, expected_b);
        assert_ne!(first.cwd, second.cwd);

        let listed = manager.list("th");
        assert_eq!(listed.len(), 2);
        assert_eq!(
            listed
                .iter()
                .find(|info| info.id == "t1")
                .and_then(|info| info.cwd.as_ref()),
            expected_a.as_ref()
        );
        assert_eq!(
            listed
                .iter()
                .find(|info| info.id == "t2")
                .and_then(|info| info.cwd.as_ref()),
            expected_b.as_ref()
        );

        manager
            .open("th", make_spec(dir_a.path().to_owned()))
            .unwrap();
        let main = manager
            .list("th")
            .into_iter()
            .find(|info| info.id == MAIN_TERMINAL)
            .unwrap();
        assert_eq!(main.cwd, expected_a);
        assert_eq!(cwd_of(std::path::Path::new("")), None);

        manager.close_all();
    }
}
