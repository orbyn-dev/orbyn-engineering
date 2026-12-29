//! Read-only redaction ledger: Crew ledger rows and `redaction.*` settings audit rows.

use orbyn_contracts::{RedactionLedger, RedactionLedgerEntry};
use orbyn_store::{Store, StoredRedactionLedgerRow};
use orbyn_util::error::{CoreError, Result};
use serde_json::Value;

use super::api::display_redactor;
use super::builtin::BUILTINS;
use super::redactor::{Redactor, count_hidden_in_value, cut_safely};

const LEDGER_LIMIT_DEFAULT: u32 = 50;
const LEDGER_LIMIT_MAX: u32 = 200;
const LEDGER_OFFSET_MAX: u32 = 100_000;
const LEDGER_SUMMARY_MAX: usize = 240;

/// Reads one page of the read-only redaction ledger (Crew ledger entries and `redaction.*` settings audit rows).
/// Fails closed when redaction settings cannot be read; never returns raw secret values or pattern text.
pub fn redaction_ledger(
    store: &Store,
    thread_id: Option<&str>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<RedactionLedger> {
    let limit = limit.unwrap_or(LEDGER_LIMIT_DEFAULT);
    let offset = offset.unwrap_or(0);
    if !(1..=LEDGER_LIMIT_MAX).contains(&limit) {
        return Err(CoreError::Invalid(format!(
            "limit is 1 to {LEDGER_LIMIT_MAX} rows"
        )));
    }
    if offset > LEDGER_OFFSET_MAX {
        return Err(CoreError::Invalid("offset is too far".into()));
    }
    if let Some(id) = thread_id {
        let valid = !id.is_empty()
            && id.len() <= 128
            && id
                .chars()
                .all(|c| !c.is_control() && !c.is_whitespace() && c != '/' && c != '\\');
        if !valid {
            return Err(CoreError::Invalid("that thread id is not valid".into()));
        }
    }
    let person = display_redactor(store)?;
    let (rows, total) = store.redaction_ledger_page(thread_id, limit, offset)?;
    let entries = rows
        .into_iter()
        .map(|row| ledger_entry(store, row, &person))
        .collect::<Result<Vec<_>>>()?;
    let next_offset = u32::try_from(u64::from(offset) + u64::from(limit))
        .ok()
        .filter(|next| (*next as usize) < (total as usize));
    Ok(RedactionLedger {
        crew_locked: true,
        entries,
        total,
        next_offset,
    })
}

fn ledger_entry(
    store: &Store,
    row: StoredRedactionLedgerRow,
    person: &Redactor,
) -> Result<RedactionLedgerEntry> {
    if row.source_kind == "crew" {
        let body: Value = serde_json::from_str(&row.body_or_detail).map_err(|err| {
            CoreError::StoredDataDamaged(format!(
                "corrupted crew ledger JSON for row {}: {err}",
                row.row_id
            ))
        })?;
        let hidden_count = count_hidden_in_value(&body, person);
        let rule = body
            .get("rule")
            .and_then(Value::as_str)
            .map(|s| scrub_ledger_text(s, person))
            .filter(|s| !s.is_empty());
        let action = body.get("action");
        let action_kind = action
            .and_then(|a| a.get("kind"))
            .and_then(Value::as_str)
            .map(|s| s.replace('_', " "));
        let target = action
            .and_then(|a| a.get("target"))
            .and_then(Value::as_str)
            .map(|s| scrub_ledger_text(s, person))
            .filter(|s| !s.is_empty());
        let title = body
            .get("title")
            .and_then(Value::as_str)
            .map(|s| scrub_ledger_text(s, person))
            .filter(|s| !s.is_empty());
        let summary = if body.get("withheld").is_some() {
            "Withheld by Crew secret check (no secrets in any object)".to_owned()
        } else if let (Some(kind_label), Some(target_text)) = (&action_kind, &target) {
            let head = capitalize_first(kind_label);
            cut_safely(&format!("{head} {target_text}"), LEDGER_SUMMARY_MAX)
        } else if let Some(target_text) = target {
            target_text
        } else if let Some(title_text) = title {
            title_text
        } else {
            capitalize_first(&row.kind.replace('_', " "))
        };
        let category =
            rule.or_else(|| Some(scrub_ledger_text(&row.kind, person)).filter(|s| !s.is_empty()));
        return Ok(RedactionLedgerEntry {
            id: format!("crew:{}", row.row_id),
            at: row.at,
            source: "crew".to_owned(),
            thread_id: row.thread_id,
            task_id: row.task_id,
            summary,
            category,
            hidden_count,
        });
    }

    let detail: Value = serde_json::from_str(&row.body_or_detail).map_err(|err| {
        CoreError::StoredDataDamaged(format!(
            "corrupted redaction audit detail JSON for row {}: {err}",
            row.row_id
        ))
    })?;
    let widens = detail.get("widens").and_then(Value::as_bool);
    let target = row.target.as_deref().unwrap_or("");
    let summary = match row.kind.as_str() {
        "redaction.surface" => {
            if widens == Some(true) {
                "Redaction surface updated (expanded visibility)".to_owned()
            } else {
                "Redaction surface updated".to_owned()
            }
        }
        "redaction.format" => {
            let format_label = BUILTINS
                .iter()
                .find(|b| b.id == target)
                .map(|b| b.label.to_owned())
                .unwrap_or_else(|| scrub_ledger_text(target, person));
            let verb = if widens == Some(true) {
                "turned off"
            } else {
                "turned on"
            };
            cut_safely(&format!("{format_label} {verb}"), LEDGER_SUMMARY_MAX)
        }
        "redaction.project" => {
            let project_name = store
                .project(target)
                .ok()
                .map(|project| project.name)
                .unwrap_or_else(|| "Project".to_owned());
            let state = if widens == Some(true) {
                "turned off"
            } else {
                "turned on"
            };
            cut_safely(
                &format!(
                    "{} redaction {state}",
                    scrub_ledger_text(&project_name, person)
                ),
                LEDGER_SUMMARY_MAX,
            )
        }
        "redaction.pattern" => {
            if widens == Some(true) {
                "Custom pattern changed or removed".to_owned()
            } else {
                "Custom pattern saved".to_owned()
            }
        }
        _ => scrub_ledger_text(&row.kind, person),
    };
    Ok(RedactionLedgerEntry {
        id: format!("audit:{}", row.row_id),
        at: row.at,
        source: "settings".to_owned(),
        thread_id: row.thread_id,
        task_id: None,
        summary,
        category: Some(scrub_ledger_text(&row.kind, person)),
        hidden_count: 0,
    })
}

fn scrub_ledger_text(text: &str, person: &Redactor) -> String {
    let locked = Redactor::locked().labelled(text);
    let masked = person.labelled(&locked).replace("[redacted]", "••••••••");
    cut_safely(&masked, LEDGER_SUMMARY_MAX)
}

fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_store() -> (orbyn_util::testing::TempDir, Store) {
        let dir = orbyn_util::testing::TempDir::new();
        let store = Store::open(&dir.path().join("redaction.sqlite3"), "epoch-1").unwrap();
        (dir, store)
    }

    #[test]
    fn ledger_entry_fails_closed_on_corrupt_crew_json() {
        let (_dir, store) = test_store();
        let row = StoredRedactionLedgerRow {
            row_id: 7,
            source_kind: "crew".to_owned(),
            at: "2026-01-01T00:00:00Z".to_owned(),
            kind: "secret_withheld".to_owned(),
            thread_id: None,
            task_id: None,
            target: None,
            body_or_detail: "{corrupt".to_owned(),
        };
        let err = ledger_entry(&store, row, &Redactor::default()).unwrap_err();
        assert!(
            matches!(err, CoreError::StoredDataDamaged(_)),
            "expected StoredDataDamaged on corrupt crew ledger JSON, got {err:?}"
        );
    }

    #[test]
    fn ledger_entry_fails_closed_on_corrupt_audit_detail_json() {
        let (_dir, store) = test_store();
        let row = StoredRedactionLedgerRow {
            row_id: 9,
            source_kind: "audit".to_owned(),
            at: "2026-01-01T00:00:00Z".to_owned(),
            kind: "redaction.format".to_owned(),
            thread_id: None,
            task_id: None,
            target: Some("aws_key".to_owned()),
            body_or_detail: "{corrupt".to_owned(),
        };
        let err = ledger_entry(&store, row, &Redactor::default()).unwrap_err();
        assert!(
            matches!(err, CoreError::StoredDataDamaged(_)),
            "expected StoredDataDamaged on corrupt audit detail JSON, got {err:?}"
        );
    }
}
