use orbyn_contracts as wire;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::crew::{Page, redact, wire_name};
use crate::error::{CoreError, Result};
use crate::store::BackgroundRunRow;

/// The longest name, in characters.
pub const NAME_MAX: usize = 80;
/// The longest text of a trigger setting, in characters.
pub const SETTING_MAX: usize = 100;
/// The longest command a watch may run, in characters.
pub const WATCH_COMMAND_MAX: usize = 500;
/// The widest gap of a schedule, in hours: 30 days.
pub const EVERY_HOURS_MAX: u32 = 720;
/// The largest budget of turns and of minutes a run may be given.
pub const TURNS_MAX: u32 = 1000;
pub const MINUTES_MAX: u32 = 1440;
/// The largest daily budget of runs and of turns one engine may be given for a crew.
pub(in crate::crew) const DAILY_RUNS_MAX: u32 = 1000;
pub(in crate::crew) const DAILY_TURNS_MAX: u32 = 10_000;
/// The widest distance from UTC the person's clock may be, in minutes: real offsets are at most ±14 hours.
pub(in crate::crew) const OFFSET_MINUTES_MAX: i32 = 840;

/// How a run that is running ends, other than by its budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundEnd {
    Stopped(wire::BackgroundStopReason),
    NeedsReview,
}

pub(in crate::crew) fn parse_wire<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_value(Value::String(text.to_owned()))
        .map_err(|_| CoreError::Internal(format!("a stored background value is unknown: {text}")))
}

/// Characters that hide text from a person, a wider set than the Autopilot tripwire's: zero-width, bidirectional controls and the tag
/// block, plus soft hyphen, combining grapheme joiner, Arabic letter mark, Hangul and Braille fillers, Mongolian free variation
/// selectors, line and paragraph separators, the deprecated format controls and interlinear annotation marks. A name or trigger text
/// the person types has no use for any of them; the tripwire reads agent text, where some are legitimate, so it keeps its own list.
/// Emoji variation selectors are allowed.
pub(in crate::crew) fn invisible(c: char) -> bool {
    matches!(c, '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

/// Text a person typed: trimmed, 1 to `max` characters, no control characters and none that hide text (zero-width, bidirectional,
/// tag-block and other invisible format characters, see `invisible`), then redacted by the locked redactor. A redaction
/// that makes it too long is refused rather than cut.
pub(in crate::crew) fn text(label: &str, value: &str, max: usize) -> Result<String> {
    let value = value.trim();
    let count = value.chars().count();
    if !(1..=max).contains(&count) {
        return Err(CoreError::Invalid(format!(
            "{label} is 1 to {max} characters"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(CoreError::Invalid(format!(
            "{label} has a character that cannot be shown"
        )));
    }
    if value.chars().any(invisible) {
        return Err(CoreError::Invalid(format!(
            "{label} has a hidden character"
        )));
    }
    let redacted = redact(value);
    if redacted.chars().count() > max {
        return Err(CoreError::Invalid(format!("{label} is too long")));
    }
    Ok(redacted)
}

/// The sentence an HTTP error carries for a watch command the screen refused. The screen only ever returns one of these ids, and
/// the sentence names the rule without ever repeating the command; N1 to N10 keep the always-denied list's own short descriptions.
const WATCH_REFUSALS: [(&str, &str); 12] = [
    (
        "N1",
        "That command is not allowed: changing account, device or sign-in state.",
    ),
    (
        "N2",
        "That command is not allowed: reading or sending secrets and credentials.",
    ),
    (
        "N3",
        "That command is not allowed: network access to a host the repository has not allowed.",
    ),
    (
        "N4",
        "That command is not allowed: writing or deleting outside the worktree.",
    ),
    (
        "N5",
        "That command is not allowed: force-push, history rewrite or any push to main.",
    ),
    (
        "N6",
        "That command is not allowed: changing branch protection, permissions or settings.",
    ),
    (
        "N7",
        "That command is not allowed: editing answer keys, check files or .orbyn/crew.json.",
    ),
    ("N8", "That command is not allowed: production deploys."),
    (
        "N9",
        "That command is not allowed: publishing or messaging outside the repository.",
    ),
    ("N10", "That command is not allowed: payments."),
    ("blast", "That command could change too much at once."),
    ("unreadable", "That command is empty or has an open quote."),
];

pub(super) fn watch_refusal(rule: &str) -> String {
    WATCH_REFUSALS
        .iter()
        .find(|(id, _)| *id == rule)
        .map(|(_, sentence)| (*sentence).to_owned())
        .unwrap_or_else(|| format!("That command is not allowed: {rule}."))
}

/// Which settings each trigger takes, and which it needs.
pub(super) fn allowed(
    kind: wire::BackgroundTriggerKind,
) -> (&'static [&'static str], &'static [&'static str]) {
    use wire::BackgroundTriggerKind::*;
    match kind {
        CiFailure => (&["branch", "workflow"], &[]),
        IssueLabel => (&["label"], &["label"]),
        Schedule => (&["every_hours"], &["every_hours"]),
        DependencyUpdate => (&["ecosystem"], &[]),
        Watch => (
            &["command", "every_hours", "on_failing"],
            &["command", "every_hours", "on_failing"],
        ),
    }
}

/// A trigger checked and redacted: its kind and the settings it stores, only the ones that are set.
pub(super) fn trigger(trigger: &wire::BackgroundTrigger) -> Result<(String, Value)> {
    let mut settings = Map::new();
    let set = [
        ("branch", trigger.branch.as_deref()),
        ("workflow", trigger.workflow.as_deref()),
        ("label", trigger.label.as_deref()),
        ("ecosystem", trigger.ecosystem.as_deref()),
        ("command", trigger.command.as_deref()),
    ];
    for (name, value) in set {
        if let Some(value) = value {
            let max = if name == "command" {
                WATCH_COMMAND_MAX
            } else {
                SETTING_MAX
            };
            settings.insert(name.to_owned(), Value::String(text(name, value, max)?));
        }
    }
    if let Some(action) = trigger.on_failing {
        settings.insert("on_failing".into(), Value::String(wire_name(&action)));
    }
    if let Some(hours) = trigger.every_hours {
        if !(1..=EVERY_HOURS_MAX).contains(&hours) {
            return Err(CoreError::Invalid(format!(
                "every_hours is 1 to {EVERY_HOURS_MAX}"
            )));
        }
        settings.insert("every_hours".into(), json!(hours));
    }
    let kind = trigger.kind;
    let (takes, needs) = allowed(kind);
    let kind_name = wire_name(&kind);
    for name in settings.keys() {
        if !takes.contains(&name.as_str()) {
            return Err(CoreError::Invalid(format!(
                "a {kind_name} trigger has no {name} setting"
            )));
        }
    }
    for name in needs {
        if !settings.contains_key(*name) {
            return Err(CoreError::Invalid(format!(
                "a {kind_name} trigger needs {name}"
            )));
        }
    }
    Ok((kind_name, Value::Object(settings)))
}

pub(super) fn trigger_wire(kind: &str, settings: &Value) -> Result<wire::BackgroundTrigger> {
    let get = |name: &str| settings[name].as_str().map(str::to_owned);
    Ok(wire::BackgroundTrigger {
        kind: parse_wire(kind)?,
        branch: get("branch"),
        workflow: get("workflow"),
        label: get("label"),
        every_hours: settings["every_hours"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok()),
        ecosystem: get("ecosystem"),
        command: get("command"),
        on_failing: settings["on_failing"]
            .as_str()
            .map(parse_wire)
            .transpose()?,
    })
}

pub(super) fn budget_wire(turns: u32, minutes: u32) -> wire::BackgroundBudget {
    wire::BackgroundBudget { turns, minutes }
}

pub(super) fn daily_wire(runs: u32, turns: u32) -> wire::BackgroundDailyBudget {
    wire::BackgroundDailyBudget { runs, turns }
}

pub(in crate::crew) fn is_daily_budget_run(run: &BackgroundRunRow) -> bool {
    run.reason_code.as_deref() == Some("daily_budget")
        || (run.stop_reason.as_deref() == Some("budget")
            && run
                .review_reason
                .as_deref()
                .is_some_and(|why| why.contains("daily budget")))
}

pub(super) fn run_wire(
    run: BackgroundRunRow,
    task_id: Option<String>,
    daily_budget_reached: bool,
    next_window_at: Option<String>,
) -> Result<wire::BackgroundRun> {
    Ok(wire::BackgroundRun {
        state: parse_wire(&run.state)?,
        stop_reason: run.stop_reason.as_deref().map(parse_wire).transpose()?,
        reason_code: run.reason_code,
        budget: budget_wire(run.budget_turns, run.budget_minutes),
        id: run.id,
        crew_id: run.background_id,
        turns_spent: run.turns_spent,
        minutes_spent: run.minutes_spent,
        review_waiting: run.review_waiting,
        review_reason: run.review_reason,
        task_id,
        daily_budget_reached,
        next_window_at,
        started_at: run.started_at,
        updated_at: run.updated_at,
        ended_at: run.ended_at,
    })
}

pub(in crate::crew) fn next_offset(page: Page, total: u32) -> Option<u32> {
    let next = page.offset.checked_add(page.limit)?;
    (next < total).then_some(next)
}

/// The start, in unix seconds, of the `every_hours` window `now` falls in. The schedule timer and the watch timer both claim
/// that start (`schedule:<crew>:<start>`, `watch:<crew>:<start>`) and name their event with it. A start is comparable across
/// intervals, so a person who changes `every_hours` is never held back by claims the old interval made: a window that starts
/// after the newest claim fires, one that starts at or before it does not. A bucket *number* counted in `every_hours` is not
/// comparable: it grows smaller as the interval grows, so the old interval's claim would sit above every later number the new
/// interval could name and the crew would never fire again.
pub fn window_start(now: i64, hours: u32) -> i64 {
    window_start_secs(now, i64::from(hours) * 3600)
}

/// [`window_start`] for a window of `window` seconds: the one place a window start is computed.
pub fn window_start_secs(now: i64, window: i64) -> i64 {
    now.div_euclid(window) * window
}
