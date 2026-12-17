//! The thin Chief `crew_delegate(action="present")` command: resolves a goal step's current attempt
//! and presents one selected final file through the same validation and storage as the Person route.
//! Removal stays on the Person route.

use std::sync::Arc;

use orbyn_contracts::{CrewError, PresentDeliverableRequest, Thread};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::tool::invalid;
use crate::error::CoreError;

fn field<'a>(args: &'a Value, key: &str) -> Result<&'a str, CrewError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid(format!("{key}: required non-empty string")))
}

fn public_error(error: CoreError) -> CrewError {
    invalid(error.public_message())
}

pub(super) async fn present(
    core: &Arc<Core>,
    thread: &Thread,
    args: &Value,
) -> Result<Value, CrewError> {
    let Some(fields) = args.as_object() else {
        return Err(invalid("arguments: an object"));
    };
    if let Some(extra) = fields
        .keys()
        .find(|key| !["action", "goal_id", "step_id", "path", "reason"].contains(&key.as_str()))
    {
        return Err(invalid(format!(
            "{extra}: not an argument of crew_delegate present"
        )));
    }
    let goal_id = field(args, "goal_id")?;
    let step_id = field(args, "step_id")?;
    let path = field(args, "path")?;
    let goal = core
        .store
        .crew_goal(&thread.id)
        .map_err(public_error)?
        .filter(|goal| goal.id == goal_id)
        .ok_or_else(|| invalid("The goal is no longer current."))?;
    let attempt = goal
        .attempts
        .iter()
        .filter(|attempt| attempt.step_id == step_id && attempt.superseded_at.is_none())
        .max_by_key(|attempt| (attempt.queued_at.as_str(), attempt.task_id.as_str()))
        .ok_or_else(|| invalid("No attempt is recorded for that goal step."))?;
    let request = PresentDeliverableRequest {
        task_id: attempt.task_id.clone(),
        path: path.to_owned(),
    };
    let deliverable = core
        .present_deliverable_as_chief(&thread.id, &request)
        .map_err(public_error)?;
    Ok(json!({"deliverable": deliverable}))
}
