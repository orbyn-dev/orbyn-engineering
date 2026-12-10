//! Sending a message from a person directly to a worker lane (`POST /api/crew/flow/messages/send`).
//! Enforces H1/H2/H7 without worker-to-worker hop or post limits, stores `sender = "person"`,
//! audits the send, and hands off through `deliver_crew_message`.

use std::sync::Arc;

use orbyn_contracts::{
    CrewAddressee, CrewAuthor, CrewError, CrewHash, CrewId, CrewLongText, CrewMember, CrewMessage,
    CrewObject, CrewRole, CrewToken, ErrorCode, FlowDeliveryMode, FlowSendMessageBody,
    FlowSendMessageResult, MessageKind,
};
use serde_json::json;

use super::deliver::Target;
use crate::app::Core;
use crate::crew::flow::map::delivery_of;
use crate::crew::flow::scrub::Scrub;
use crate::crew::guard::{refuse_leak, refuse_secret};
use crate::crew::tool::stamp_now;
use crate::crew::{valid_id, wire_name};
use crate::error::{CoreError, Result};
use crate::store::AuditRecord;

const PREVIEW_CHARS: usize = 80;

fn crew_to_core(error: CrewError) -> CoreError {
    match error.code {
        ErrorCode::RunEnded => CoreError::RunClosed,
        ErrorCode::UnknownMember => CoreError::NotFound(error.message),
        ErrorCode::NotAuthorized => CoreError::PolicyDenied(error.message),
        ErrorCode::DiskLow => CoreError::DiskLow(error.message),
        _ => CoreError::Invalid(error.message),
    }
}

impl Core {
    /// Sends a person's message to one active worker in `body.crew`, returning how it was delivered
    /// (`live` vs `held`), the worker engine's expected delivery (`live` vs `next_turn`), and a
    /// scrubbed short preview.
    pub async fn crew_send_lane_message(
        self: &Arc<Self>,
        body: &FlowSendMessageBody,
        actor: &str,
    ) -> Result<FlowSendMessageResult> {
        self.crew_preview_only()?;
        valid_id(&body.crew)?;
        CrewMember::new(&body.to).map_err(|why| CoreError::Invalid(format!("to: {why}")))?;
        let trimmed = body.body.trim();
        if trimmed.is_empty() {
            return Err(CoreError::Invalid("body: message body is required".into()));
        }
        let limits = self.crew_bus.limits();
        if trimmed.chars().count() > limits.body_chars {
            return Err(CoreError::Invalid(format!(
                "body: at most {} characters",
                limits.body_chars
            )));
        }
        let kind = body.kind.unwrap_or(MessageKind::Fact);

        let guard = self.crew_bus.lock.lock().await;
        let members = self.store.crew_tasks_in_crew(&body.crew)?;
        if members.is_empty() {
            return Err(CoreError::NotFound(format!("crew {}", body.crew)));
        }
        let (task, run) = members
            .iter()
            .find(|(_, run)| run.member == body.to)
            .ok_or_else(|| CoreError::NotFound(format!("member {}", body.to)))?
            .clone();
        if crate::crew::lifecycle::is_final(&task.state) {
            return Err(CoreError::RunClosed);
        }

        let crew_id = CrewId::new(body.crew.clone()).map_err(CoreError::Invalid)?;
        let run_id = CrewId::new(task.run_id.clone()).map_err(CoreError::Invalid)?;
        let to = CrewAddressee::new(body.to.clone()).map_err(CoreError::Invalid)?;
        let body_text = CrewLongText::new(trimmed.to_owned()).map_err(CoreError::Invalid)?;
        let author = CrewAuthor {
            role: CrewRole::Person,
            engine: CrewToken::new("person").map_err(CoreError::Invalid)?,
            member: None,
        };
        let now = stamp_now().map_err(crew_to_core)?;
        let mut message = CrewMessage {
            v: 0,
            id: CrewHash::new(format!("sha256:{}", "0".repeat(64))).map_err(CoreError::Invalid)?,
            crew_id,
            author,
            created_at: now,
            run_id,
            to,
            kind,
            body: body_text,
            refs: None,
            in_reply_to: None,
            expects_reply: None,
            wait_seconds: None,
        };
        message.validate().map_err(crew_to_core)?;
        message.id = CrewObject::Message(message.clone())
            .computed_id()
            .map_err(crew_to_core)?;

        let object = CrewObject::Message(message.clone()).to_value();
        refuse_secret(&object).map_err(crew_to_core)?;
        let needles = self.crew_key_needles(&body.crew).map_err(crew_to_core)?;
        refuse_leak(&object, &needles).map_err(crew_to_core)?;

        self.store
            .add_crew_member_object(&task.id, &CrewObject::Message(message.clone()))?;
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "crew.flow.message.send".to_owned(),
            target: message.id.as_str().to_owned(),
            decision: None,
            source: "crew".to_owned(),
            thread_id: run.worker_thread_id.clone(),
            run_id: Some(task.run_id.clone()),
            detail: json!({
                "crew": body.crew,
                "task": task.id,
                "to": run.member,
                "kind": wire_name(&kind),
            }),
        })?;

        let engine = self
            .store
            .crew_route_decisions(&task.id)?
            .pop()
            .map(|r| r.engine.as_str().to_owned())
            .or_else(|| {
                run.worker_thread_id
                    .as_deref()
                    .and_then(|t| self.store.thread(t).ok())
                    .map(|t| t.engine)
            })
            .unwrap_or_else(|| "none".to_owned());

        drop(guard);
        self.crew_bus.wake.notify_waiters();

        let target = Target {
            recipient: run.member.clone(),
            thread: run.worker_thread_id.clone(),
            task: Some(task.id.clone()),
            guard: true,
        };
        let mode = self.deliver_crew_message(&message, &target, &needles);
        let delivery = delivery_of(Some(mode)).unwrap_or(FlowDeliveryMode::Held);
        let expected_delivery = self.engine_message_delivery(&engine).await?;
        let person = self.display_redactor()?;
        let scrub = Scrub::of_crew(self, &person, &body.crew)?;
        let preview: String = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
        let label = scrub.text(&preview, PREVIEW_CHARS);

        Ok(FlowSendMessageResult {
            id: message.id.as_str().to_owned(),
            to: run.member,
            delivery,
            expected_delivery,
            label,
        })
    }
}
