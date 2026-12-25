//! 1 ms deterministic, zero-LLM local command fast-path for Computer Use.
//!
//! Matched commands never bypass governance: [`ComputerGateway::try_execute_instant`]
//! routes every generated [`ComputerAction`] through [`ComputerGateway::act`],
//! enforcing the full 4-layer policy, consent, approval, redaction, and audit gate.

use std::time::{Duration, Instant};

use orbyn_contracts::{ComputerAction, ComputerResult};
use serde_json::{Value, json};

use super::{Caller, ComputerGateway};
use crate::error::Result;
use crate::governance::approvals::RunScope;

/// Repeat-scroll commands (`again`, `a little more`, `another page`) stay active for 15 seconds.
pub const SCROLL_REPEAT_WINDOW: Duration = Duration::from_secs(15);

const MAX_SCROLL_UNITS: u32 = 50;
const MAX_SCROLL_PAGES: u32 = 10;
const MAX_APP_NAME_LEN: usize = 80;
const MAX_APP_NAME_WORDS: usize = 4;
const MAX_TYPE_TEXT_LEN: usize = 200;
const POLITE_PREFIXES: &[&str] = &["hey orbyn", "can you", "please"];
const OPEN_DETERMINERS: &[&str] = &["the", "my", "this", "that", "a", "an", "new", "some"];
const TASKY_WORDS: &[&str] = &[
    "and", "or", "of", "but", "then", "in", "into", "on", "to", "with", "for", "from", "at",
    "about", "after", "before", "until", "so", "that", "which", "if", "when", "while", "where",
    "also", "via", "using",
];
const SENTENCE_PUNCTUATION: &[char] = &[',', ';', ':', '!', '?'];

/// Host OS keyboard shortcut & scroll-unit convention for instant commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstantPlatform {
    MacOs,
    Other,
}

impl InstantPlatform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }

    fn primary_mod(self) -> &'static str {
        match self {
            Self::MacOs => "cmd",
            Self::Other => "ctrl",
        }
    }

    /// `[unit, little, default, half_page, page, lot, cap]` in pixels on macOS or wheel notches elsewhere.
    fn scroll_profile(self) -> [f64; 7] {
        match self {
            Self::MacOs => [120.0, 120.0, 360.0, 360.0, 720.0, 1080.0, 4800.0],
            Self::Other => [1.0, 2.0, 5.0, 6.0, 12.0, 15.0, 120.0],
        }
    }
}

/// Vertical scroll direction recorded for repeat-scroll memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
}

impl ScrollDirection {
    fn signed_delta(self, magnitude: f64) -> f64 {
        match self {
            Self::Up => magnitude.abs(),
            Self::Down => -magnitude.abs(),
        }
    }
}

/// Last executed instant scroll action used by `again` / `a little more` / `another page`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrollMemoryEntry {
    pub direction: ScrollDirection,
    pub delta_y: f64,
    pub recorded_at: Instant,
}

/// Tracks the most recent scroll command for 15-second repeat follow-ups.
#[derive(Clone, Debug, Default)]
pub struct InstantScrollMemory {
    last: Option<ScrollMemoryEntry>,
}

impl InstantScrollMemory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, direction: ScrollDirection, delta_y: f64, now: Instant) {
        self.last = Some(ScrollMemoryEntry {
            direction,
            delta_y,
            recorded_at: now,
        });
    }

    pub fn recent(&self, now: Instant) -> Option<&ScrollMemoryEntry> {
        let entry = self.last.as_ref()?;
        (now.checked_duration_since(entry.recorded_at)? <= SCROLL_REPEAT_WINDOW).then_some(entry)
    }

    pub fn clear(&mut self) {
        self.last = None;
    }
}

/// Classification of a matched instant command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstantCommandKind {
    Scroll,
    ScrollRepeat,
    Shortcut,
    LaunchApp,
    KeyChord,
    Click,
    TypeText,
}

/// Deterministic zero-LLM plan ready to run through [`ComputerGateway::act`].
#[derive(Clone, Debug, PartialEq)]
pub struct InstantCommandPlan {
    pub kind: InstantCommandKind,
    pub summary: String,
    pub actions: Vec<ComputerAction>,
    pub scroll_update: Option<(ScrollDirection, f64)>,
}

/// Result of executing a matched instant command through the Computer Use gateway.
#[derive(Clone, Debug)]
pub struct InstantExecution {
    pub plan: InstantCommandPlan,
    pub results: Vec<ComputerResult>,
}

impl<'a> From<&'a RunScope> for Caller<'a> {
    fn from(scope: &'a RunScope) -> Self {
        Self::Run(scope)
    }
}

fn single_plan(
    kind: InstantCommandKind,
    summary: impl Into<String>,
    action: ComputerAction,
    scroll_update: Option<(ScrollDirection, f64)>,
) -> InstantCommandPlan {
    InstantCommandPlan {
        kind,
        summary: summary.into(),
        actions: vec![action],
        scroll_update,
    }
}

/// Matches a user phrase against the deterministic instant command grammar.
///
/// Returns `None` for any ambiguous, multi-step, or unrecognized prompt so it falls
/// through to the LLM without false positives.
pub fn match_instant_command(
    phrase: &str,
    scroll_memory: &InstantScrollMemory,
    platform: InstantPlatform,
    now: Instant,
) -> Option<InstantCommandPlan> {
    let cleaned = strip_and_guard(phrase)?;
    let lower = cleaned.to_ascii_lowercase();
    let lower_words: Vec<&str> = lower.split_whitespace().collect();
    if lower_words.is_empty() {
        return None;
    }
    let normalized = lower_words.join(" ");

    match_scroll(&lower_words, platform)
        .or_else(|| match_scroll_repeat(&normalized, scroll_memory, platform, now))
        .or_else(|| match_shortcut(&normalized, platform))
        .or_else(|| match_click(&normalized))
        .or_else(|| match_open_app(&cleaned))
        .or_else(|| match_press_chord(&cleaned))
        .or_else(|| match_type_text(&cleaned))
}

/// Strips optional polite prefixes and rejects multi-step / tasky / punctuated prompts.
/// Preserves trailing `.` and `"please"` inside `type <text>` payloads.
fn strip_and_guard(phrase: &str) -> Option<String> {
    if phrase.contains(['\n', '\r', '\0']) {
        return None;
    }
    let mut text = phrase.trim();
    if text.is_empty() {
        return None;
    }

    loop {
        let lower = text.to_ascii_lowercase();
        let Some(prefix) = POLITE_PREFIXES.iter().find(|&&p| {
            lower
                .strip_prefix(p)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        }) else {
            break;
        };
        text = text[prefix.len()..].trim_start();
    }

    let is_type_cmd = strip_leading_verb(text, "type").is_some();
    if !is_type_cmd {
        if let Some(stripped) = text.strip_suffix('.') {
            text = stripped.trim_end();
        }
        if text.ends_with('.') {
            return None;
        }
        let lower_after = text.to_ascii_lowercase();
        if let Some(before) = lower_after.strip_suffix("please")
            && before.ends_with(char::is_whitespace)
        {
            text = text[..before.len()].trim_end();
        }
    }
    if text.is_empty()
        || text.contains(". ")
        || text.chars().any(|ch| SENTENCE_PUNCTUATION.contains(&ch))
    {
        return None;
    }

    let normalized_lower = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if normalized_lower != "zoom in"
        && normalized_lower.split_whitespace().any(|raw_tok| {
            let tok = raw_tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            TASKY_WORDS.contains(&tok)
        })
    {
        return None;
    }
    Some(text.to_owned())
}

fn parse_small_count(word: &str) -> Option<u32> {
    if let Ok(n) = word.parse::<u32>() {
        return (n >= 1).then_some(n);
    }
    const WORDS: &[&str] = &[
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    WORDS
        .iter()
        .position(|&w| w == word)
        .map(|idx| (idx + 1) as u32)
}

fn scroll_action(delta_y: f64) -> ComputerAction {
    ComputerAction {
        action: "desktop.pointer".into(),
        target: String::new(),
        args: json!({ "kind": "scroll", "x": 500.0, "y": 500.0, "delta_x": 0.0, "delta_y": delta_y }),
    }
}

fn match_scroll(words: &[&str], platform: InstantPlatform) -> Option<InstantCommandPlan> {
    if words.first().copied() != Some("scroll") {
        return None;
    }
    let (direction, dir_label) = match words.get(1).copied()? {
        "up" => (ScrollDirection::Up, "up"),
        "down" => (ScrollDirection::Down, "down"),
        _ => return None,
    };
    let [unit, little, default, half_page, page, lot, cap] = platform.scroll_profile();
    let magnitude = match &words[2..] {
        [] => default,
        ["a", "little"] => little,
        ["a", "lot"] => lot,
        ["page"] | ["a", "page"] => page,
        ["half", "page"] | ["half", "a", "page"] => half_page,
        [count] => (f64::from(parse_small_count(count)?.min(MAX_SCROLL_UNITS)) * unit).min(cap),
        [count, "page" | "pages"] => {
            (f64::from(parse_small_count(count)?.min(MAX_SCROLL_PAGES)) * page).min(cap)
        }
        _ => return None,
    };
    let delta_y = direction.signed_delta(magnitude);
    Some(single_plan(
        InstantCommandKind::Scroll,
        format!("Scroll {dir_label} ({magnitude})"),
        scroll_action(delta_y),
        Some((direction, delta_y)),
    ))
}

fn match_scroll_repeat(
    normalized: &str,
    memory: &InstantScrollMemory,
    platform: InstantPlatform,
    now: Instant,
) -> Option<InstantCommandPlan> {
    let entry = memory.recent(now)?;
    let [_, little, _, _, page, _, _] = platform.scroll_profile();
    let (label, delta_y) = match normalized {
        "again" => ("Repeat scroll", entry.delta_y),
        "a little more" => ("Scroll a little more", entry.direction.signed_delta(little)),
        "another page" => ("Scroll another page", entry.direction.signed_delta(page)),
        _ => return None,
    };
    Some(single_plan(
        InstantCommandKind::ScrollRepeat,
        label,
        scroll_action(delta_y),
        Some((entry.direction, delta_y)),
    ))
}

fn key_press_action(key: &str, modifiers: &[&str]) -> ComputerAction {
    ComputerAction {
        action: "desktop.key".into(),
        target: String::new(),
        args: json!({ "kind": "press_key", "key": key, "modifiers": modifiers }),
    }
}

fn match_shortcut(normalized: &str, platform: InstantPlatform) -> Option<InstantCommandPlan> {
    let primary = platform.primary_mod();
    let is_mac = platform == InstantPlatform::MacOs;
    let (summary, key, modifiers): (&str, &str, Vec<&str>) = match normalized {
        "next tab" if is_mac => ("Next tab", "]", vec!["cmd", "shift"]),
        "next tab" => ("Next tab", "tab", vec!["ctrl"]),
        "previous tab" | "prev tab" if is_mac => ("Previous tab", "[", vec!["cmd", "shift"]),
        "previous tab" | "prev tab" => ("Previous tab", "tab", vec!["ctrl", "shift"]),
        "new tab" => ("New tab", "t", vec![primary]),
        "reload" | "refresh" => ("Reload", "r", vec![primary]),
        "go back" if is_mac => ("Go back", "[", vec!["cmd"]),
        "go back" => ("Go back", "left", vec!["alt"]),
        "go forward" if is_mac => ("Go forward", "]", vec!["cmd"]),
        "go forward" => ("Go forward", "right", vec!["alt"]),
        "zoom in" => ("Zoom in", "=", vec![primary]),
        "zoom out" => ("Zoom out", "-", vec![primary]),
        "find" => ("Find", "f", vec![primary]),
        "undo" => ("Undo", "z", vec![primary]),
        _ => return None,
    };
    Some(single_plan(
        InstantCommandKind::Shortcut,
        summary,
        key_press_action(key, &modifiers),
        None,
    ))
}

fn match_click(normalized: &str) -> Option<InstantCommandPlan> {
    let (summary, kind) = match normalized {
        "click" => ("Click", "click"),
        "double click" | "double-click" => ("Double click", "double_click"),
        "right click" | "right-click" => ("Right click", "right_click"),
        _ => return None,
    };
    Some(single_plan(
        InstantCommandKind::Click,
        summary,
        ComputerAction {
            action: "desktop.pointer".into(),
            target: String::new(),
            args: json!({ "kind": kind, "x": 500.0, "y": 500.0 }),
        },
        None,
    ))
}

fn is_valid_app_name(app: &str) -> bool {
    let trimmed = app.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_APP_NAME_LEN
        || trimmed.starts_with('-')
        || trimmed.contains("..")
    {
        return false;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    !words.is_empty()
        && words.len() <= MAX_APP_NAME_WORDS
        && !OPEN_DETERMINERS.contains(&words[0].to_ascii_lowercase().as_str())
        && !words.iter().any(|w| w.starts_with('-'))
        && trimmed
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_' | '+'))
}

fn strip_leading_verb<'a>(text: &'a str, verb: &str) -> Option<&'a str> {
    let (head, tail) = text.split_at_checked(verb.len())?;
    if !head.eq_ignore_ascii_case(verb) {
        return None;
    }
    let rest = tail.strip_prefix(char::is_whitespace)?.trim();
    (!rest.is_empty()).then_some(rest)
}

fn match_open_app(cleaned: &str) -> Option<InstantCommandPlan> {
    let app = strip_leading_verb(cleaned, "open")?;
    if !is_valid_app_name(app) {
        return None;
    }
    Some(single_plan(
        InstantCommandKind::LaunchApp,
        format!("Open {app}"),
        ComputerAction {
            action: "desktop.launch".into(),
            target: app.to_owned(),
            args: json!({ "app_id": app }),
        },
        None,
    ))
}

fn normalize_modifier(token: &str) -> Option<&'static str> {
    match token {
        "cmd" | "command" | "meta" | "super" => Some("cmd"),
        "ctrl" | "control" => Some("ctrl"),
        "alt" | "option" => Some("alt"),
        "shift" => Some("shift"),
        _ => None,
    }
}

fn normalize_key_name(token: &str) -> Option<String> {
    let mapped = match token {
        "enter" | "return" => Some("enter"),
        "escape" | "esc" => Some("escape"),
        "delete" | "del" => Some("delete"),
        "up" | "arrowup" => Some("up"),
        "down" | "arrowdown" => Some("down"),
        "left" | "arrowleft" => Some("left"),
        "right" | "arrowright" => Some("right"),
        "tab" | "space" | "backspace" | "home" | "end" | "pageup" | "pagedown" | "[" | "]"
        | "=" | "-" | "/" | "." | "`" | "\\" | "'" => Some(token),
        _ => None,
    };
    if let Some(name) = mapped {
        return Some(name.to_owned());
    }
    if let Some(num) = token.strip_prefix('f')
        && let Ok(n) = num.parse::<u8>()
        && (1..=12).contains(&n)
    {
        return Some(token.to_owned());
    }
    let mut chars = token.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) if ch.is_ascii_alphanumeric() => Some(ch.to_ascii_lowercase().to_string()),
        _ => None,
    }
}

fn match_press_chord(cleaned: &str) -> Option<InstantCommandPlan> {
    let raw_chord = strip_leading_verb(cleaned, "press")?;
    let lower = raw_chord.to_ascii_lowercase();
    let parts: Vec<&str> = if lower.contains('+') {
        let split: Vec<&str> = lower.split('+').map(str::trim).collect();
        if split.iter().any(|p| p.is_empty() || p.contains(' ')) {
            return None;
        }
        split
    } else {
        lower.split_whitespace().collect()
    };
    if parts.is_empty() || parts.len() > 5 {
        return None;
    }
    let key = normalize_key_name(parts.last().copied()?)?;
    let mut modifiers = Vec::new();
    for &part in &parts[..parts.len() - 1] {
        let modifier = normalize_modifier(part)?;
        if modifiers.contains(&modifier) {
            return None;
        }
        modifiers.push(modifier);
    }
    let summary = if modifiers.is_empty() {
        format!("Press {key}")
    } else {
        format!("Press {}+{key}", modifiers.join("+"))
    };
    Some(single_plan(
        InstantCommandKind::KeyChord,
        summary,
        key_press_action(&key, &modifiers),
        None,
    ))
}

fn match_type_text(cleaned: &str) -> Option<InstantCommandPlan> {
    let text = strip_leading_verb(cleaned, "type")?;
    if text.len() > MAX_TYPE_TEXT_LEN || text.chars().any(char::is_control) {
        return None;
    }
    Some(single_plan(
        InstantCommandKind::TypeText,
        "Type text",
        ComputerAction {
            action: "desktop.key".into(),
            target: String::new(),
            args: json!({ "kind": "type_text", "text": text }),
        },
        None,
    ))
}

fn attach_active_target(action: &mut ComputerAction, app_id: &str, window_id: u64) {
    if action.action == "desktop.launch" || !action.target.trim().is_empty() {
        return;
    }
    let has_target_arg = action.args.get("window_id").is_some()
        || action
            .args
            .get("app_id")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
    if has_target_arg {
        return;
    }
    action.target = window_id.to_string();
    if let Some(obj) = action.args.as_object_mut() {
        obj.insert("app_id".into(), json!(app_id));
        obj.insert("window_id".into(), json!(window_id));
    }
}

impl ComputerGateway {
    /// Tries to match and execute a zero-LLM instant local command through the full
    /// 4-layer Computer Use governance, consent, approval, and audit gate.
    pub async fn try_execute_instant<'a>(
        &self,
        caller: impl Into<Caller<'a>>,
        phrase: &str,
    ) -> Result<Option<InstantExecution>> {
        self.try_execute_instant_at(caller, phrase, InstantPlatform::current(), Instant::now())
            .await
    }

    /// Deterministic clock/platform entry point for [`Self::try_execute_instant`].
    pub async fn try_execute_instant_at<'a>(
        &self,
        caller: impl Into<Caller<'a>>,
        phrase: &str,
        platform: InstantPlatform,
        now: Instant,
    ) -> Result<Option<InstantExecution>> {
        let lock = || {
            self.instant_scroll
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let Some(plan) = ({ match_instant_command(phrase, &lock(), platform, now) }) else {
            return Ok(None);
        };
        let caller = caller.into();
        for action in &plan.actions {
            self.check_action_kind_gate(&action.action)?;
        }
        let needs_active_window = plan
            .actions
            .iter()
            .any(|action| action.action != "desktop.launch" && action.target.trim().is_empty());
        let active_target = if needs_active_window {
            self.backend.active_window_target().await?
        } else {
            None
        };
        let mut results = Vec::with_capacity(plan.actions.len());
        for mut action in plan.actions.clone() {
            if let Some((ref app_id, window_id)) = active_target {
                attach_active_target(&mut action, app_id, window_id);
            }
            results.push(self.act(caller, action).await?);
        }
        if let Some((direction, delta_y)) = plan.scroll_update {
            lock().record(direction, delta_y, now);
        }
        Ok(Some(InstantExecution { plan, results }))
    }
}

#[cfg(test)]
#[path = "tests/instant_tests.rs"]
mod tests;
