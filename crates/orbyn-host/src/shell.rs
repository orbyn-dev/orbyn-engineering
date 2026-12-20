//! The desktop shell's side of the service. The UI holds no native access, so it
//! asks here and the shell acts, and what the shell sees (a link, a menu item) comes
//! back through here to the windows. The channel is newline JSON on the service's
//! stdin and stdout, shared with the app update messages in `updates`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use orbyn_contracts::{
    BackgroundPause, ComputerMode, ShellAction, ShellEvent, ShellFacts, ShellStatus,
};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};

use orbyn_util::error::{CoreError, Result};

/// Events kept for a window that has not connected yet, as with a link that
/// launched the app.
const HELD_EVENTS: usize = 8;
const ID_LIMIT: usize = 128;
/// Web links from other apps waiting to open. More than this at once are dropped.
const WAITING_WEB_LINKS: usize = 8;
/// The longest web link another app may hand over.
const WEB_LINK_LIMIT: usize = 2048;
/// How long a native file dialog may stay open before the request gives up.
const PICK_WAIT: Duration = Duration::from_secs(15 * 60);
/// How long the desktop app's acknowledgement of a link stays valid.
const ACK_TTL: Duration = Duration::from_secs(60);
/// Acknowledgements kept at once. The oldest drops first.
const ACK_LIMIT: usize = 32;

/// The one native image dialog that may be open, and where its answer goes.
struct Pick {
    id: String,
    answer: oneshot::Sender<Option<std::path::PathBuf>>,
}

/// What the shell last reported about the machine's power, so background work can
/// step aside while the person is away or the battery is low.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PowerState {
    pub locked: bool,
    pub on_battery: bool,
    pub low_power: bool,
}

pub struct ShellBridge {
    lines: Mutex<Option<mpsc::UnboundedSender<Value>>>,
    events: broadcast::Sender<ShellEvent>,
    held: Mutex<VecDeque<ShellEvent>>,
    windows: Arc<AtomicUsize>,
    main_windows: Arc<AtomicUsize>,
    facts: Mutex<ShellFacts>,
    power: Mutex<PowerState>,
    pick: Mutex<Option<Pick>>,
    /// Page jobs the shell is working on, by request id, and where each answer goes.
    /// More than one can be in flight, so they are kept apart by id.
    pages: Mutex<std::collections::HashMap<String, oneshot::Sender<Value>>>,
    web_links: mpsc::Sender<String>,
    waiting_web_links: Mutex<Option<mpsc::Receiver<String>>>,
    /// Links the desktop shell reported taking, by nonce, with when each arrived.
    acks: Mutex<VecDeque<(String, Instant)>>,
}

/// One window following events. Dropping it stops counting that window.
pub struct ShellWatch {
    pub events: broadcast::Receiver<ShellEvent>,
    /// What arrived while no window was there.
    pub held: Vec<ShellEvent>,
    windows: Option<Arc<AtomicUsize>>,
    main_windows: Option<Arc<AtomicUsize>>,
}

impl Drop for ShellWatch {
    fn drop(&mut self) {
        if let Some(windows) = &self.windows {
            windows.fetch_sub(1, Ordering::SeqCst);
        }
        if let Some(main) = &self.main_windows {
            main.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Default for ShellBridge {
    fn default() -> Self {
        let (web_links, waiting) = mpsc::channel(WAITING_WEB_LINKS);
        Self {
            web_links,
            waiting_web_links: Mutex::new(Some(waiting)),
            lines: Mutex::new(None),
            events: broadcast::channel(256).0,
            held: Mutex::new(VecDeque::new()),
            windows: Arc::default(),
            main_windows: Arc::default(),
            facts: Mutex::default(),
            power: Mutex::default(),
            pick: Mutex::new(None),
            pages: Mutex::new(std::collections::HashMap::new()),
            acks: Mutex::default(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl ShellBridge {
    pub fn take_waiting_web_links(&self) -> Option<mpsc::Receiver<String>> {
        lock(&self.waiting_web_links).take()
    }
    /// Connects the shell. `lines` go to the service's stdout.
    pub fn attach(&self, lines: mpsc::UnboundedSender<Value>) {
        *lock(&self.lines) = Some(lines);
    }

    /// Whether a desktop shell is connected: the service was started with the parent channel.
    pub fn attached(&self) -> bool {
        lock(&self.lines).is_some()
    }

    /// Sends one line. False means no shell is listening.
    pub fn send(&self, line: Value) -> bool {
        lock(&self.lines)
            .as_ref()
            .is_some_and(|lines| lines.send(line).is_ok())
    }

    /// Passes a window's request on. A plain server has no shell to ask.
    pub fn request(&self, action: ShellAction) -> Result<()> {
        if self.send(json!({ "type": "shell_action", "action": action })) {
            Ok(())
        } else {
            Err(CoreError::Unsupported(
                "This needs the desktop app.".to_owned(),
            ))
        }
    }

    /// Ask the shell to show a preview already checked by the service.
    pub fn preview_window(&self, thread_id: &str, tab_id: &str) -> Result<()> {
        if !is_id(thread_id) || !is_id(tab_id) {
            return Err(CoreError::NotFound("preview".to_owned()));
        }
        if self.send(json!({ "type": "preview_window", "thread_id": thread_id, "tab_id": tab_id }))
        {
            Ok(())
        } else {
            Err(CoreError::Unsupported(
                "This needs the desktop app.".to_owned(),
            ))
        }
    }

    /// Opens the desktop app's own image dialog and waits for the person. The shell
    /// returns only the chosen path, or none when cancelled; deciding what that file
    /// may become is the caller's. One dialog at a time.
    pub async fn choose_image(&self) -> Result<Option<std::path::PathBuf>> {
        let id = orbyn_util::util::new_id();
        let (answer, chosen) = oneshot::channel();
        {
            let mut pick = lock(&self.pick);
            if pick.as_ref().is_some_and(|open| !open.answer.is_closed()) {
                return Err(CoreError::Invalid(
                    "An image dialog is already open.".into(),
                ));
            }
            *pick = Some(Pick {
                id: id.clone(),
                answer,
            });
        }
        if !self.send(json!({ "type": "choose_project_image", "request_id": id })) {
            lock(&self.pick).take();
            return Err(CoreError::Unsupported(
                "This needs the desktop app.".to_owned(),
            ));
        }
        let outcome = tokio::time::timeout(PICK_WAIT, chosen).await;
        // Whatever happened, this request no longer owns the dialog.
        let mut pick = lock(&self.pick);
        if pick.as_ref().is_some_and(|open| open.id == id) {
            pick.take();
        }
        match outcome {
            Ok(Ok(path)) => Ok(path),
            Ok(Err(_)) => Ok(None),
            Err(_) => Err(CoreError::Invalid("The image dialog didn't answer.".into())),
        }
    }

    /// Sends one page job to the shell and hands back the line it answers with. The request
    /// names itself, so several can be in flight and an answer nobody waits for is dropped.
    pub fn ask_page(&self, line: Value, id: &str) -> Result<oneshot::Receiver<Value>> {
        let (answer, heard) = oneshot::channel();
        lock(&self.pages).insert(id.to_owned(), answer);
        if !self.send(line) {
            lock(&self.pages).remove(id);
            return Err(CoreError::Unsupported(
                "This needs the desktop app.".to_owned(),
            ));
        }
        Ok(heard)
    }

    /// Gives up on a page job, so an answer that arrives late is dropped.
    pub fn forget_page(&self, id: &str) {
        lock(&self.pages).remove(id);
    }

    /// Tells the shell which overlay mode matches the service's Computer Use mode. The
    /// shell answers on the same line channel; a shell that is not attached ignores it.
    pub fn set_overlay_mode(&self, mode: ComputerMode) -> bool {
        let off = mode == ComputerMode::Off;
        let mode = match mode {
            ComputerMode::Controlled => "controlled",
            ComputerMode::Off | ComputerMode::GuideOnly => "guide_only",
        };
        let sent = self.send(json!({
            "type": "computer_overlay_set_mode",
            "request_id": orbyn_util::util::new_id(),
            "mode": mode,
        }));
        if off {
            // Turning Computer Use off also dismisses annotations left on screen.
            return sent
                && self.send(json!({
                    "type": "computer_overlay_dispatch",
                    "request_id": orbyn_util::util::new_id(),
                    "command": { "kind": "clear" },
                }));
        }
        sent
    }

    /// How many page jobs are still waiting for an answer. Tests read it to prove a wait
    /// gives its registration back however it ends.
    #[cfg(any(test, feature = "test-support"))]
    pub fn pending_pages(&self) -> usize {
        lock(&self.pages).len()
    }

    pub fn status(&self) -> ShellStatus {
        ShellStatus {
            attached: lock(&self.lines).is_some(),
            windows: self.windows.load(Ordering::SeqCst),
            facts: lock(&self.facts).clone(),
            background: BackgroundPause::default(),
        }
    }

    /// The last power state the shell reported. An older shell reports none, which
    /// reads as unlocked, on AC and not in low power.
    pub fn power(&self) -> PowerState {
        *lock(&self.power)
    }
    pub fn watch(&self) -> ShellWatch {
        self.watch_for(true)
    }

    /// An auxiliary window receives shell events but cannot consume held preview intents.
    pub fn watch_auxiliary(&self) -> ShellWatch {
        self.watch_for(false)
    }

    /// An internal follower reads shell events without counting as a window or consuming held events.
    pub fn watch_observer(&self) -> ShellWatch {
        ShellWatch {
            events: self.events.subscribe(),
            held: Vec::new(),
            windows: None,
            main_windows: None,
        }
    }

    fn watch_for(&self, main: bool) -> ShellWatch {
        // Under the same lock as `publish`, so an event is either held or received.
        let mut held = lock(&self.held);
        self.windows.fetch_add(1, Ordering::SeqCst);
        if main {
            self.main_windows.fetch_add(1, Ordering::SeqCst);
        }
        let events = self.events.subscribe();
        let mut delivered = Vec::new();
        let mut retained = VecDeque::new();
        for event in held.drain(..) {
            if !main && matches!(event, ShellEvent::ShowPreview { .. }) {
                retained.push_back(event);
            } else {
                delivered.push(event);
            }
        }
        *held = retained;
        ShellWatch {
            events,
            held: delivered,
            windows: Some(self.windows.clone()),
            main_windows: main.then(|| self.main_windows.clone()),
        }
    }

    /// Announces that data changed. Windows reread what they show on connecting, so
    /// nothing is held for one that is not there.
    pub fn notifier(&self) -> orbyn_util::util::swr::Notify {
        let events = self.events.clone();
        std::sync::Arc::new(move |what| {
            let _ = events.send(ShellEvent::DataChanged {
                what: what.to_owned(),
            });
        })
    }

    /// Tells the windows that a thread's log grew at `seq`, so a window that follows
    /// that thread can read it. The event itself stays in the log.
    pub fn thread_event(&self, thread_id: &str, seq: i64) {
        self.publish(ShellEvent::ThreadEvent {
            thread_id: thread_id.to_owned(),
            seq,
        });
    }

    pub fn publish(&self, event: ShellEvent) {
        let mut held = lock(&self.held);
        if matches!(event, ShellEvent::ShowPreview { .. }) {
            if self.main_windows.load(Ordering::SeqCst) == 0 {
                if held.len() == HELD_EVENTS {
                    held.pop_front();
                }
                held.push_back(event.clone());
            }
            let _ = self.events.send(event);
            return;
        }
        if self.events.send(event.clone()).is_err() {
            if held.len() == HELD_EVENTS {
                held.pop_front();
            }
            held.push_back(event);
        }
    }

    /// Takes the lines meant for this side. False leaves the line for `updates`.
    pub fn on_line(&self, line: &str) -> bool {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        // A page answer goes whole to the job that asked: what a report holds is the
        // browser's business, not this bridge's.
        if matches!(
            message.get("type").and_then(Value::as_str),
            Some("page_check_answer" | "computer_overlay_answer")
        ) {
            if let Some(id) = message.get("request_id").and_then(Value::as_str)
                && let Some(answer) = lock(&self.pages).remove(id)
            {
                let _ = answer.send(message);
            }
            return true;
        }
        let text = |key: &str| message.get(key).and_then(Value::as_str);
        match text("type") {
            Some("open_link") => {
                let url = text("url").unwrap_or_default();
                if let Some(href) = link_route(url) {
                    if let Some(nonce) = link_ack(url) {
                        self.record_ack(nonce, Instant::now());
                    }
                    self.publish(ShellEvent::Navigate { href });
                } else if let Some(link) = web_link(url) {
                    // Core decides whether and where it opens; see `Core::open_web_link`.
                    if self.web_links.try_send(link).is_err() {
                        tracing::warn!("dropping a web link: too many are waiting");
                    }
                } else {
                    tracing::warn!("ignoring a link this app does not know");
                }
                true
            }
            Some("menu_command") => {
                if let Some(command) = text("command") {
                    self.publish(ShellEvent::Command {
                        command: command.to_owned(),
                    });
                }
                true
            }
            Some("shell_facts") => {
                match serde_json::from_value::<ShellFacts>(message.clone()) {
                    Ok(facts) => {
                        *lock(&self.facts) = facts;
                        // Windows reread the status on connecting, so none need holding.
                        let _ = self.events.send(ShellEvent::Changed);
                    }
                    Err(error) => tracing::debug!(%error, "ignoring shell facts"),
                }
                true
            }
            Some("power") => {
                // A missing or non-boolean field is unknown, and unknown never pauses.
                let flag = |key: &str| message.get(key).and_then(Value::as_bool).unwrap_or(false);
                *lock(&self.power) = PowerState {
                    locked: flag("locked"),
                    on_battery: flag("on_battery"),
                    low_power: flag("low_power"),
                };
                true
            }
            Some("project_image_chosen") => {
                let mut pick = lock(&self.pick);
                if pick
                    .as_ref()
                    .is_some_and(|open| Some(open.id.as_str()) == text("request_id"))
                    && let Some(open) = pick.take()
                {
                    // Only an absolute path counts; anything else reads as cancelled.
                    let path = text("path")
                        .map(std::path::PathBuf::from)
                        .filter(|path| path.is_absolute());
                    let _ = open.answer.send(path);
                }
                true
            }
            Some("shell_failed") => {
                if let Some(message) = text("message") {
                    self.publish(ShellEvent::Failed {
                        message: message.to_owned(),
                    });
                }
                true
            }
            _ => false,
        }
    }

    fn record_ack(&self, nonce: String, now: Instant) {
        let mut acks = lock(&self.acks);
        acks.retain(|(kept, at)| kept != &nonce && now.saturating_duration_since(*at) < ACK_TTL);
        acks.push_back((nonce, now));
        if acks.len() > ACK_LIMIT {
            acks.pop_front();
        }
    }

    /// Whether the desktop app took a link, once: a recorded nonce is removed when read and
    /// stops counting after its 60-second life. Expired entries are pruned on every call.
    pub fn take_ack(&self, nonce: &str) -> bool {
        self.take_ack_at(nonce, Instant::now())
    }

    fn take_ack_at(&self, nonce: &str, now: Instant) -> bool {
        let mut acks = lock(&self.acks);
        acks.retain(|(_, at)| now.saturating_duration_since(*at) < ACK_TTL);
        let Some(index) = acks.iter().position(|(kept, _)| kept.as_str() == nonce) else {
            return false;
        };
        acks.remove(index);
        true
    }
}

/// What the shell shows and holds while work runs: the Dock badge, the tray and the
/// lock against sleep. The rule lives here, so the shell only applies the answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    pub running: usize,
    pub waiting: usize,
    /// Threads flagged unread and not archived.
    pub unread: usize,
    pub keep_awake: bool,
    /// `quit_confirmation`: the shell keeps `Cmd+Q` on its menu only for `direct`.
    pub quit_confirmation: &'static str,
}

impl Activity {
    pub fn line(self) -> Value {
        json!({
            "type": "activity",
            "running": self.running,
            "waiting": self.waiting,
            "unread": self.unread,
            "keep_awake": self.keep_awake,
            "quit_confirmation": self.quit_confirmation,
        })
    }
}

pub fn is_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= ID_LIMIT
        && text
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || char == '-' || char == '_')
}

/// A web link another app handed over, if it is one: `http` or `https`, short, and
/// with no control characters. The preview checks it again before opening it.
pub fn web_link(url: &str) -> Option<String> {
    if url.len() > WEB_LINK_LIMIT || url.chars().any(char::is_control) {
        return None;
    }
    orbyn_util::util::primitives::normalize_url(url).ok()
}

/// The acknowledgement an `orbyn://` link carries, if it is one: an `ack` query parameter of
/// exactly 32 lowercase hex characters. It proves the desktop shell, not a web page, handled it.
pub fn link_ack(url: &str) -> Option<String> {
    let rest = url.strip_prefix("orbyn://")?;
    let rest = rest.split('#').next().unwrap_or_default();
    let query = rest.split_once('?')?.1;
    let value = query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == "ack").then_some(value)
    })?;
    if value.len() != 32
        || !value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    Some(value.to_owned())
}

/// The route an `orbyn://` link names. A link comes from outside the app, so it can
/// only move the window, and only to a place spelled exactly as a route.
pub fn link_route(url: &str) -> Option<String> {
    let rest = url.strip_prefix("orbyn://")?;
    // Task locators have a stricter grammar than legacy navigation links:
    // exactly one encoded Flow ID, no query, fragment or action parameters.
    if rest.starts_with("crew/") {
        let segment = rest.strip_prefix("crew/task/")?;
        if segment.is_empty()
            || segment.len() > 288
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':' | b'%'))
        {
            return None;
        }
        let mut bytes = segment.bytes();
        let mut decoded = Vec::new();
        while let Some(byte) = bytes.next() {
            let byte = if byte == b'%' {
                let high = char::from(bytes.next()?).to_digit(16)?;
                let low = char::from(bytes.next()?).to_digit(16)?;
                u8::try_from(high * 16 + low).ok()?
            } else {
                byte
            };
            decoded.push(byte);
        }
        let id = String::from_utf8(decoded).ok()?;
        orbyn_util::util::primitives::valid_crew_id(&id).ok()?;
        return Some(format!("#/crew/flow/task/{}", id.replace(':', "%3A")));
    }
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    match parts[..] {
        [] | ["home"] => Some("#/".to_owned()),
        ["thread" | "threads", id] if is_id(id) => Some(format!("#/threads/{id}")),
        ["new"] => Some("#/new".to_owned()),
        ["new", project] if is_id(project) => Some(format!("#/new/{project}")),
        ["settings"] => Some("#/settings".to_owned()),
        ["settings", section] if is_id(section) => Some(format!("#/settings/{section}")),
        ["usage"] => Some("#/usage".to_owned()),
        ["pulls"] => Some("#/pulls".to_owned()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
