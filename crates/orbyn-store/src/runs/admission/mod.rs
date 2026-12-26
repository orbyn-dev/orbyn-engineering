//! Atomic run admission and the inputs it claims.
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
        self.run_changed(self.commit(|tx, appended| {
            let run = crate::runs::admit_in(tx, appended, &self.epoch, &admission)?;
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
            Ok(run)
        }))
    }
}
