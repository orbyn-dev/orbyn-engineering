//! Incremental Server-Sent Events (SSE) frame parser for `GET /api/stream`.

/// A single decoded SSE event frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub id: Option<String>,
    pub event: Option<String>,
    pub data: String,
    pub retry_ms: Option<u64>,
}

/// Incremental UTF-8 SSE parser supporting arbitrary chunk boundaries and `\r\n` / `\n` endings.
#[derive(Debug, Default)]
pub struct SseParser {
    line_buf: String,
    current_id: Option<String>,
    current_event: Option<String>,
    current_data: Vec<String>,
    current_retry_ms: Option<u64>,
}

impl SseParser {
    /// Creates an empty SSE parser.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a chunk of UTF-8 text and returns any complete [`SseEvent`] frames produced.
    pub fn push_chunk(&mut self, chunk: &str) -> Vec<SseEvent> {
        self.line_buf.push_str(chunk);
        let mut events = Vec::new();

        while let Some(newline_idx) = self.line_buf.find('\n') {
            let mut line = self.line_buf.drain(..=newline_idx).collect::<String>();
            if line.ends_with('\n') {
                line.pop();
            }
            if line.ends_with('\r') {
                line.pop();
            }

            if line.is_empty() {
                if let Some(evt) = self.flush_event() {
                    events.push(evt);
                }
            } else {
                self.parse_field_line(&line);
            }
        }

        events
    }

    /// Flushes any buffered event when the underlying stream ends cleanly.
    pub fn finish(&mut self) -> Option<SseEvent> {
        if !self.line_buf.is_empty() {
            let line = std::mem::take(&mut self.line_buf);
            let trimmed = line.trim_end_matches('\r');
            if !trimmed.is_empty() {
                self.parse_field_line(trimmed);
            }
        }
        self.flush_event()
    }

    fn parse_field_line(&mut self, line: &str) {
        if line.starts_with(':') {
            return;
        }
        let (field, raw_value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };

        match field {
            "event" => self.current_event = Some(raw_value.to_owned()),
            "data" => self.current_data.push(raw_value.to_owned()),
            "id" => {
                if !raw_value.contains('\0') {
                    self.current_id = Some(raw_value.to_owned());
                }
            }
            "retry" => {
                if let Ok(ms) = raw_value.parse::<u64>() {
                    self.current_retry_ms = Some(ms);
                }
            }
            _ => {}
        }
    }

    fn flush_event(&mut self) -> Option<SseEvent> {
        let has_payload = !self.current_data.is_empty()
            || self.current_event.is_some()
            || self.current_id.is_some()
            || self.current_retry_ms.is_some();
        if !has_payload {
            return None;
        }

        let data = self.current_data.join("\n");
        self.current_data.clear();
        Some(SseEvent {
            id: self.current_id.take(),
            event: self.current_event.take(),
            data,
            retry_ms: self.current_retry_ms.take(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_incremental_chunks_multiline_data_and_comments() {
        let mut parser = SseParser::new();

        let e1 = parser.push_chunk(": keep-alive\n\nevent: open\nid: 42\ndata: {\"stream\":\"s1\"");
        assert!(e1.is_empty());

        let e2 = parser.push_chunk("}\r\nretry: 2500\r\n\r\ndata: line1\ndata: line2\n\n");
        assert_eq!(e2.len(), 2);

        assert_eq!(e2[0].event.as_deref(), Some("open"));
        assert_eq!(e2[0].id.as_deref(), Some("42"));
        assert_eq!(e2[0].data, "{\"stream\":\"s1\"}");
        assert_eq!(e2[0].retry_ms, Some(2500));

        assert_eq!(e2[1].event, None);
        assert_eq!(e2[1].data, "line1\nline2");
    }
}
