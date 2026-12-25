use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Serialize, Serializer};
use serde_json::{Value, json};

/// How long the service has to answer each of the two requests.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) const ID_LIMIT: usize = 128;
pub(super) const COMMAND_LIMIT: usize = 2000;
const NAME_LIMIT: usize = 200;
const TITLE_LIMIT: usize = 400;
pub(super) const CODE_LIMIT: usize = 32;

pub const DIALOG_TITLE: &str = "Approve this command once?";
pub const APPROVE_LABEL: &str = "Approve once";
pub const CANCEL_LABEL: &str = "Cancel";
/// How long the person has to answer an open dialog. A hold waits 10 minutes for the person, so a later answer would be refused anyway.
pub const PERSON_LIMIT: Duration = Duration::from_secs(10 * 60);

const fn same_text(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut at = 0;
    while at < a.len() {
        if a[at] != b[at] {
            return false;
        }
        at += 1;
    }
    true
}
// A dismissal reads as the Cancel label, so the two labels must never be the same.
const _: () = assert!(!same_text(APPROVE_LABEL, CANCEL_LABEL));

const DIALOG_FOOTER: &str = "This approves this one command. It cannot be reused.";

/// Why `crew_presence` gave no nonce. The page gets [`PresenceError::code`]; no variant holds a nonce.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresenceError {
    /// The hold id is empty, too long or has characters an id never has.
    InvalidHold,
    /// The caller is not the bundled app's main window.
    Forbidden,
    /// Another approval is open.
    Busy,
    /// No service is running to ask.
    Unavailable,
    /// The service did not answer in time.
    Timeout,
    /// The person did not click Approve once.
    Cancelled,
    /// The service refused, with its code (`presence_refused:<code>`).
    Refused(String),
    /// The service's answer was not what was asked for, or held text a dialog must not show.
    InvalidAnswer,
    /// The dialog could not be shown.
    Dialog,
    /// The operating system gave no random bytes.
    Nonce,
}

impl PresenceError {
    /// The stable string the page matches on.
    pub fn code(&self) -> String {
        match self {
            Self::InvalidHold => "invalid_hold".into(),
            Self::Forbidden => "forbidden".into(),
            Self::Busy => "busy".into(),
            Self::Unavailable => "unavailable".into(),
            Self::Timeout => "timeout".into(),
            Self::Cancelled => "cancelled".into(),
            Self::Refused(code) => format!("presence_refused:{code}"),
            Self::InvalidAnswer => "invalid_answer".into(),
            Self::Dialog => "dialog_failed".into(),
            Self::Nonce => "nonce_failed".into(),
        }
    }

    /// A refusal from the service, with a code that is only lowercase letters and underscores.
    pub(super) fn refused(code: &str) -> Self {
        let clean = !code.is_empty()
            && code.len() <= CODE_LIMIT
            && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
        Self::Refused(if clean { code } else { "unknown" }.into())
    }
}

impl std::fmt::Display for PresenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.code())
    }
}

impl std::error::Error for PresenceError {}

impl Serialize for PresenceError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.code())
    }
}

/// A hold id the service could have made: short, and letters, digits, `-` and `_` only.
pub fn valid_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= ID_LIMIT
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A character that draws nothing or changes how the text around it draws: controls, soft hyphen, zero-width and bidi marks, line and
/// paragraph separators, invisible operators, Hangul fillers, variation selectors, the byte order mark, tag characters. The same set the
/// service turns into a visible mark (copied, not shared), so one arriving here means the text was not made for a plain dialog.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
            | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFC}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
            // Format characters the service's set does not list yet.
            | '\u{0600}'..='\u{0605}' | '\u{06DD}' | '\u{070F}' | '\u{08E2}' | '\u{13430}'..='\u{1343F}')
}

/// What the service says a hold is. The dialog shows these and the grant is bound to the ids and the hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hold {
    pub hold_id: String,
    pub thread_id: String,
    pub task_id: String,
    pub command_shown: String,
    pub command_sha256: String,
    pub worker_name: String,
    pub task_title: String,
    pub truncated: bool,
}

impl Hold {
    /// Whether this is a hold the shell may show: the ids and the hash have the shape of the service's, the text has no control,
    /// bidirectional, zero-width or format character (the service turns them into visible marks, so one here would be a line or an order it did not mean) and nothing is too long
    /// for a dialog.
    pub fn is_showable(&self) -> bool {
        let fits = |text: &str, limit: usize| text.chars().count() <= limit;
        let plain = |text: &str| !text.chars().any(invisible);
        valid_id(&self.hold_id)
            && valid_id(&self.thread_id)
            && valid_id(&self.task_id)
            && !self.command_sha256.is_empty()
            && self.command_sha256.len() <= ID_LIMIT
            && self.command_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && !self.command_shown.is_empty()
            && fits(&self.command_shown, COMMAND_LIMIT)
            && fits(&self.worker_name, NAME_LIMIT)
            && fits(&self.task_title, TITLE_LIMIT)
            && plain(&self.command_shown)
            && plain(&self.worker_name)
            && plain(&self.task_title)
    }
}

/// The body of the dialog, as plain text: the command exactly as the service gave it (with an ellipsis if it was cut), the worker,
/// the task and what the click does. Nothing here is escaped or interpreted; it never mentions a time limit.
pub fn dialog_body(hold: &Hold) -> String {
    let cut = if hold.truncated { "\u{2026}" } else { "" };
    format!(
        "{}{}\n\nWorker: {}\nTask: {}\n\n{}",
        hold.command_shown, cut, hold.worker_name, hold.task_title, DIALOG_FOOTER
    )
}

/// `text` made safe for a dialog that reads its text as a printf format. rfd's GTK 3 backend (every platform but macOS and Windows)
/// hands the description to `gtk_message_dialog_format_secondary_text` with no arguments, so a lone `%` in a command would read memory
/// or change what the person sees. Doubling every `%` makes it a literal one.
pub fn double_percent(text: &str) -> String {
    text.replace('%', "%%")
}

/// The body as the platform's dialog needs it: unchanged on macOS and Windows, where it is plain text and a doubled `%` would show,
/// percent-escaped elsewhere.
pub fn platform_body(body: String) -> String {
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        body
    } else {
        double_percent(&body)
    }
}

/// The line that asks the service what a hold is.
pub fn describe_line(request_id: &str, hold_id: &str) -> Value {
    json!({ "type": "presence_describe", "request_id": request_id, "hold_id": hold_id })
}

/// The line that records the person's approval, bound to exactly what the service described.
pub fn grant_line(request_id: &str, nonce: &Nonce, hold: &Hold) -> Value {
    json!({
        "type": "presence_grant",
        "request_id": request_id,
        "nonce": nonce.as_str(),
        "hold_id": hold.hold_id,
        "thread_id": hold.thread_id,
        "task_id": hold.task_id,
        "command_sha256": hold.command_sha256,
    })
}

/// The one-time proof, 16 random bytes as 32 lowercase hex characters. It cannot be printed or copied by accident: `Debug` and
/// `Display` show nothing of it, and its bytes are zeroed when it is dropped.
pub struct Nonce([u8; 32]);

impl Nonce {
    /// A fresh nonce from the operating system's random source.
    pub fn mint() -> Result<Self, PresenceError> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| PresenceError::Nonce)?;
        let nonce = Self::from_bytes(&random);
        wipe(&mut random);
        Ok(nonce)
    }

    pub(super) fn from_bytes(bytes: &[u8; 16]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut text = [0u8; 32];
        for (at, byte) in bytes.iter().enumerate() {
            text[at * 2] = HEX[usize::from(byte >> 4)];
            text[at * 2 + 1] = HEX[usize::from(byte & 0x0f)];
        }
        Self(text)
    }

    pub fn as_str(&self) -> &str {
        // Only ever hex digits.
        std::str::from_utf8(&self.0).unwrap_or_default()
    }

    /// Hands the nonce to the page: a copy for the return value, then this one is wiped.
    pub(super) fn into_page(self) -> String {
        self.as_str().to_owned()
    }
}

impl std::fmt::Debug for Nonce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Nonce(..)")
    }
}

impl Drop for Nonce {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Zeroes a buffer in a way the compiler may not drop.
pub(super) fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: `byte` is a valid, aligned, exclusive reference.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
}

/// What the service answered to one request.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Hold(Hold),
    Ready,
    Refused(String),
}
