use std::io::Read;
use std::sync::{Arc, Mutex};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use tokio::sync::{broadcast, watch};

#[cfg(windows)]
use super::pty::retire_control;
use super::pty::{
    PtyOutputState, PtySession, PtySpec, RunSecrets, SCROLLBACK_BYTES, SCROLLBACK_LINES,
    Scrollback, lock,
};
use crate::blocks::TerminalBlocks;
use crate::process::ProcessTree;
use orbyn_util::error::{CoreError, Result};

/// Fish asks the terminal questions at startup, and waits on the replies.
pub(super) fn fish_features(program: &std::path::Path) -> Option<String> {
    if program.file_stem().and_then(|name| name.to_str()) != Some("fish") {
        return None;
    }
    Some(std::env::var("fish_features").map_or_else(
        |_| "no-query-term".to_owned(),
        |existing| format!("{existing},no-query-term"),
    ))
}

pub(super) fn spawn(
    spec: PtySpec,
    secrets: Option<RunSecrets>,
    blocks: Option<Arc<TerminalBlocks>>,
    browser: bool,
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
    let inherited = crate::child_env::for_terminal(spec.engine);
    for name in &inherited.remove {
        command.env_remove(name);
    }
    for (name, value) in &inherited.set {
        command.env(name, value);
    }
    let browser =
        super::browser::Bridge::install(&mut command, browser && !spec.engine && secrets.is_none());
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
        browser: browser.map(|mut bridge| {
            bridge.pid = pid;
            bridge
        }),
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

pub(super) fn take_cursor_query(chunk: &mut Vec<u8>) -> bool {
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
