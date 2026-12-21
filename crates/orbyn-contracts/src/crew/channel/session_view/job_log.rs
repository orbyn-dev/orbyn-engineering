//! Bounded background-job log poll contract for the thread session view.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// One bounded, redacted poll of a recorded background job's log. Only a log path recorded by a
/// `background.task.*` event of the selected thread or its known worker threads is ever read;
/// the request names a job, never a path.
pub struct CrewJobLog {
    /// Redacted UTF-8 text: the delta since the request's cursor, or the tail window on a first
    /// poll (or on a reset when the cursor is behind the window or beyond the file).
    pub text: String,
    /// Raw byte offset in the log file to pass as `?cursor=` on the next poll.
    #[ts(type = "number")]
    pub next_cursor: u64,
    /// True when earlier bytes were skipped (first poll of a log over 64 KiB, a cursor behind the
    /// 64 KiB window, or a reset); replace the shown buffer with `text` instead of appending.
    pub truncated: bool,
    /// True when a `background.task.ended` event for this job was recorded, even when its log is
    /// unavailable.
    pub ended: bool,
    /// False when no log path was recorded or the file is missing, a symlink, not regular or
    /// unreadable; then `text` is empty and `next_cursor` is 0.
    pub available: bool,
}
}
