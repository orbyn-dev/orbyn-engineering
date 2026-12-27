//! Atomic run admission and the inputs it claims.
pub(super) mod attempt;
use crate::{Store, error::Result, setup::capture_input};
use orbyn_contracts::Run;

impl Store {
    /// Capture the first admission and its attachments in the same transaction.
    pub fn admit_prepared_run(
        &self,
        admission: crate::Admission<'_>,
        attachments: &[String],
        goal: Option<(&orbyn_contracts::CrewGoal, Option<&str>)>,
    ) -> Result<Run> {
        self.admit_prepared_once(admission, attachments, goal, None)
            .map(|(run, _)| run)
    }

    pub fn admit_prepared_once(
        &self,
        admission: crate::Admission<'_>,
        attachments: &[String],
        goal: Option<(&orbyn_contracts::CrewGoal, Option<&str>)>,
        attempt: Option<&crate::SendAttempt>,
    ) -> Result<(Run, bool)> {
        let result = self.commit(|tx, appended| {
            if let Some(key) = attempt
                && let Some(run) = key.read(tx, admission.thread_id)?
            {
                return Ok((run, true));
            }
            if let Some(key) = attempt {
                key.check_mode(tx, admission.thread_id)?;
                key.pin_images(tx, admission.thread_id, attachments)?;
            }
            let run = crate::runs::admit_in(tx, appended, &self.epoch, &admission)?;
            if let Some(expected) = attempt.and_then(|key| key.expected) {
                tx.execute(
                    "UPDATE runs SET expected_mode = ?2 WHERE id = ?1",
                    [&run.id, &serde_json::to_string(&expected)?],
                )?;
            }
            capture_input(tx, &run, admission.prompt, attachments)?;
            if let Some((goal, expected)) = goal {
                crate::crew_goal::record_planning(
                    tx,
                    &self.epoch,
                    admission.thread_id,
                    &run.id,
                    goal,
                    expected,
                )?;
            }
            if let Some(key) = attempt {
                key.save(tx, admission.thread_id, &run)?;
            }
            Ok((run, false))
        });
        if matches!(result, Ok((_, true))) {
            result
        } else {
            self.run_changed(result)
        }
    }
}
