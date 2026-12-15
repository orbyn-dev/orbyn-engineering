//! The approval ledger, written by the core only (docs/crew.md: "Every approval and denial is in
//! the ledger with its reason").

use serde_json::Value;

pub(in crate::crew) use orbyn_crew::autopilot::ledger::{safe, shown_masked};
pub(super) use orbyn_crew::autopilot::ledger::{safe_masked, shown};

use crate::app::Core;
use crate::error::Result;
use crate::store::CrewTask;

impl Core {
    /// Appends one row. An error is the caller's to turn into a denial.
    pub(super) fn autopilot_record(
        &self,
        task: &CrewTask,
        kind: &str,
        body: &Value,
        needles: &[String],
    ) -> Result<i64> {
        let mut body = body.clone();
        if let Some(title) = self.autopilot_task_title(task) {
            body["title"] = Value::String(title);
        }
        self.store
            .add_crew_autopilot_event(&task.id, &task.crew_id, kind, &safe(&body, needles))
    }

    /// The task's title as the person sees it: the lead thread's title for the run the task belongs to. A failed
    /// read is `None`, never an error: the ledger row matters more than its title.
    fn autopilot_task_title(&self, task: &CrewTask) -> Option<String> {
        let run = self.store.crew_run(&task.id).ok().flatten()?;
        let title = self.store.thread(&run.lead_thread_id).ok()?.title;
        let title = title.trim().to_owned();
        (!title.is_empty()).then_some(title)
    }
}
