use orbyn_contracts::ShellEvent;
use serde::{Deserialize, Serialize};

use crate::error::MobileError;

/// Maximum allowed byte size of a single buffered SSE frame (`1 MiB`).
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Decoded event emitted by [`SseParser`] and [`crate::MobileClient::stream_events`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
pub enum MobileEvent {
    Shell(ShellEvent),
    Custom {
        event_type: Option<String>,
        id: Option<String>,
        data: String,
    },
    KeepAlive,
}

/// Incremental, bounded Server-Sent Events (SSE) parser.
#[derive(Debug, Default)]
pub struct SseParser {
    line_buf: Vec<u8>,
    skip_leading_lf: bool,
    started: bool,
    frame_bytes: usize,
    event_type: Option<String>,
    frame_id: Option<String>,
    last_event_id: Option<String>,
    retry_ms: Option<u64>,
    data: String,
    has_data: bool,
    saw_comment: bool,
}

impl SseParser {
    /// Creates a new incremental SSE parser bounded by [`MAX_FRAME_BYTES`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the most recent valid `id:` observed on the stream.
    pub fn last_event_id(&self) -> Option<&str> {
        self.last_event_id.as_deref()
    }

    /// Returns the most recent valid `retry:` duration in milliseconds.
    pub fn retry_ms(&self) -> Option<u64> {
        self.retry_ms
    }

    /// Feeds an arbitrary chunk of bytes into the parser and returns all completed events.
    pub fn push_chunk(&mut self, chunk: &[u8]) -> Result<Vec<MobileEvent>, MobileError> {
        let mut events = Vec::new();
        for &byte in chunk {
            if self.skip_leading_lf {
                self.skip_leading_lf = false;
                if byte == b'\n' {
                    continue;
                }
            }

            if byte == b'\r' {
                self.skip_leading_lf = true;
                self.process_line(&mut events)?;
            } else if byte == b'\n' {
                self.process_line(&mut events)?;
            } else {
                let candidate_size = self
                    .frame_bytes
                    .saturating_add(self.line_buf.len())
                    .saturating_add(1);
                if candidate_size > MAX_FRAME_BYTES {
                    return Err(MobileError::SseFrameTooLarge {
                        size: candidate_size,
                        limit: MAX_FRAME_BYTES,
                    });
                }
                self.line_buf.push(byte);
            }
        }
        Ok(events)
    }

    fn process_line(&mut self, events: &mut Vec<MobileEvent>) -> Result<(), MobileError> {
        let mut raw = std::mem::take(&mut self.line_buf);
        if !self.started {
            self.started = true;
            if raw.starts_with(b"\xEF\xBB\xBF") {
                raw.drain(..3);
            }
        }

        let line = String::from_utf8(raw)
            .map_err(|err| MobileError::Decode(format!("invalid UTF-8 in SSE frame: {err}")))?;

        if line.is_empty() {
            if let Some(event) = self.dispatch_frame() {
                events.push(event);
            }
            return Ok(());
        }

        let next_size = self
            .frame_bytes
            .saturating_add(line.len())
            .saturating_add(1);
        if next_size > MAX_FRAME_BYTES {
            return Err(MobileError::SseFrameTooLarge {
                size: next_size,
                limit: MAX_FRAME_BYTES,
            });
        }
        self.frame_bytes = next_size;

        if line.starts_with(':') {
            self.saw_comment = true;
            return Ok(());
        }

        let (field, value) = match line.split_once(':') {
            Some((name, rest)) => (name, rest.strip_prefix(' ').unwrap_or(rest)),
            None => (line.as_str(), ""),
        };

        match field {
            "data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            "event" => {
                self.event_type = if value.is_empty() {
                    None
                } else {
                    Some(value.to_owned())
                };
            }
            "id" => {
                if !value.contains('\0') {
                    self.last_event_id = Some(value.to_owned());
                    self.frame_id = Some(value.to_owned());
                }
            }
            "retry" => {
                if !value.is_empty()
                    && value.bytes().all(|b| b.is_ascii_digit())
                    && let Ok(ms) = value.parse::<u64>()
                {
                    self.retry_ms = Some(ms);
                }
            }
            _ => {}
        }

        Ok(())
    }

    fn dispatch_frame(&mut self) -> Option<MobileEvent> {
        self.frame_bytes = 0;
        let has_data = std::mem::take(&mut self.has_data);
        let saw_comment = std::mem::take(&mut self.saw_comment);
        let event_type = self.event_type.take();
        let frame_id = self.frame_id.take();
        let data = std::mem::take(&mut self.data);

        if has_data {
            if matches!(
                event_type.as_deref(),
                None | Some("message") | Some("shell")
            ) && let Ok(shell_event) = serde_json::from_str::<ShellEvent>(&data)
            {
                return Some(MobileEvent::Shell(shell_event));
            }
            return Some(MobileEvent::Custom {
                event_type,
                id: frame_id,
                data,
            });
        }

        if saw_comment {
            return Some(MobileEvent::KeepAlive);
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_crlf_multiline_and_arbitrary_byte_chunks() {
        let payload = concat!(
            ": keep-alive\r\n\r\n",
            "id: 42\r\n",
            "retry: 2500\r\n",
            "event: custom.notice\r\n",
            "data: line one\r\n",
            "data: line two\r\n\r\n",
            "data: {\"type\":\"data_changed\",\"what\":\"approvals\"}\n\n"
        );
        let mut parser = SseParser::new();
        let mut events = Vec::new();
        for chunk in payload.as_bytes().chunks(3) {
            events.extend(parser.push_chunk(chunk).expect("valid SSE chunks"));
        }

        assert_eq!(parser.last_event_id(), Some("42"));
        assert_eq!(parser.retry_ms(), Some(2500));
        assert_eq!(events.len(), 3);
        assert_eq!(events[0], MobileEvent::KeepAlive);
        assert_eq!(
            events[1],
            MobileEvent::Custom {
                event_type: Some("custom.notice".to_owned()),
                id: Some("42".to_owned()),
                data: "line one\nline two".to_owned(),
            }
        );
        assert_eq!(
            events[2],
            MobileEvent::Shell(ShellEvent::DataChanged {
                what: "approvals".to_owned(),
            })
        );
    }

    #[test]
    fn rejects_frames_exceeding_max_frame_bytes() {
        let mut parser = SseParser::new();
        let oversized = vec![b'a'; MAX_FRAME_BYTES + 1];
        let err = parser
            .push_chunk(&oversized)
            .expect_err("oversized SSE line should fail");
        assert!(matches!(err, MobileError::SseFrameTooLarge { .. }));
    }
}
