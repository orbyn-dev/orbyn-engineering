use orbyn_contracts::ApiError;
use serde::Deserialize;
use thiserror::Error;

/// Errors returned by the mobile FFI client, configuration validator, SSE parser, and bridge.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MobileError {
    #[error("invalid endpoint: {0}")]
    InvalidEndpoint(String),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("transport error: {0}")]
    Transport(String),

    #[error("HTTP {status} ({code}): {message}")]
    Http {
        status: u16,
        code: String,
        message: String,
    },

    #[error("decode error: {0}")]
    Decode(String),

    #[error("SSE frame exceeded {limit} bytes ({size} bytes)")]
    SseFrameTooLarge { size: usize, limit: usize },

    #[error("SSE stream closed")]
    StreamClosed,
}

impl From<reqwest::Error> for MobileError {
    fn from(err: reqwest::Error) -> Self {
        Self::Transport(err.without_url().to_string())
    }
}

#[derive(Deserialize)]
struct PartialApiError {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

impl MobileError {
    /// Maps an HTTP error status and raw response body into a structured [`MobileError::Http`].
    ///
    /// Parses `orbynd`'s [`ApiError`] payload or partial `{ code, message }` JSON without panicking,
    /// falling back to trimmed plain text or a status message when the body is not JSON.
    pub fn from_http_response(status: u16, body: &[u8]) -> Self {
        if let Ok(api_err) = serde_json::from_slice::<ApiError>(body) {
            return Self::Http {
                status,
                code: fallback_code(status, &api_err.code),
                message: fallback_message(status, &api_err.message),
            };
        }

        if let Ok(partial) = serde_json::from_slice::<PartialApiError>(body) {
            let code = partial
                .code
                .as_deref()
                .map_or_else(|| format!("http_{status}"), |c| fallback_code(status, c));
            let message = partial
                .message
                .as_deref()
                .map_or_else(|| format!("HTTP {status}"), |m| fallback_message(status, m));
            return Self::Http {
                status,
                code,
                message,
            };
        }

        let raw_text = String::from_utf8_lossy(body);
        let trimmed = raw_text.trim();
        let message = if trimmed.is_empty() {
            format!("HTTP {status}")
        } else {
            trimmed.chars().take(512).collect()
        };

        Self::Http {
            status,
            code: format!("http_{status}"),
            message,
        }
    }
}

fn fallback_code(status: u16, code: &str) -> String {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        format!("http_{status}")
    } else {
        trimmed.to_owned()
    }
}

fn fallback_message(status: u16, message: &str) -> String {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        format!("HTTP {status}")
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_orbynd_api_error() {
        let body = br#"{"code":"person_required","message":"This action needs the person at the desktop app.","detail":{"extra":1}}"#;
        let err = MobileError::from_http_response(403, body);
        assert_eq!(
            err,
            MobileError::Http {
                status: 403,
                code: "person_required".to_owned(),
                message: "This action needs the person at the desktop app.".to_owned(),
            }
        );
    }

    #[test]
    fn parses_partial_json_error_without_panicking() {
        let err = MobileError::from_http_response(500, br#"{"message":"boom"}"#);
        assert_eq!(
            err,
            MobileError::Http {
                status: 500,
                code: "http_500".to_owned(),
                message: "boom".to_owned(),
            }
        );
    }

    #[test]
    fn falls_back_cleanly_for_non_json_and_empty_bodies() {
        let text_err = MobileError::from_http_response(502, b"Bad Gateway");
        assert_eq!(
            text_err,
            MobileError::Http {
                status: 502,
                code: "http_502".to_owned(),
                message: "Bad Gateway".to_owned(),
            }
        );

        let empty_err = MobileError::from_http_response(401, b"   ");
        assert_eq!(
            empty_err,
            MobileError::Http {
                status: 401,
                code: "http_401".to_owned(),
                message: "HTTP 401".to_owned(),
            }
        );
    }
}
