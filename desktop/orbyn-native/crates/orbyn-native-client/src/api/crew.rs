//! Crew roster, team setup, channel handoffs, goals, Needs You inbox, lead, and Flow board.

use orbyn_contracts::{
    CrewDashboard, CrewDashboardProjects, CrewGlobalSettings, CrewGoal, CrewLeadLive, FlowBoard,
    NeedsYouAnswerBody, NeedsYouAnswered, NeedsYouDismissBody, NeedsYouDismissed, NeedsYouList,
    ProjectCrewProfile, Run, SetupProbeProposal, ThreadBotsResponse, ThreadPostDecision,
    ThreadPostRequest,
};

use crate::api::{GoalControlRequest, GoalStartRequest};
use crate::client::{ClientError, OrbyndClient, SseStream};

impl OrbyndClient {
    /// `GET /api/crew/settings`
    pub async fn crew_settings(&self) -> Result<CrewGlobalSettings, ClientError> {
        let url = self.endpoint("/api/crew/settings")?;
        self.get_json(url).await
    }

    /// `PUT /api/crew/settings`
    pub async fn update_crew_settings(
        &self,
        body: &CrewGlobalSettings,
    ) -> Result<CrewGlobalSettings, ClientError> {
        let url = self.endpoint("/api/crew/settings")?;
        self.put_json(url, body).await
    }

    /// `PUT /api/crew/projects/{project_id}/profile`
    pub async fn update_crew_profile(
        &self,
        project_id: &str,
        body: &ProjectCrewProfile,
    ) -> Result<ProjectCrewProfile, ClientError> {
        let url = self.endpoint_segments("/api/crew/projects", &[project_id, "profile"])?;
        self.put_json(url, body).await
    }

    /// `DELETE /api/crew/projects/{project_id}/profile`
    pub async fn delete_crew_profile(
        &self,
        project_id: &str,
    ) -> Result<ProjectCrewProfile, ClientError> {
        let url = self.endpoint_segments("/api/crew/projects", &[project_id, "profile"])?;
        self.delete_json(url).await
    }

    /// `POST /api/crew/projects/{project_id}/profile/probe`
    pub async fn probe_crew_profile(
        &self,
        project_id: &str,
    ) -> Result<SetupProbeProposal, ClientError> {
        let url =
            self.endpoint_segments("/api/crew/projects", &[project_id, "profile", "probe"])?;
        self.post_empty(url).await
    }

    /// `GET /api/crew/threads/{thread_id}/bots`
    pub async fn crew_thread_bots(
        &self,
        thread_id: &str,
    ) -> Result<ThreadBotsResponse, ClientError> {
        let url = self.endpoint_segments("/api/crew/threads", &[thread_id, "bots"])?;
        self.get_json(url).await
    }

    /// `POST /api/crew/threads/{thread_id}/channel/post`
    pub async fn post_crew_channel(
        &self,
        thread_id: &str,
        body: &ThreadPostRequest,
    ) -> Result<ThreadPostDecision, ClientError> {
        let url = self.endpoint_segments("/api/crew/threads", &[thread_id, "channel", "post"])?;
        self.post_json(url, body).await
    }

    /// `POST /api/crew/threads/{thread_id}/bots/{bot_id}/stop`
    pub async fn stop_crew_bot(
        &self,
        thread_id: &str,
        bot_id: &str,
    ) -> Result<ThreadBotsResponse, ClientError> {
        let url =
            self.endpoint_segments("/api/crew/threads", &[thread_id, "bots", bot_id, "stop"])?;
        self.post_empty(url).await
    }

    /// `POST /api/crew/threads/{thread_id}/stop-all`
    pub async fn stop_all_crew_bots(
        &self,
        thread_id: &str,
    ) -> Result<ThreadBotsResponse, ClientError> {
        let url = self.endpoint_segments("/api/crew/threads", &[thread_id, "stop-all"])?;
        self.post_empty(url).await
    }

    /// `POST /api/crew/threads/{thread_id}/goal/start`
    pub async fn start_crew_goal(
        &self,
        thread_id: &str,
        body: &GoalStartRequest,
    ) -> Result<Run, ClientError> {
        let url = self.endpoint_segments("/api/crew/threads", &[thread_id, "goal", "start"])?;
        self.post_json(url, body).await
    }

    /// `POST /api/crew/threads/{thread_id}/goal`
    pub async fn control_crew_goal(
        &self,
        thread_id: &str,
        body: &GoalControlRequest,
    ) -> Result<CrewGoal, ClientError> {
        let url = self.endpoint_segments("/api/crew/threads", &[thread_id, "goal"])?;
        self.post_json(url, body).await
    }

    /// `GET /api/crew/threads/{thread_id}/channel/stream`
    pub async fn stream_crew_channel(&self, thread_id: &str) -> Result<SseStream, ClientError> {
        let url = self.endpoint_segments("/api/crew/threads", &[thread_id, "channel", "stream"])?;
        self.stream_sse_url(url, None).await
    }

    /// `GET /api/crew/needs-you`
    pub async fn crew_needs_you(&self) -> Result<NeedsYouList, ClientError> {
        let url = self.endpoint("/api/crew/needs-you")?;
        self.get_json(url).await
    }

    /// `POST /api/crew/needs-you/answer`
    pub async fn answer_crew_needs_you(
        &self,
        body: &NeedsYouAnswerBody,
    ) -> Result<NeedsYouAnswered, ClientError> {
        let url = self.endpoint("/api/crew/needs-you/answer")?;
        self.post_json(url, body).await
    }

    /// `POST /api/crew/needs-you/dismiss`
    pub async fn dismiss_crew_needs_you(
        &self,
        body: &NeedsYouDismissBody,
    ) -> Result<NeedsYouDismissed, ClientError> {
        let url = self.endpoint("/api/crew/needs-you/dismiss")?;
        self.post_json(url, body).await
    }

    /// `GET /api/crew/dashboard`
    pub async fn crew_dashboard(
        &self,
        project_id: &str,
        days: Option<u32>,
        utc_offset_minutes: Option<i32>,
    ) -> Result<CrewDashboard, ClientError> {
        let mut url = self.endpoint("/api/crew/dashboard")?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("project", project_id);
            if let Some(days) = days {
                pairs.append_pair("days", &days.to_string());
            }
            if let Some(offset) = utc_offset_minutes {
                pairs.append_pair("utc_offset_minutes", &offset.to_string());
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/crew/dashboard/projects`
    pub async fn crew_home_projects(&self) -> Result<CrewDashboardProjects, ClientError> {
        let url = self.endpoint("/api/crew/dashboard/projects")?;
        self.get_json(url).await
    }

    /// `GET /api/crew/lead/{thread_id}/live`
    pub async fn crew_lead_live(&self, thread_id: &str) -> Result<CrewLeadLive, ClientError> {
        let url = self.endpoint_segments("/api/crew/lead", &[thread_id, "live"])?;
        self.get_json(url).await
    }

    /// `GET /api/crew/flow/board`
    pub async fn crew_flow_board(
        &self,
        crew_id: &str,
        q: Option<&str>,
    ) -> Result<FlowBoard, ClientError> {
        let mut url = self.endpoint("/api/crew/flow/board")?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("crew", crew_id);
            if let Some(q) = q {
                pairs.append_pair("q", q);
            }
        }
        self.get_json(url).await
    }
}
