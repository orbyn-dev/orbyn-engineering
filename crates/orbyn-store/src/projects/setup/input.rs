//! Claim the admitted input and retain its order across startup recovery.
use super::*;

pub(crate) fn capture_input(
    tx: &Transaction<'_>,
    run: &Run,
    prompt: &str,
    attachments: &[String],
) -> Result<()> {
    for id in attachments {
        if tx.execute(
            "UPDATE attachments SET admitted = 1 WHERE id = ?1 AND thread_id = ?2",
            params![id, run.thread_id],
        )? != 1
        {
            return Err(CoreError::Invalid("That attachment is not ready.".into()));
        }
    }
    if !attachments.is_empty() {
        tx.execute(
            "UPDATE runs SET admitted_attachment_ids = ?2 WHERE id = ?1",
            params![run.id, serde_json::to_string(attachments)?],
        )?;
    }
    let selection = tx
        .query_row(
            "SELECT t.engine, t.model, t.effort, t.options FROM threads t
        JOIN thread_setup s ON s.thread_id = t.id
        WHERE t.id = ?1 AND (s.run_id IS NULL OR s.run_id = ?2)
          AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id = ?1 AND id <> ?2)",
            params![run.thread_id, run.id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    if let Some((engine, model, effort, options)) = selection {
        let selection = ModelSelection {
            model,
            effort,
            options: serde_json::from_str(&options)?,
        };
        tx.execute("UPDATE thread_setup SET run_id = ?2, prompt = ?3, attachment_ids = ?4, engine = ?5, model_selection = ?6
            WHERE thread_id = ?1", params![run.thread_id, run.id, prompt, serde_json::to_string(attachments)?, engine, serde_json::to_string(&selection)?])?;
    }
    Ok(())
}
