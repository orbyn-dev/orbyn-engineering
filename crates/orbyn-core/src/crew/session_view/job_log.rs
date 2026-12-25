//! Live tail read for a recorded background job's log.
//!
//! The only path ever opened is the `logPath` reported in the `background.task.*` events of the
//! selected thread or one of its known worker threads. The request names a job, never a path.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use orbyn_contracts::{AgUiEvent, CrewGoal, CrewJobLog, ThreadBotsResponse};

use super::EVENT_TAIL;
use crate::app::Core;
use crate::crew::guard::redact;
use crate::error::{CoreError, Result};

/// The most raw log bytes one poll reads from the end, and the most it can return.
const LOG_WINDOW: u64 = 64 * 1024;

impl Core {
    /// The selected thread's known job threads: itself first, then channel bots' workers and
    /// goal-attempt workers. The session view folds jobs over the same scope; only these
    /// threads' recorded events can name a job or its log path.
    pub(super) fn session_job_threads(
        &self,
        thread_id: &str,
        channel: &ThreadBotsResponse,
        goal: Option<&CrewGoal>,
    ) -> (BTreeMap<String, String>, Vec<String>) {
        let mut task_workers: BTreeMap<String, String> = BTreeMap::new();
        if let Some(goal) = goal {
            for attempt in &goal.attempts {
                if let Ok(Some(run)) = self.store.crew_run(&attempt.task_id)
                    && let Some(worker) = run.worker_thread_id
                {
                    task_workers.insert(attempt.task_id.clone(), worker);
                }
            }
        }
        let mut threads: Vec<String> = vec![thread_id.to_owned()];
        for bot in &channel.bots {
            if let Some(worker) = bot.worker_thread_id.as_deref()
                && !threads.iter().any(|t| t == worker)
            {
                threads.push(worker.to_owned());
            }
        }
        for worker in task_workers.values() {
            if !threads.iter().any(|t| t == worker) {
                threads.push(worker.clone());
            }
        }
        (task_workers, threads)
    }

    /// One bounded, redacted poll of a background job's recorded log for a thread-scoped view.
    ///
    /// `cursor` is the raw byte offset returned as `next_cursor` by the previous poll. An absent,
    /// negative, non-numeric or huge cursor is treated as a first poll: the tail window comes
    /// back, with `truncated` true when earlier bytes were skipped. A job not recorded on the
    /// selected thread or its known worker threads is not found; a known job with no readable
    /// log answers honestly with `available: false`.
    pub fn crew_thread_job_log(
        &self,
        thread_id: &str,
        job_id: &str,
        cursor: Option<u64>,
    ) -> Result<CrewJobLog> {
        self.crew_preview_only()?;
        if thread_id.trim().is_empty() {
            return Err(CoreError::Invalid("thread_id must not be empty".into()));
        }
        if job_id.trim().is_empty() {
            return Err(CoreError::Invalid("job_id must not be empty".into()));
        }
        let _thread = self.store.thread(thread_id)?;
        let channel = self.crew_thread_bots(thread_id)?;
        let goal = channel.goal.clone();
        let (_, threads) = self.session_job_threads(thread_id, &channel, goal.as_ref());
        let mut seen = false;
        let mut ended = false;
        let mut log_path: Option<String> = None;
        for id in &threads {
            for row in self.store.thread_event_tail(id, EVENT_TAIL)? {
                let AgUiEvent::Custom { name, value } = &row.event else {
                    continue;
                };
                if !matches!(
                    name.as_str(),
                    "background.task.started"
                        | "background.task.progress"
                        | "background.task.ended"
                ) {
                    continue;
                }
                if value["taskId"].as_str() != Some(job_id) {
                    continue;
                }
                seen = true;
                if name == "background.task.ended" {
                    ended = true;
                }
                if let Some(path) = value["logPath"].as_str().filter(|path| !path.is_empty()) {
                    log_path = Some(path.to_owned());
                }
            }
        }
        if !seen {
            return Err(CoreError::NotFound(format!("background job {job_id}")));
        }
        let Some(path) = log_path else {
            return Ok(unavailable(ended));
        };
        Ok(read_log(&path, cursor, ended))
    }
}

fn unavailable(ended: bool) -> CrewJobLog {
    CrewJobLog {
        text: String::new(),
        next_cursor: 0,
        truncated: false,
        ended,
        available: false,
    }
}

/// The largest prefix of `bytes` that does not end inside a UTF-8 sequence, so a cursor never
/// lands between a multibyte character's bytes. Invalid bytes in the middle stay for lossy decode.
fn complete_prefix(bytes: &[u8]) -> usize {
    let len = bytes.len();
    // Walk back over at most 3 trailing continuation bytes (10xxxxxx) to locate the leading byte
    // of a potentially truncated UTF-8 character at the end of the buffer.
    let mut pos = len;
    while pos > 0 && len - pos < 3 && (bytes[pos - 1] & 0xC0) == 0x80 {
        pos -= 1;
    }
    if pos == 0 {
        return len;
    }
    let lead = pos - 1;
    match std::str::from_utf8(&bytes[lead..]) {
        Err(err) if err.error_len().is_none() => lead,
        _ => len,
    }
}

/// Reads a bounded tail from a recorded log file. Only an absolute path to a regular file that is
/// not itself a symlink is opened; every failure answers `available: false`, never an error.
fn read_log(raw: &str, cursor: Option<u64>, ended: bool) -> CrewJobLog {
    let path = Path::new(raw);
    if !path.is_absolute() {
        return unavailable(ended);
    }
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return unavailable(ended);
    };
    if !metadata.file_type().is_file() {
        return unavailable(ended);
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return unavailable(ended);
    };
    let Ok(opened) = file.metadata() else {
        return unavailable(ended);
    };
    if !opened.file_type().is_file() {
        return unavailable(ended);
    }
    let size = opened.len();
    let window_start = size.saturating_sub(LOG_WINDOW);
    let (start, truncated) = match cursor {
        Some(cursor) if cursor <= size && cursor >= window_start => (cursor, false),
        Some(cursor) if cursor <= size => (window_start, true),
        _ => (window_start, window_start > 0),
    };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return unavailable(ended);
    }
    let mut bytes = Vec::new();
    if (&mut file)
        .take(LOG_WINDOW)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return unavailable(ended);
    }
    // The window head can land inside a multibyte character; start at the next character.
    let mut begin = 0;
    while begin < bytes.len() && bytes[begin] & 0xC0 == 0x80 {
        begin += 1;
    }
    let body = &bytes[begin..];
    let end = complete_prefix(body);
    let text = redact(&String::from_utf8_lossy(&body[..end]));
    CrewJobLog {
        text,
        next_cursor: start + (begin + end) as u64,
        truncated,
        ended,
        available: true,
    }
}

#[cfg(test)]
mod tests {
    use super::complete_prefix;

    #[test]
    fn complete_prefix_trims_trailing_partial_utf8_after_ascii_or_complete_chars() {
        assert_eq!(complete_prefix(b"ab\xE2\x82"), 2);
        assert_eq!(complete_prefix(b"ab\xC2"), 2);
        assert_eq!(complete_prefix(b"\xC2\xA2\xC2"), 2);
        assert_eq!(complete_prefix(b"x\xF0\x9F\x98"), 1);
        assert_eq!(complete_prefix(b"x\xF0\x9F\x98\x80"), 5);
        assert_eq!(complete_prefix(b"ascii"), 5);
        assert_eq!(complete_prefix(b""), 0);
        // Invalid byte sequences that can never complete stay for lossy decode.
        assert_eq!(complete_prefix(b"\x80\x80"), 2);
        assert_eq!(complete_prefix(b"a\xE0\x80"), 3);
    }
}
