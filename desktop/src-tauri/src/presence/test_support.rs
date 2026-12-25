use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::runtime::locked;
use super::*;

pub(super) fn hold() -> Hold {
    Hold {
        hold_id: "h-1".into(),
        thread_id: "w-1".into(),
        task_id: "t-1".into(),
        command_shown: "make deploy --to prod".into(),
        command_sha256: "ab".repeat(32),
        worker_name: "Maya".into(),
        task_title: "Ship the release".into(),
        truncated: false,
    }
}

pub(super) fn is_nonce(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A shell that answers as the service would, and records what it was sent.
pub(super) struct Fake {
    pub(super) running: bool,
    pub(super) describe: Mutex<Option<Answer>>,
    pub(super) grant: Mutex<Option<Answer>>,
    pub(super) click: Mutex<Result<bool, PresenceError>>,
    pub(super) sent: Mutex<Vec<Value>>,
    pub(super) shown: Mutex<Vec<Hold>>,
    pub(super) presence: Arc<Presence>,
}

impl Fake {
    pub(super) fn new(presence: &Arc<Presence>) -> Self {
        Self {
            running: true,
            describe: Mutex::new(Some(Answer::Hold(hold()))),
            grant: Mutex::new(Some(Answer::Ready)),
            click: Mutex::new(Ok(true)),
            sent: Mutex::new(Vec::new()),
            shown: Mutex::new(Vec::new()),
            presence: presence.clone(),
        }
    }
}

impl Shell for Fake {
    fn service_running(&self) -> bool {
        self.running
    }

    fn send(&self, line: &Value) {
        locked(&self.sent).push(line.clone());
        let id = line["request_id"].as_str().unwrap().to_owned();
        let answer = match line["type"].as_str().unwrap() {
            "presence_describe" => locked(&self.describe).take(),
            _ => locked(&self.grant).take(),
        };
        if let Some(answer) = answer {
            self.presence.requests().deliver(&id, answer);
        }
    }

    fn confirm(&self, hold: &Hold) -> Result<bool, PresenceError> {
        locked(&self.shown).push(hold.clone());
        locked(&self.click).clone()
    }
}

pub(super) const SHORT: Duration = Duration::from_millis(60);
