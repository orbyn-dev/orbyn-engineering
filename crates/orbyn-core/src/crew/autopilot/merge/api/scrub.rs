use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use orbyn_contracts as wire;
use serde_json::Value;

use super::{FAILING_COMMAND_MAX, FAILING_OUTPUT_MAX};
use crate::app::Core;
use crate::crew::autopilot::ledger;
use crate::crew::key_needles;
use crate::error::Result;
use crate::redaction::cut_safely;
use crate::store::AutopilotEvent;

#[derive(Default)]
pub(super) struct ActivePromotions {
    pub(super) banners: Vec<wire::AutopilotPromotedArea>,
    pub(super) keys: BTreeSet<(String, String)>,
}

/// Cleans text and stored JSON for one task: redacted, the task's key withheld, and scanned.
///
/// The person's own patterns (Settings › Secrets) mask what is shown, here and nowhere else: the stored rows are never
/// rewritten, and Crew's own rule does not read them.
pub(super) struct Scrub {
    pub(super) needles: Vec<String>,
    pub(super) person: Arc<crate::redaction::Redactor>,
}

impl Scrub {
    pub(super) fn text(&self, text: &str) -> String {
        ledger::shown_masked(text, &self.needles, &self.person)
    }

    pub(super) fn texts(&self, items: &[String]) -> Vec<String> {
        items.iter().map(|t| self.text(t)).collect()
    }

    /// The row as shown: its JSON keys are masked too, because a value can sit in a key.
    pub(super) fn json(&self, value: &Value) -> Value {
        self.mask_keys(ledger::safe_masked(value, &self.needles, &self.person))
    }

    /// The row's fields: values masked, keys readable, so the row can read its own fields.
    pub(super) fn fields(&self, value: &Value) -> Value {
        ledger::safe_masked(value, &self.needles, &self.person)
    }

    /// The row's keys as shown, its values as they are (already masked by `fields`). Two keys
    /// can hide down to the same label (two Stripe keys are both `[hidden: API key]`); a map
    /// holds one value per key, so the repeats get a suffix instead of one value disappearing.
    pub(super) fn mask_keys(&self, value: Value) -> Value {
        match value {
            Value::Array(items) => {
                Value::Array(items.into_iter().map(|v| self.mask_keys(v)).collect())
            }
            Value::Object(map) => {
                let mut shown = serde_json::Map::with_capacity(map.len());
                for (key, value) in map {
                    let label = self.person.labelled(&key);
                    let mut unique = label.clone();
                    let mut suffix = 2;
                    while shown.contains_key(&unique) {
                        unique = format!("{label} ({suffix})");
                        suffix += 1;
                    }
                    shown.insert(unique, self.mask_keys(value));
                }
                Value::Object(shown)
            }
            other => other,
        }
    }
}

/// The scrubs of the tasks one call touches, read once each.
pub(super) struct Scrubs<'a> {
    core: &'a Core,
    pub(super) person: Arc<crate::redaction::Redactor>,
    seen: HashMap<String, Arc<Scrub>>,
}

impl<'a> Scrubs<'a> {
    /// Fails when the redaction settings cannot be read: the rows are not shown rather than shown
    /// without the patterns the person asked to hide.
    pub(super) fn new(core: &'a Core) -> Result<Self> {
        Ok(Self {
            core,
            person: core.display_redactor()?,
            seen: HashMap::new(),
        })
    }

    /// For text that is stored, not shown: the person's patterns do not apply, and the settings need not read.
    pub(super) fn for_storing(core: &'a Core) -> Self {
        Self {
            core,
            person: Arc::default(),
            seen: HashMap::new(),
        }
    }

    pub(super) fn display(&self) -> Scrub {
        Scrub {
            needles: Vec::new(),
            person: Arc::clone(&self.person),
        }
    }

    pub(super) fn of(&mut self, task_id: &str) -> Result<Arc<Scrub>> {
        if let Some(existing) = self.seen.get(task_id) {
            return Ok(Arc::clone(existing));
        }
        let needles = self
            .core
            .store
            .crew_answer_key(task_id)?
            .map(|key| key_needles(&key))
            .unwrap_or_default();
        let scrub = Arc::new(Scrub {
            needles,
            person: Arc::clone(&self.person),
        });
        self.seen.insert(task_id.to_owned(), Arc::clone(&scrub));
        Ok(scrub)
    }
}

pub(super) fn str_of(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

pub(super) fn answer_of(value: &Value) -> Option<wire::AutopilotAnswer> {
    Some(wire::AutopilotAnswer {
        approve: value.get("approve")?.as_bool()?,
        reason: str_of(value, "reason").unwrap_or_default(),
    })
}

/// The failing check a `main_broken` row observed, cut to what a row shows. The body is already masked.
pub(super) fn failing_check_of(body: &Value) -> Option<wire::AutopilotFailingCheck> {
    let check = body.get("failing_check")?;
    Some(wire::AutopilotFailingCheck {
        command: cut_safely(check.get("command")?.as_str()?, FAILING_COMMAND_MAX),
        exit_code: check
            .get("exit_code")
            .and_then(Value::as_i64)
            .and_then(|code| i32::try_from(code).ok()),
        output: cut_safely(
            check
                .get("output")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            FAILING_OUTPUT_MAX,
        ),
    })
}

/// The run that made a `main_broken` row certain, when the watch recorded one. The body is core-owned text.
pub(super) fn certain_run_of(body: &Value) -> Option<wire::AutopilotCertainRun> {
    let certain = body.get("certain_run")?;
    Some(wire::AutopilotCertainRun {
        run: certain.get("run")?.as_u64()?,
        reason: certain.get("reason")?.as_str()?.to_owned(),
    })
}

pub(super) fn log_row(event: &AutopilotEvent, scrub: &Scrub) -> wire::AutopilotLogRow {
    // The row reads its fields from the values-masked body; only what is shown gets its keys masked.
    let hidden_count = {
        let count = crate::redaction::count_hidden_in_value(&event.body, &scrub.person);
        (count > 0).then_some(count)
    };
    let body = scrub.fields(&event.body);
    let action = body.get("action").cloned().unwrap_or(Value::Null);
    let second = body.get("second").and_then(|s| {
        let answer = answer_of(s.get("answer")?)?;
        Some(wire::AutopilotSecondKey {
            engine: str_of(s, "engine")?,
            approve: answer.approve,
            reason: answer.reason,
        })
    });
    wire::AutopilotLogRow {
        id: event.id,
        task_id: event.task_id.clone(),
        crew_id: event.crew_id.clone(),
        kind: event.kind.clone(),
        at: event.at.clone(),
        decided_by: str_of(&body, "decided_by"),
        actor: str_of(&body, "actor"),
        tier: str_of(&body, "tier"),
        rule: str_of(&body, "rule"),
        mode: str_of(&body, "mode"),
        title: str_of(&body, "title"),
        asker_engine: str_of(&action, "asker_engine"),
        asker_model: str_of(&action, "asker_model"),
        action_kind: str_of(&action, "kind"),
        target: str_of(&action, "target"),
        paths: action
            .get("paths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(str::to_owned))
            .take(20)
            .collect(),
        lead: body.get("lead").and_then(answer_of),
        second,
        needs_second_engine: body["needs_second_engine"].as_bool() == Some(true),
        failing_check: failing_check_of(&body),
        hidden_count,
        body: scrub.mask_keys(body),
    }
}
