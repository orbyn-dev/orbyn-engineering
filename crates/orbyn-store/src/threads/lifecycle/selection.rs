//! Thread model selection writes shared by patch and queue promotion.
use super::*;
/// Keys with an empty value leave the map, so `""` means the engine's default.
fn merge_options(current: &mut BTreeMap<String, String>, changes: &BTreeMap<String, String>) {
    for (key, value) in changes {
        if value.trim().is_empty() {
            current.remove(key);
        } else {
            current.insert(key.clone(), value.trim().to_owned());
        }
    }
}

/// Writes a selection onto a thread. Absent parts are left alone and an empty
/// string goes back to the engine's default.
pub(crate) fn apply_selection(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    id: &str,
    model: Option<&str>,
    effort: Option<&str>,
    options: Option<&BTreeMap<String, String>>,
) -> Result<()> {
    let alias = "config:reasoning_effort";
    let mut effort = effort;
    let mut changes = options.cloned().unwrap_or_default();
    if model.is_some() || effort.is_some() || changes.contains_key(alias) {
        let old = tx
            .query_row(
                "SELECT model FROM threads WHERE id = ?1 AND engine = 'orbyn-harness'",
                [id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        if let Some(previous) = old {
            let switched = model
                .is_some_and(|m| Some(m.trim()).filter(|v| !v.is_empty()) != previous.as_deref());
            if switched {
                reset_occupancy(tx, appended, id)?;
            }
            if effort.is_some() || (switched && !changes.contains_key(alias)) {
                changes.insert(alias.into(), String::new());
            }
            if switched || changes.contains_key(alias) {
                effort = Some(effort.unwrap_or_default());
            }
        }
    }
    if let Some(model) = model {
        let value = Some(model.trim()).filter(|model| !model.is_empty());
        tx.execute(
            "UPDATE threads SET model = ?2 WHERE id = ?1",
            params![id, value],
        )?;
        notify(tx, appended, id, "model")?;
    }
    if let Some(effort) = effort {
        let value = Some(effort.trim()).filter(|effort| !effort.is_empty());
        tx.execute(
            "UPDATE threads SET effort = ?2 WHERE id = ?1",
            params![id, value],
        )?;
        notify(tx, appended, id, "effort")?;
    }
    if !changes.is_empty() {
        let text: String =
            tx.query_row("SELECT options FROM threads WHERE id = ?1", [id], |row| {
                row.get(0)
            })?;
        let mut current: BTreeMap<String, String> = serde_json::from_str(&text)?;
        merge_options(&mut current, &changes);
        tx.execute(
            "UPDATE threads SET options = ?2 WHERE id = ?1",
            params![id, serde_json::to_string(&current)?],
        )?;
        notify(tx, appended, id, "options")?;
    }
    Ok(())
}

fn reset_occupancy(tx: &Transaction<'_>, appended: &mut Appended, id: &str) -> Result<()> {
    // Clear the current meter and supersede earlier occupancy on replay.
    // Run usage and request rows still belong to the prior model.
    tx.execute("UPDATE threads SET usage = NULL WHERE id = ?1", [id])?;
    insert_event(
        tx,
        appended,
        id,
        None,
        &AgUiEvent::Custom {
            name: "usage".into(),
            value: Value::Null,
        },
    )?;
    Ok(())
}

/// Engine changes replace the entire selection, including any explicit default.
pub(crate) fn replace_engine_selection(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    id: &str,
    engine: &str,
    selection: &orbyn_contracts::ModelSelection,
    handoff: &str,
) -> Result<()> {
    let reset: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?1
        AND (engine='orbyn-harness' OR ?2='orbyn-harness')
        AND (engine IS NOT ?2 OR model IS NOT ?3))",
        params![id, engine, selection.model],
        |row| row.get(0),
    )?;
    if reset {
        reset_occupancy(tx, appended, id)?;
    }
    tx.execute(
        "UPDATE threads SET engine = ?2, model = ?3, effort = ?4, options = ?5,
            engine_session = NULL, handoff = ?6 WHERE id = ?1",
        params![
            id,
            engine,
            selection.model,
            selection.effort,
            serde_json::to_string(&selection.options)?,
            handoff
        ],
    )?;
    Ok(())
}
