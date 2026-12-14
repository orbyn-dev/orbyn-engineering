//! Pure-Rust sidebar view model: project grouping, filtering, search, sorting, and live status.

use std::collections::{BTreeMap, HashMap, HashSet};

use orbyn_contracts::{
    AgUiEvent, Approval, ApprovalState, BotSessionState, Project, QuestionRequest, QuestionState,
    RunState, Thread, ThreadChannelState,
};
use serde_json::Value;

use crate::sse::StreamEvent;

/// Thread archive filter for [`SidebarState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarFilter {
    #[default]
    Active,
    All,
    Archived,
}

/// Single thread row rendered inside a [`SidebarProjectGroup`].
#[derive(Debug, Clone, PartialEq)]
pub struct SidebarThreadItem {
    pub thread: Thread,
    pub unread: bool,
    pub running: bool,
    pub awaiting_approval: bool,
    pub active_run_id: Option<String>,
    pub pending_approval_count: u32,
    pub pending_question_count: u32,
    pub crew_state: Option<ThreadChannelState>,
    pub active_bot_count: u32,
}

impl SidebarThreadItem {
    fn from_thread(thread: Thread) -> Self {
        let unread = thread.lifecycle.as_ref().is_some_and(|l| l.unread);
        let active_run_id = thread.active_run.as_ref().map(|r| r.id.clone());
        let running = thread.active_run.as_ref().is_some_and(|r| {
            matches!(
                r.state,
                RunState::Admitted | RunState::Starting | RunState::Running
            )
        });
        let awaiting_approval = thread
            .active_run
            .as_ref()
            .is_some_and(|r| r.state == RunState::AwaitingApproval);
        Self {
            thread,
            unread,
            running,
            awaiting_approval,
            active_run_id,
            pending_approval_count: 0,
            pending_question_count: 0,
            crew_state: None,
            active_bot_count: 0,
        }
    }

    fn is_archived(&self) -> bool {
        self.thread
            .lifecycle
            .as_ref()
            .and_then(|l| l.archived_at.as_ref())
            .is_some()
    }

    fn is_pinned(&self) -> bool {
        self.thread
            .lifecycle
            .as_ref()
            .and_then(|l| l.pinned_at.as_ref())
            .is_some()
    }

    fn recompute_awaiting(&mut self) {
        let run_waiting = self
            .thread
            .active_run
            .as_ref()
            .is_some_and(|r| r.state == RunState::AwaitingApproval);
        self.awaiting_approval =
            run_waiting || self.pending_approval_count > 0 || self.pending_question_count > 0;
    }

    fn copy_live_state_from(&mut self, prev: &Self) {
        self.pending_approval_count = prev.pending_approval_count;
        self.pending_question_count = prev.pending_question_count;
        self.crew_state = prev.crew_state;
        self.active_bot_count = prev.active_bot_count;
        if self.thread.lifecycle.is_none() {
            self.unread = prev.unread;
        }
        self.recompute_awaiting();
    }

    fn apply_wait(&mut self, pending: bool, is_approval: bool) {
        let counter = if is_approval {
            &mut self.pending_approval_count
        } else {
            &mut self.pending_question_count
        };
        if pending {
            *counter = (*counter).max(1);
            self.running = false;
        } else {
            *counter = counter.saturating_sub(1);
        }
        self.recompute_awaiting();
    }
}

/// Project-grouped threads for the left sidebar.
#[derive(Debug, Clone, PartialEq)]
pub struct SidebarProjectGroup {
    pub project: Option<Project>,
    pub project_id: String,
    pub label: String,
    pub collapsed: bool,
    pub threads: Vec<SidebarThreadItem>,
}

/// Pure-Rust reactive sidebar state store.
#[derive(Debug, Clone, Default)]
pub struct SidebarState {
    projects: Vec<Project>,
    threads: HashMap<String, SidebarThreadItem>,
    collapsed_projects: HashSet<String>,
    filter: SidebarFilter,
    search_query: String,
    selected_thread_id: Option<String>,
}

impl SidebarState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_projects(&mut self, projects: Vec<Project>) {
        self.projects = projects;
    }

    pub fn set_threads(&mut self, threads: Vec<Thread>) {
        let previous = std::mem::take(&mut self.threads);
        for thread in threads {
            let mut item = SidebarThreadItem::from_thread(thread);
            if let Some(prev) = previous.get(&item.thread.id) {
                item.copy_live_state_from(prev);
            }
            self.threads.insert(item.thread.id.clone(), item);
        }
    }

    pub fn upsert_thread(&mut self, thread: Thread) {
        let mut item = SidebarThreadItem::from_thread(thread);
        if let Some(prev) = self.threads.get(&item.thread.id) {
            item.copy_live_state_from(prev);
        }
        self.threads.insert(item.thread.id.clone(), item);
    }

    pub fn remove_thread(&mut self, thread_id: &str) {
        self.threads.remove(thread_id);
        if self.selected_thread_id.as_deref() == Some(thread_id) {
            self.selected_thread_id = None;
        }
    }

    pub fn set_pending_approvals(&mut self, approvals: &[Approval]) {
        let mut counts: HashMap<&str, u32> = HashMap::new();
        for a in approvals
            .iter()
            .filter(|a| a.state == ApprovalState::Pending)
        {
            *counts.entry(a.thread_id.as_str()).or_insert(0) += 1;
        }
        for item in self.threads.values_mut() {
            item.pending_approval_count = counts.get(item.thread.id.as_str()).copied().unwrap_or(0);
            item.recompute_awaiting();
        }
    }

    pub fn set_pending_questions(&mut self, questions: &[QuestionRequest]) {
        let mut counts: HashMap<&str, u32> = HashMap::new();
        for q in questions
            .iter()
            .filter(|q| q.state == QuestionState::Pending)
        {
            *counts.entry(q.thread_id.as_str()).or_insert(0) += 1;
        }
        for item in self.threads.values_mut() {
            item.pending_question_count = counts.get(item.thread.id.as_str()).copied().unwrap_or(0);
            item.recompute_awaiting();
        }
    }

    pub fn set_filter(&mut self, filter: SidebarFilter) {
        self.filter = filter;
    }

    pub fn filter(&self) -> SidebarFilter {
        self.filter
    }

    pub fn set_search_query(&mut self, query: impl Into<String>) {
        self.search_query = query.into();
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn toggle_project_collapsed(&mut self, project_id: &str) {
        if !self.collapsed_projects.remove(project_id) {
            self.collapsed_projects.insert(project_id.to_owned());
        }
    }

    pub fn set_project_collapsed(&mut self, project_id: &str, collapsed: bool) {
        if collapsed {
            self.collapsed_projects.insert(project_id.to_owned());
        } else {
            self.collapsed_projects.remove(project_id);
        }
    }

    pub fn select_thread(&mut self, thread_id: Option<String>) {
        if let Some(ref id) = thread_id
            && let Some(item) = self.threads.get_mut(id)
        {
            item.unread = false;
        }
        self.selected_thread_id = thread_id;
    }

    pub fn selected_thread_id(&self) -> Option<&str> {
        self.selected_thread_id.as_deref()
    }

    pub fn thread_item(&self, thread_id: &str) -> Option<&SidebarThreadItem> {
        self.threads.get(thread_id)
    }

    /// Returns filtered, sorted, project-grouped thread lists.
    pub fn groups(&self) -> Vec<SidebarProjectGroup> {
        let needle = self.search_query.trim().to_lowercase();
        let project_by_id: HashMap<&str, &Project> =
            self.projects.iter().map(|p| (p.id.as_str(), p)).collect();

        let mut grouped: BTreeMap<String, Vec<SidebarThreadItem>> = BTreeMap::new();
        for item in self.threads.values() {
            let matches_filter = match self.filter {
                SidebarFilter::Active => !item.is_archived(),
                SidebarFilter::Archived => item.is_archived(),
                SidebarFilter::All => true,
            };
            if !matches_filter {
                continue;
            }
            if !needle.is_empty() {
                let project_name = project_by_id
                    .get(item.thread.project_id.as_str())
                    .map_or("", |p| p.name.as_str());
                if !item.thread.title.to_lowercase().contains(&needle)
                    && !item.thread.engine.to_lowercase().contains(&needle)
                    && !project_name.to_lowercase().contains(&needle)
                {
                    continue;
                }
            }
            grouped
                .entry(item.thread.project_id.clone())
                .or_default()
                .push(item.clone());
        }

        for list in grouped.values_mut() {
            list.sort_by(|a, b| {
                b.is_pinned()
                    .cmp(&a.is_pinned())
                    .then_with(|| b.thread.updated_at.cmp(&a.thread.updated_at))
                    .then_with(|| a.thread.id.cmp(&b.thread.id))
            });
        }

        let mut result = Vec::new();
        let mut seen_projects = HashSet::new();
        for project in &self.projects {
            seen_projects.insert(project.id.clone());
            let threads = grouped.remove(&project.id).unwrap_or_default();
            if threads.is_empty() && !needle.is_empty() {
                continue;
            }
            result.push(SidebarProjectGroup {
                project: Some(project.clone()),
                project_id: project.id.clone(),
                label: project.name.clone(),
                collapsed: self.collapsed_projects.contains(&project.id),
                threads,
            });
        }

        for (project_id, threads) in grouped {
            if seen_projects.contains(&project_id) {
                continue;
            }
            let label = threads
                .first()
                .and_then(|t| t.thread.removed_project_name.clone())
                .unwrap_or_else(|| {
                    if threads.first().is_some_and(|t| t.thread.scratch) {
                        "Scratch".into()
                    } else {
                        project_id.clone()
                    }
                });
            result.push(SidebarProjectGroup {
                project: None,
                collapsed: self.collapsed_projects.contains(&project_id),
                project_id,
                label,
                threads,
            });
        }

        result
    }

    /// Applies a decoded [`StreamEvent`] reactively to sidebar indicators.
    pub fn apply_stream_event(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::Thread { event: te, .. } => {
                let selected = self.selected_thread_id.as_deref() == Some(te.thread_id.as_str());
                let Some(item) = self.threads.get_mut(&te.thread_id) else {
                    return;
                };
                if !te.ts.is_empty() {
                    item.thread.updated_at = te.ts.clone();
                }
                match &te.event {
                    AgUiEvent::RunStarted { run_id, .. } => {
                        item.running = true;
                        item.awaiting_approval = false;
                        item.active_run_id = Some(run_id.clone());
                    }
                    AgUiEvent::RunFinished { outcome, .. } => {
                        let is_interrupt = outcome
                            .as_ref()
                            .and_then(|v| v.get("type"))
                            .and_then(Value::as_str)
                            == Some("interrupt");
                        item.running = false;
                        if is_interrupt {
                            item.awaiting_approval = true;
                        } else {
                            item.active_run_id = None;
                        }
                        if !selected {
                            item.unread = true;
                        }
                    }
                    AgUiEvent::RunError { .. } => {
                        item.running = false;
                        item.active_run_id = None;
                        if !selected {
                            item.unread = true;
                        }
                    }
                    AgUiEvent::TextMessageEnd { .. } if !selected => item.unread = true,
                    AgUiEvent::ActivitySnapshot {
                        activity_type,
                        content,
                        ..
                    } => {
                        if activity_type == "approval"
                            && let Ok(a) = serde_json::from_value::<Approval>(content.clone())
                        {
                            item.apply_wait(a.state == ApprovalState::Pending, true);
                        } else if activity_type == "question"
                            && let Ok(q) =
                                serde_json::from_value::<QuestionRequest>(content.clone())
                        {
                            item.apply_wait(q.state == QuestionState::Pending, false);
                        }
                    }
                    _ => {}
                }
            }
            StreamEvent::ApprovalRequested(a) => {
                if let Some(item) = self.threads.get_mut(&a.thread_id) {
                    item.apply_wait(a.state == ApprovalState::Pending, true);
                }
            }
            StreamEvent::QuestionRequested(q) => {
                if let Some(item) = self.threads.get_mut(&q.thread_id) {
                    item.apply_wait(q.state == QuestionState::Pending, false);
                }
            }
            StreamEvent::CrewChannel { event: ce, .. } => {
                if let Some(item) = self.threads.get_mut(&ce.thread_id) {
                    item.crew_state = Some(ce.state);
                    item.active_bot_count = ce
                        .bots
                        .iter()
                        .filter(|b| {
                            !matches!(b.state, BotSessionState::Dormant | BotSessionState::Retired)
                        })
                        .count() as u32;
                }
            }
            _ => {}
        }
    }
}
