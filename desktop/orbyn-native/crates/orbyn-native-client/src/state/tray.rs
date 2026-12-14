//! Pure-Rust tray popover view model: active/finished threads and plan usage limits.

use std::collections::HashSet;

use orbyn_contracts::{
    AgUiEvent, Approval, ApprovalState, LimitsOverview, NeedsYouList, RunState, Thread,
};
use serde_json::Value;

use crate::sse::StreamEvent;

/// Condensed thread run status displayed in the 336px tray popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayThreadStatus {
    Running,
    AwaitingApproval,
    Finished,
    Failed,
    Cancelled,
}

/// Single row in the tray popover's active or recent-finished sections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayThreadRow {
    pub thread_id: String,
    pub title: String,
    pub engine: String,
    pub status: TrayThreadStatus,
    pub updated_at: String,
}

/// Usage meter summary derived from [`LimitsOverview`].
#[derive(Debug, Clone, PartialEq)]
pub struct PlanUsageSummary {
    pub label: String,
    pub used_percent: f64,
    pub remaining_percent: f64,
    pub resets_at: Option<String>,
    pub engines: Vec<String>,
}

/// Reactive state backing the tray popover.
#[derive(Debug, Clone, Default)]
pub struct TraySummaryState {
    pub active_threads: Vec<TrayThreadRow>,
    pub recent_finished: Vec<TrayThreadRow>,
    pub usage_windows: Vec<PlanUsageSummary>,
    pub pending_needs_you_count: u32,
}

impl TraySummaryState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Recomputes active and recent-finished thread rows from fetched threads and pending approvals.
    pub fn refresh_threads(&mut self, threads: &[Thread], pending_approvals: &[Approval]) {
        let awaiting_ids: HashSet<&str> = pending_approvals
            .iter()
            .filter(|a| a.state == ApprovalState::Pending)
            .map(|a| a.thread_id.as_str())
            .collect();

        let mut active = Vec::new();
        let mut finished = Vec::new();

        for thread in threads {
            let has_pending = awaiting_ids.contains(thread.id.as_str());
            if let Some(ref run) = thread.active_run {
                let status = if has_pending || run.state == RunState::AwaitingApproval {
                    TrayThreadStatus::AwaitingApproval
                } else {
                    match run.state {
                        RunState::Admitted | RunState::Starting | RunState::Running => {
                            TrayThreadStatus::Running
                        }
                        RunState::Completed => TrayThreadStatus::Finished,
                        RunState::Failed => TrayThreadStatus::Failed,
                        RunState::Cancelled | RunState::Interrupted => TrayThreadStatus::Cancelled,
                        RunState::AwaitingApproval => TrayThreadStatus::AwaitingApproval,
                    }
                };
                let row = TrayThreadRow {
                    thread_id: thread.id.clone(),
                    title: thread.title.clone(),
                    engine: thread.engine.clone(),
                    status,
                    updated_at: thread.updated_at.clone(),
                };
                if run.state.is_terminal() && !has_pending {
                    finished.push(row);
                } else {
                    active.push(row);
                }
            } else if has_pending {
                active.push(TrayThreadRow {
                    thread_id: thread.id.clone(),
                    title: thread.title.clone(),
                    engine: thread.engine.clone(),
                    status: TrayThreadStatus::AwaitingApproval,
                    updated_at: thread.updated_at.clone(),
                });
            } else if let Some(last) = thread.last_run_state {
                let status = match last {
                    RunState::Completed => TrayThreadStatus::Finished,
                    RunState::Failed => TrayThreadStatus::Failed,
                    RunState::Cancelled | RunState::Interrupted => TrayThreadStatus::Cancelled,
                    RunState::AwaitingApproval => TrayThreadStatus::AwaitingApproval,
                    RunState::Admitted | RunState::Starting | RunState::Running => {
                        TrayThreadStatus::Running
                    }
                };
                let row = TrayThreadRow {
                    thread_id: thread.id.clone(),
                    title: thread.title.clone(),
                    engine: thread.engine.clone(),
                    status,
                    updated_at: thread.updated_at.clone(),
                };
                if last.is_terminal() {
                    finished.push(row);
                } else {
                    active.push(row);
                }
            }
        }

        active.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        finished.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        finished.truncate(10);

        self.active_threads = active;
        self.recent_finished = finished;
    }

    /// Computes normalized 0..=100 usage/remaining percentages from [`LimitsOverview`].
    pub fn set_limits(&mut self, limits: &LimitsOverview) {
        if !limits.pooled.is_empty() {
            self.usage_windows = limits
                .pooled
                .iter()
                .map(|w| {
                    let used = w.used_percent.clamp(0.0, 100.0);
                    PlanUsageSummary {
                        label: w.label.clone(),
                        used_percent: used,
                        remaining_percent: (100.0 - used).clamp(0.0, 100.0),
                        resets_at: w.resets_at.clone(),
                        engines: w.engines.clone(),
                    }
                })
                .collect();
            return;
        }

        let mut windows = Vec::new();
        for eng in &limits.engines {
            for w in &eng.windows {
                let used = w.used_percent.clamp(0.0, 100.0);
                windows.push(PlanUsageSummary {
                    label: w.label.clone(),
                    used_percent: used,
                    remaining_percent: (100.0 - used).clamp(0.0, 100.0),
                    resets_at: w.resets_at.clone(),
                    engines: vec![eng.engine.clone()],
                });
            }
        }
        self.usage_windows = windows;
    }

    pub fn set_needs_you(&mut self, list: &NeedsYouList) {
        self.pending_needs_you_count = list.count;
    }

    /// Applies a decoded [`StreamEvent`] reactively to tray thread rows.
    pub fn apply_stream_event(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::Thread { event: te, .. } => match &te.event {
                AgUiEvent::RunStarted { .. } => {
                    self.move_to_active(&te.thread_id, TrayThreadStatus::Running, &te.ts);
                }
                AgUiEvent::RunFinished { outcome, .. } => {
                    let kind = outcome
                        .as_ref()
                        .and_then(|v| v.get("type"))
                        .and_then(Value::as_str);
                    match kind {
                        Some("interrupt") => {
                            self.move_to_active(
                                &te.thread_id,
                                TrayThreadStatus::AwaitingApproval,
                                &te.ts,
                            );
                        }
                        Some("cancelled") => {
                            self.move_to_finished(
                                &te.thread_id,
                                TrayThreadStatus::Cancelled,
                                &te.ts,
                            );
                        }
                        _ => {
                            self.move_to_finished(
                                &te.thread_id,
                                TrayThreadStatus::Finished,
                                &te.ts,
                            );
                        }
                    }
                }
                AgUiEvent::RunError { .. } => {
                    self.move_to_finished(&te.thread_id, TrayThreadStatus::Failed, &te.ts);
                }
                AgUiEvent::ActivitySnapshot {
                    activity_type,
                    content,
                    ..
                } if activity_type == "approval" => {
                    if let Ok(approval) = serde_json::from_value::<Approval>(content.clone()) {
                        let status = if approval.state == ApprovalState::Pending {
                            TrayThreadStatus::AwaitingApproval
                        } else {
                            TrayThreadStatus::Running
                        };
                        self.move_to_active(&approval.thread_id, status, &te.ts);
                    }
                }
                _ => {}
            },
            StreamEvent::ApprovalRequested(approval) => {
                let status = if approval.state == ApprovalState::Pending {
                    TrayThreadStatus::AwaitingApproval
                } else {
                    TrayThreadStatus::Running
                };
                self.move_to_active(&approval.thread_id, status, &approval.created_at);
            }
            _ => {}
        }
    }

    fn move_to_active(&mut self, thread_id: &str, status: TrayThreadStatus, ts: &str) {
        let mut row = if let Some(pos) = self
            .active_threads
            .iter()
            .position(|r| r.thread_id == thread_id)
        {
            self.active_threads.remove(pos)
        } else if let Some(pos) = self
            .recent_finished
            .iter()
            .position(|r| r.thread_id == thread_id)
        {
            self.recent_finished.remove(pos)
        } else {
            TrayThreadRow {
                thread_id: thread_id.to_owned(),
                title: thread_id.to_owned(),
                engine: String::new(),
                status,
                updated_at: ts.to_owned(),
            }
        };
        row.status = status;
        if !ts.is_empty() {
            row.updated_at = ts.to_owned();
        }
        self.active_threads.insert(0, row);
    }

    fn move_to_finished(&mut self, thread_id: &str, status: TrayThreadStatus, ts: &str) {
        let mut row = if let Some(pos) = self
            .active_threads
            .iter()
            .position(|r| r.thread_id == thread_id)
        {
            self.active_threads.remove(pos)
        } else if let Some(pos) = self
            .recent_finished
            .iter()
            .position(|r| r.thread_id == thread_id)
        {
            self.recent_finished.remove(pos)
        } else {
            return;
        };
        row.status = status;
        if !ts.is_empty() {
            row.updated_at = ts.to_owned();
        }
        self.recent_finished.insert(0, row);
        self.recent_finished.truncate(10);
    }
}
