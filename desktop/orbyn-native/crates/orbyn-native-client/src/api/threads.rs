//! Thread CRUD, turns, attachments, approvals, questions, session plans, and stream mux control.

use orbyn_contracts::{
    AnswerQuestion, Approval, ApprovalState, Attachment, CreateThread, DecideApproval, ForcedStop,
    QuestionRequest, QuestionState, Run, SessionPlanState, StartRun, SteerResult, SteerRun, Thread,
    ThreadItemRecord, ThreadMessage, UpdateSessionPlan, UpdateThread,
};

use crate::api::{SubscribeTopicRequest, UnsubscribeTopicRequest};
use crate::client::{ClientError, OrbyndClient};

impl OrbyndClient {
    /// `GET /api/threads/{id}`
    pub async fn get_thread(&self, thread_id: &str) -> Result<Thread, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id])?;
        self.get_json(url).await
    }

    /// `POST /api/threads`
    pub async fn create_thread(&self, body: &CreateThread) -> Result<Thread, ClientError> {
        let url = self.endpoint("/api/threads")?;
        self.post_json(url, body).await
    }

    /// `PATCH /api/threads/{id}`
    pub async fn update_thread(
        &self,
        thread_id: &str,
        body: &UpdateThread,
    ) -> Result<Thread, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id])?;
        self.patch_json(url, body).await
    }

    /// Convenience helper calling `PATCH /api/threads/{id}` with `title`.
    pub async fn rename_thread(&self, thread_id: &str, title: &str) -> Result<Thread, ClientError> {
        let patch = UpdateThread {
            title: Some(title.to_owned()),
            ..UpdateThread::default()
        };
        self.update_thread(thread_id, &patch).await
    }

    /// Convenience helper calling `PATCH /api/threads/{id}` with `archived`.
    pub async fn set_thread_archived(
        &self,
        thread_id: &str,
        archived: bool,
    ) -> Result<Thread, ClientError> {
        let patch = UpdateThread {
            archived: Some(archived),
            ..UpdateThread::default()
        };
        self.update_thread(thread_id, &patch).await
    }

    /// `DELETE /api/threads/{id}`
    pub async fn delete_thread(&self, thread_id: &str) -> Result<(), ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id])?;
        self.delete_no_content(url).await
    }

    /// `GET /api/threads/{id}/messages`
    pub async fn list_thread_messages(
        &self,
        thread_id: &str,
        limit: Option<usize>,
    ) -> Result<Vec<ThreadMessage>, ClientError> {
        let mut url = self.endpoint_segments("/api/threads", &[thread_id, "messages"])?;
        if let Some(limit) = limit {
            url.query_pairs_mut()
                .append_pair("limit", &limit.to_string());
        }
        self.get_json(url).await
    }

    /// `GET /api/threads/{id}/items`
    pub async fn list_thread_items(
        &self,
        thread_id: &str,
    ) -> Result<Vec<ThreadItemRecord>, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "items"])?;
        self.get_json(url).await
    }

    /// `POST /api/threads/{id}/runs`
    pub async fn send_turn(&self, thread_id: &str, body: &StartRun) -> Result<Run, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "runs"])?;
        self.post_json(url, body).await
    }

    /// `POST /api/runs/{run_id}/cancel`
    pub async fn cancel_run(&self, run_id: &str) -> Result<(), ClientError> {
        let url = self.endpoint_segments("/api/runs", &[run_id, "cancel"])?;
        self.post_no_content(url).await
    }

    /// `POST /api/threads/{id}/force-stop`
    pub async fn force_stop_thread(&self, thread_id: &str) -> Result<ForcedStop, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "force-stop"])?;
        self.post_empty(url).await
    }

    /// `POST /api/threads/{id}/steer`
    pub async fn steer_run(
        &self,
        thread_id: &str,
        body: &SteerRun,
    ) -> Result<SteerResult, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "steer"])?;
        self.post_json(url, body).await
    }

    /// `GET /api/threads/{id}/attachments`
    pub async fn list_attachments(&self, thread_id: &str) -> Result<Vec<Attachment>, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "attachments"])?;
        self.get_json(url).await
    }

    /// `POST /api/threads/{id}/attachments?name=...`
    pub async fn upload_attachment(
        &self,
        thread_id: &str,
        name: &str,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<Attachment, ClientError> {
        let mut url = self.endpoint_segments("/api/threads", &[thread_id, "attachments"])?;
        url.query_pairs_mut().append_pair("name", name);
        self.post_bytes_json(url, content_type, bytes).await
    }

    /// `GET /api/attachments/{id}/content`
    pub async fn attachment_content(
        &self,
        attachment_id: &str,
    ) -> Result<(Option<String>, Vec<u8>), ClientError> {
        let url = self.endpoint_segments("/api/attachments", &[attachment_id, "content"])?;
        self.get_bytes(url).await
    }

    /// `DELETE /api/attachments/{id}`
    pub async fn delete_attachment(&self, attachment_id: &str) -> Result<(), ClientError> {
        let url = self.endpoint_segments("/api/attachments", &[attachment_id])?;
        self.delete_no_content(url).await
    }

    /// `GET /api/approvals`
    pub async fn list_approvals(
        &self,
        state: Option<ApprovalState>,
    ) -> Result<Vec<Approval>, ClientError> {
        let mut url = self.endpoint("/api/approvals")?;
        if let Some(state) = state {
            let value = match state {
                ApprovalState::Pending => "pending",
                ApprovalState::Allowed => "allowed",
                ApprovalState::Denied => "denied",
                ApprovalState::Expired => "expired",
            };
            url.query_pairs_mut().append_pair("state", value);
        }
        self.get_json(url).await
    }

    /// `POST /api/approvals/{id}/decide`
    pub async fn decide_approval(
        &self,
        approval_id: &str,
        body: &DecideApproval,
    ) -> Result<Approval, ClientError> {
        let url = self.endpoint_segments("/api/approvals", &[approval_id, "decide"])?;
        self.post_json(url, body).await
    }

    /// Approves an open approval request.
    pub async fn approve_request(
        &self,
        approval_id: &str,
        remember: bool,
        feedback: Option<String>,
    ) -> Result<Approval, ClientError> {
        let body = DecideApproval {
            allow: true,
            remember,
            feedback,
        };
        self.decide_approval(approval_id, &body).await
    }

    /// Denies an open approval request.
    pub async fn deny_request(
        &self,
        approval_id: &str,
        feedback: Option<String>,
    ) -> Result<Approval, ClientError> {
        let body = DecideApproval {
            allow: false,
            remember: false,
            feedback,
        };
        self.decide_approval(approval_id, &body).await
    }

    /// `GET /api/questions`
    pub async fn list_questions(
        &self,
        state: Option<QuestionState>,
        thread_id: Option<&str>,
    ) -> Result<Vec<QuestionRequest>, ClientError> {
        let mut url = self.endpoint("/api/questions")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(state) = state {
                let value = match state {
                    QuestionState::Pending => "pending",
                    QuestionState::Answered => "answered",
                    QuestionState::Dismissed => "dismissed",
                    QuestionState::Expired => "expired",
                };
                pairs.append_pair("state", value);
            }
            if let Some(thread_id) = thread_id {
                pairs.append_pair("thread_id", thread_id);
            }
        }
        self.get_json(url).await
    }

    /// `POST /api/questions/{id}/answer`
    pub async fn answer_question(
        &self,
        question_id: &str,
        body: &AnswerQuestion,
    ) -> Result<QuestionRequest, ClientError> {
        let url = self.endpoint_segments("/api/questions", &[question_id, "answer"])?;
        self.post_json(url, body).await
    }

    /// `POST /api/questions/{id}/dismiss`
    pub async fn dismiss_question(
        &self,
        question_id: &str,
    ) -> Result<QuestionRequest, ClientError> {
        let url = self.endpoint_segments("/api/questions", &[question_id, "dismiss"])?;
        self.post_empty(url).await
    }

    /// `POST /api/threads/{id}/session-plan`
    pub async fn update_session_plan(
        &self,
        thread_id: &str,
        body: &UpdateSessionPlan,
    ) -> Result<SessionPlanState, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "session-plan"])?;
        self.post_json(url, body).await
    }

    /// `GET /api/threads/{id}/session-plan/history`
    pub async fn session_plan_history(
        &self,
        thread_id: &str,
    ) -> Result<Vec<SessionPlanState>, ClientError> {
        let url =
            self.endpoint_segments("/api/threads", &[thread_id, "session-plan", "history"])?;
        self.get_json(url).await
    }

    /// `POST /api/stream/{stream_id}/subscribe`
    pub async fn subscribe_stream_topic(
        &self,
        stream_id: &str,
        body: &SubscribeTopicRequest,
    ) -> Result<(), ClientError> {
        let url = self.endpoint_segments("/api/stream", &[stream_id, "subscribe"])?;
        self.post_json_no_content(url, body).await
    }

    /// `POST /api/stream/{stream_id}/unsubscribe`
    pub async fn unsubscribe_stream_topic(
        &self,
        stream_id: &str,
        topic: &str,
    ) -> Result<(), ClientError> {
        let url = self.endpoint_segments("/api/stream", &[stream_id, "unsubscribe"])?;
        let body = UnsubscribeTopicRequest {
            topic: topic.to_owned(),
        };
        self.post_json_no_content(url, &body).await
    }
}
